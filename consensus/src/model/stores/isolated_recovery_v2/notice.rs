//! RFC-0001 §11.5.1. A read-only public projection, never an input to replay.
//! Keep the original signed sources and checkpoint bytes as the durable record.
use super::*;
use kaspa_consensus_core::pq_accounts::native::recovery_fee::transport_v2::owner::{Enrollment, Ledger, Receipt};
use serde::Serialize;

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
        Self { receipts: Vec::new(), public }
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

    /// The host supplies the selected tip and score from the same pinned view
    /// as the replay. Publish only complete snapshots after successful replay.
    pub fn write_notices(&self, tip: Hash64, daa: u64, sink: impl io::Write) -> io::Result<()> {
        #[derive(Serialize)]
        struct Snapshot<'a> {
            schema: &'static str,
            tip: Hash64,
            daa: u64,
            history: &'a PublicHistory,
        }
        let history = self.public.as_ref().ok_or_else(invalid)?;
        if tip == Hash64::default() || self.receipts.last().is_some_and(|r| r.position().daa > daa) {
            return Err(invalid());
        }
        serde_json::to_writer(sink, &Snapshot { schema: "isolated-owner-notices-v1", tip, daa, history }).map_err(io::Error::other)
    }
}

#[test]
fn wallet_snapshot_format() {
    let h = |n: u8| Hash64::from_bytes([n; 64]);
    let history = OwnerHistory {
        receipts: vec![],
        public: Some(PublicHistory {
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
        }),
    };
    let mut bytes = Vec::new();
    history.write_notices(h(12), 84, &mut bytes).unwrap();
    let expected = include_str!("notice.json");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
        serde_json::from_str::<serde_json::Value>(expected).unwrap()
    );
}
