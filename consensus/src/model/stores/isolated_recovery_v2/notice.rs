//! RFC-0001 §11.5.1. A read-only public projection, never an input to replay.
//! Keep the original signed sources and checkpoint bytes as the durable record.
use super::*;
use kaspa_consensus_core::pq_accounts::native::recovery_fee::transport_v2::owner::{
    Enrollment, Ledger, OwnerObservation, OwnerRead, Receipt, SuccessorReceipt,
};
use kaspa_consensus_core::{header::Header, pq_accounts::native::recovery_fee::transport_v2::Selected};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize)]
struct Position {
    txid: Hash64,
    block: Hash64,
    index: u32,
    daa: u64,
}

impl From<&Receipt> for Position {
    fn from(receipt: &Receipt) -> Self {
        let at = receipt.position();
        Self { txid: receipt.txid(), block: at.block, index: at.index, daa: at.daa }
    }
}

#[derive(Serialize)]
struct Resolution {
    outcome: &'static str,
    at: Position,
}

#[derive(Serialize)]
struct Application {
    id: Hash64,
    nonce: u64,
    successor_key: Hash64,
    accepted: Position,
    earliest: u64,
    expires: u64,
    resolution: Option<Resolution>,
}

#[derive(Serialize)]
struct PublicHistory {
    network: Hash64,
    genesis: Hash64,
    owner: Hash64,
    generation: u64,
    plan: Hash64,
    freeze_block: Hash64,
    freeze_id: Hash64,
    initial_nonce: u64,
    successor_policy: Hash64,
    binding: Hash64,
    wait: u64,
    max_lifetime: u64,
    requests: Vec<Application>,
}

/// Only the canonical payment suffix of a fully authenticated, read-only replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SuccessorPayments {
    pub first: SuccessorReceipt,
    pub last: SuccessorReceipt,
    pub count: u64,
    pub fees: u64,
}
impl SuccessorPayments {
    pub(super) fn advance(current: Option<Self>, next: SuccessorReceipt) -> io::Result<Self> {
        let Some(old) = current else { return Ok(Self { first: next, last: next, count: 1, fees: next.fee }) };
        if next.genesis != old.first.genesis
            || next.owner != old.first.owner
            || next.active != old.first.active
            || next.block == old.last.block
            || next.daa < old.last.daa
        {
            return Err(invalid());
        }
        Ok(Self {
            first: old.first,
            last: next,
            count: old.count.checked_add(1).ok_or_else(invalid)?,
            fees: old.fees.checked_add(next.fee).ok_or_else(invalid)?,
        })
    }
}

pub(crate) struct OwnerHistory {
    pub receipts: Vec<Receipt>,
    payments: Option<SuccessorPayments>,
    committed: Option<(Hash64, Option<u64>, OwnerObservation)>,
    // An unavailable projection is different from a verified empty branch.
    public: Option<PublicHistory>,
}

impl OwnerHistory {
    pub(super) fn new(enrollment: &Enrollment, ledger: &Ledger) -> Self {
        let t = enrollment.terms();
        let public = ledger.transport().freeze().map(|freeze| PublicHistory {
            network: t.network,
            genesis: t.genesis,
            owner: t.account.owner,
            generation: t.account.generation,
            plan: t.plan,
            freeze_block: freeze.block,
            freeze_id: freeze.id,
            initial_nonce: ledger.owner().next_nonce(),
            successor_policy: t.successor_policy,
            binding: ledger.owner().rules().binding,
            wait: t.wait,
            max_lifetime: t.max_lifetime,
            requests: Vec::new(),
        });
        Self { receipts: Vec::new(), payments: None, committed: None, public }
    }

    pub(super) fn push(&mut self, ledger: &Ledger, receipt: Receipt) {
        self.public = self.public.take().and_then(|mut history| {
            let at = Position::from(&receipt);
            let state = ledger.owner();
            if let Some(p) = state.pending_at(at.daa).ok()? {
                if p.accepted != receipt.position() {
                    return None;
                }
                history.requests.push(Application {
                    id: p.request.id,
                    nonce: p.request.nonce,
                    successor_key: p.request.successor_key,
                    accepted: at,
                    earliest: p.earliest,
                    expires: p.request.expires,
                    resolution: None,
                });
            } else {
                let last = history.requests.last_mut()?;
                if last.resolution.is_some() || at.daa > last.expires {
                    return None;
                }
                let outcome = if state.successor().is_some() { "finalized" } else { "cancelled" };
                last.resolution = Some(Resolution { outcome, at });
            }
            Some(history)
        });
        self.receipts.push(receipt);
    }

