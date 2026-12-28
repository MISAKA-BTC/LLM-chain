//! RFC-0001 §11.5.1. A read-only public projection, never an input to replay.
//! Keep the original signed sources and checkpoint bytes as the durable record.
use super::*;
use kaspa_consensus_core::pq_accounts::native::recovery_fee::transport_v2::owner::{
    Enrollment, Ledger, OwnerObservation, OwnerRead, Receipt, Status, SuccessorReceipt,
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

pub(crate) struct OwnerHistory {
    pub receipts: Vec<Receipt>,
    last_spend: Option<SuccessorReceipt>,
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
        Self { receipts: Vec::new(), last_spend: None, committed: None, public }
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
    pub(super) fn seal(&mut self, tip: Hash64, last_spend: Option<SuccessorReceipt>, observation: OwnerObservation) {
        self.last_spend = last_spend;
        let spent_daa = last_spend.map(|p| p.daa);
        self.committed = Some((tip, spent_daa.or_else(|| self.receipts.last().map(|r| r.position().daa)), observation));
    }

    /// Capture a detached snapshot under the host's selected read guard.
    /// A descendant without a new payment can still change deadline status.
    pub fn read_owner_at(&self, header: &Header, selected: &dyn Selected) -> io::Result<OwnerRead> {
        let (last, score, observation) = self.committed.ok_or_else(invalid)?;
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
        let owner = self.read_owner_at(header, selected)?;
        let Some(payment) = self.last_spend else { return Ok(None) };
        let Status::Finalized { at, generation, .. } = owner.status else { return Err(invalid()) };
        if owner.history != Some(payment.active.history)
            || (at.block, generation) != (payment.active.finalized, payment.active.generation)
            || payment.daa < at.daa
            || !payment.retained(selected)?
            || selected.parent() != header.hash
        {
            return Err(invalid());
        }
        Ok(Some(payment))
    }

    pub fn take_notices(&mut self, header: &Header, selected: &dyn Selected) -> io::Result<Snapshot> {
        self.read_owner_at(header, selected)?;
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