    /// Called only on read-only replay after checking the persisted payment
    /// suffix, journal tip and complete UTXO set. Never seal a proposed batch.
    pub(super) fn seal(&mut self, tip: Hash64, payments: Option<SuccessorPayments>, observation: OwnerObservation) {
        self.payments = payments;
        let spent_daa = payments.map(|p| p.last.daa);
        self.committed = Some((tip, spent_daa.or_else(|| self.receipts.last().map(|r| r.position().daa)), observation));
    }

    /// Capture a detached snapshot under the host's selected read guard.
    /// A descendant without a new payment can still change deadline status.
    pub fn read_owner_at(&self, header: &Header, selected: &dyn Selected) -> io::Result<OwnerRead> {
        let &(last, score, ref observation) = self.committed.as_ref().ok_or_else(invalid)?;
        if header.hash == Hash64::default()
            || selected.parent() != header.hash
            || score.is_some_and(|daa| daa > header.daa_score || (last == header.hash && daa != header.daa_score))
            || (last != header.hash && !selected.contains(last)?)
        {
            return Err(invalid());
        }
        observation.read_owner_at(header, selected)
    }

    /// Expose a transfer only after replaying the committed funding and
    /// spend suffix. Keep isolated-owner-notices-v1 byte compatible.
    pub fn last_successor_at(&self, header: &Header, selected: &dyn Selected) -> io::Result<Option<SuccessorReceipt>> {
        Ok(self.successor_payments_at(header, selected)?.map(|payments| payments.last))
    }

    pub fn successor_payments_at(&self, header: &Header, selected: &dyn Selected) -> io::Result<Option<SuccessorPayments>> {
        let owner = self.read_owner_at(header, selected)?;
        let Some(payments) = self.payments else { return Ok(None) };
        for payment in [payments.first, payments.last].into_iter().take(if payments.count == 1 { 1 } else { 2 }) {
            if !owner.matches_successor(&payment) || !payment.retained(selected)? || selected.parent() != header.hash {
                return Err(invalid());
            }
        }
        Ok(Some(payments))
    }

    pub fn take_notices(&mut self, header: &Header, selected: &dyn Selected) -> io::Result<Snapshot> {
        self.read_owner_at(header, selected)?;
        // The exported history may include an earlier cancelled or expired
        // request which is no longer the ledger's current application.
        let history = self.public.as_ref().ok_or_else(invalid)?;
        for request in &history.requests {
            for at in std::iter::once(&request.accepted).chain(request.resolution.iter().map(|r| &r.at)) {
                if at.daa > header.daa_score
                    || (at.block == header.hash && at.daa != header.daa_score)
                    || (at.block != header.hash && !selected.contains(at.block)?)
                {
                    return Err(invalid());
                }
            }
        }
        if selected.parent() != header.hash {
            return Err(invalid());
        }
        Ok(Snapshot {
            schema: "isolated-owner-notices-v1",
            tip: header.hash,
            daa: header.daa_score,
            history: self.public.take().ok_or_else(invalid)?,
        })
    }
}

#[derive(Serialize)]
pub(crate) struct Snapshot {
    schema: &'static str,
    tip: Hash64,
    daa: u64,
    history: PublicHistory,
}

impl Snapshot {
    /// Run on the wallet observer, outside the ledger writer. The host owns
    /// a private directory dedicated to this wallet and network.
    pub fn stage(&self, directory: &Path) -> io::Result<Staged> {
        let directory = directory.canonicalize()?;
        let path = directory.join(format!(".owner-notices-{:032x}.tmp", rand::random::<u128>()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&path)?;
        let staged = Staged { path: Some(path), target: directory.join("owner-notices.json"), tip: self.tip, daa: self.daa };
        {
            let mut out = io::BufWriter::new(&mut file);
            serde_json::to_writer(&mut out, self).map_err(io::Error::other)?;
            io::Write::flush(&mut out)?;
        }
        file.sync_all()?;
        Ok(staged)
    }
}

pub(crate) struct Staged {
    path: Option<PathBuf>,
    target: PathBuf,
    tip: Hash64,
    daa: u64,
}

impl Staged {
    /// Re-pin the current selected header for the rename only. The caller must
    /// serialize installs. A stale worker cannot replace the current snapshot.
    pub fn install(mut self, current: &Header) -> io::Result<()> {
        if (current.hash, current.daa_score) != (self.tip, self.daa) {
            return Err(io::Error::other("selected tip changed before wallet publication"));
        }
        std::fs::rename(self.path.as_ref().ok_or_else(invalid)?, &self.target)?;
        self.path = None;
        #[cfg(unix)]
        std::fs::File::open(self.target.parent().ok_or_else(invalid)?)?.sync_all()?;
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[test]
fn wallet_snapshot_format() {
    let h = |n: u8| Hash64::from_bytes([n; 64]);
    let snapshot = Snapshot {
        schema: "isolated-owner-notices-v1",
        tip: h(12),
        daa: 84,
        history: PublicHistory {
            network: h(1),
            genesis: h(2),
            owner: h(3),
            generation: 0,
            plan: h(4),
            freeze_block: h(5),
            freeze_id: h(6),
            initial_nonce: 7,
            successor_policy: h(7),
            binding: h(8),
            wait: 3,
            max_lifetime: 12,
            requests: vec![Application {
                id: h(9),
                nonce: 7,
                successor_key: h(10),
                accepted: Position { txid: h(11), block: h(12), index: 1, daa: 84 },
                earliest: 87,
                expires: 96,
                resolution: None,
            }],
        },
    };
    let directory = kaspa_database::utils::get_kaspa_tempdir();
    let target = directory.path().join("owner-notices.json");
    std::fs::write(&target, b"previous").unwrap();
    let mut header = Header::from_precomputed_hash(h(12), vec![]);
    header.daa_score = 84;
    let mut sibling = Header::from_precomputed_hash(h(13), vec![]);
    sibling.daa_score = 84;
    drop(snapshot.stage(directory.path()).unwrap());
    assert!(snapshot.stage(directory.path()).unwrap().install(&sibling).is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"previous");
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    let staged = snapshot.stage(directory.path()).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"previous");
    staged.install(&header).unwrap();
    let bytes = std::fs::read(target).unwrap();
    let expected = include_str!("notice.json");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
        serde_json::from_str::<serde_json::Value>(expected).unwrap()
    );
}

#[cfg(test)]
mod payment_tests {
    use super::*;
    use kaspa_consensus_core::pq_accounts::native::recovery_fee::transport_v2::owner::spend::Active;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn payment(n: u64) -> SuccessorReceipt {
        SuccessorReceipt {
            genesis: h(1),
            owner: h(2),
            txid: h(n + 10),
            signed_hash: h(n + 20),
            block: h(n + 30),
            index: 0,
            daa: n,
            fee: 7,
            active: Active { history: h(3), finalized: h(4), generation: 2, key_commitment: h(5) },
        }
    }

    #[test]
    fn suffix_totals_keep_first_and_latest_and_drop_only_the_detached_spend() {
        let first = SuccessorPayments::advance(None, payment(1)).unwrap();
        let second = SuccessorPayments::advance(Some(first), payment(2)).unwrap();
        let third = SuccessorPayments::advance(Some(second), payment(3)).unwrap();
        assert_eq!((third.count, third.fees, third.first, third.last), (3, 21, payment(1), payment(3)));
        let replacement = SuccessorReceipt { fee: 11, ..payment(4) };
        let moved = SuccessorPayments::advance(Some(first), replacement).unwrap();
        assert_eq!((moved.count, moved.fees, moved.first, moved.last), (2, 18, payment(1), replacement));
    }

    #[test]
    fn successor_summary_rejects_owner_or_generation_changes_and_overflow() {
        let prior = SuccessorPayments::advance(None, payment(2)).unwrap();
        for other in [
            payment(2),
            payment(1),
            SuccessorReceipt { owner: h(88), ..payment(3) },
            SuccessorReceipt { genesis: h(88), ..payment(3) },
            SuccessorReceipt { fee: u64::MAX, ..payment(3) },
            SuccessorReceipt { active: Active { generation: 9, ..payment(3).active }, ..payment(3) },
        ] {
            assert!(SuccessorPayments::advance(Some(prior), other).is_err());
        }
    }
}
