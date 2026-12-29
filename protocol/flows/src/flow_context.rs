use crate::flowcontext::{
    evm_deposit_claims::EvmDepositClaimsSpread,
    evm_transactions::{EvmRelayView, EvmTransactionsSpread},
    ibd_candidates::{CHALLENGER_VERIFICATION_LEASE, CandidateId, CandidateValidation, IbdCandidateRegistry, PreferredIbdCandidate},
    orphans::{OrphanBlocksPool, OrphanOutput},
    process_queue::ProcessQueue,
    recovery_trace::{RecoveryStage, record_stage},
    transactions::TransactionsSpread,
};
use crate::{v7, v8};
use async_trait::async_trait;
use futures::future::join_all;
use kaspa_addressmanager::AddressManager;
use kaspa_connectionmanager::ConnectionManager;
use kaspa_consensus_core::api::{BlockValidationFuture, BlockValidationFutures};
use kaspa_consensus_core::block::Block;
use kaspa_consensus_core::config::Config;
use kaspa_consensus_core::errors::block::RuleError;
use kaspa_consensus_core::evm::DepositClaim;
use kaspa_consensus_core::fork_id_v1::ForkIdVerdict;
use kaspa_consensus_core::header::Header;
use kaspa_consensus_core::{BlockHash, BlueWorkType}; // PR-9.5e: block hashes are Hash64
use kaspa_consensus_core::{
    subnets::SUBNETWORK_ID_STAKE_ATTESTATION_SHARD,
    tx::{Transaction, TransactionId, TransactionOutpoint},
};
use kaspa_consensus_notify::{
    notification::{Notification, PruningPointUtxoSetOverrideNotification},
    root::ConsensusNotificationRoot,
};
use kaspa_consensusmanager::{BlockProcessingBatch, ConsensusInstance, ConsensusManager, ConsensusProxy, ConsensusSessionOwned};
use kaspa_core::{
    chain_participation::{ChainParticipationGate, IbdLease},
    debug, info,
    kaspad_env::{name, version},
    task::tick::TickService,
};
use kaspa_core::{time::unix_now, warn};
use kaspa_hashes::{EvmH256, Hash as Hash256};
use kaspa_mining::evm_mempool::EvmMempoolError;
use kaspa_mining::mempool::tx::{Orphan, Priority};
use kaspa_mining::{manager::MiningManagerProxy, mempool::tx::RbfPolicy};
use kaspa_notify::notifier::Notify;
use kaspa_p2p_lib::{
    ConnectionInitializer, Hub, KaspadHandshake, PeerKey, PeerProperties, Router,
    common::ProtocolError,
    convert::model::version::Version,
    make_message,
    pb::{InvRelayBlockMessage, kaspad_message::Payload},
};
use kaspa_p2p_mining::rule_engine::MiningRuleEngine;
use kaspa_utils::iter::IterExtensions;
use kaspa_utils::networking::PeerId;
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, HashSet};
use std::time::Instant;
use std::{collections::hash_map::Entry, fmt::Display};
use std::{
    iter::once,
    ops::Deref,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{
    RwLock as AsyncRwLock, broadcast,
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};
use tokio_stream::{StreamExt, wrappers::UnboundedReceiverStream};
use uuid::Uuid;

/// The P2P protocol version.
//
// kaspa-pq protocol version: bumped well above upstream Kaspa (which is at 9)
// so that any handshake with a mainline Kaspa peer fails the version check
// immediately. See docs/adr/0001-network-isolation.md.
//
// 101 (EVM Lane §14.2) adds the pending-EVM-tx relay messages; 102 adds the EVM
// deposit-claim relay messages (oneof 67-70); 103 adds `genesisHash` /
// `consensusParamsId` to the handshake. Peers below 103 send those empty, which the
// handshake treats as a mismatch — a peer that cannot state which rules it runs is
// exactly the testnet-22 shape, so it is disconnected rather than waved through. Lower-version peers are still fully
// served (they negotiate the same flow set minus the newer relay flows), but must
// never be sent a message they have no route for — routing an unknown payload type
// disconnects the peer, so all EVM gossip is version-filtered to the exact peer set
// that understands it (EVM-tx ≥101, deposit-claim ≥102).
const PROTOCOL_VERSION: u32 = 108;

/// ADR-0115: how often the P2P service ticks the EVM relay ([`FlowContext::evm_relay_tick`]).
pub const EVM_RELAY_TICK: Duration = Duration::from_secs(15);
/// ADR-0115: every this many ticks (five minutes) the pool is announced again in full.
pub const EVM_REANNOUNCE_EVERY_TICKS: u64 = 20;
/// The last protocol version WITHOUT the EVM relay messages (still accepted).
const PROTOCOL_VERSION_NO_EVM_RELAY: u32 = 100;
/// The minimum protocol version that understands the EVM-tx relay messages.
pub(crate) const PROTOCOL_VERSION_EVM_RELAY: u32 = 101;
/// The minimum protocol version that understands the EVM deposit-claim relay
/// messages. 101 peers (EVM-tx relay only) and older must NEVER be sent a claim
/// message (unroutable → disconnect), so claim gossip is filtered to >= this.
pub(crate) const PROTOCOL_VERSION_CLAIM_RELAY: u32 = 102;
/// The PALW material PULL (`PalwMaterialRequest`, oneof 77). Only the REQUEST is gated: the serve
/// side answers on the pre-existing broadcast message, which every older peer already routes.
/// A 103 peer simply never gets asked — it can still hear, hold and push materials as before.
pub(crate) const PROTOCOL_VERSION_PALW_PULL: u32 = 104;
/// The 104-set minus the material pull: everything a 103 peer can route.
pub(crate) const PROTOCOL_VERSION_PRE_PALW_PULL: u32 = 103;
/// **The interval lane** (ADR-0077 Decision 8: `PalwIntervalOpeningRequest` /
/// `PalwIntervalOpening`, oneof 78/79). BOTH directions are gated, unlike the material pull, whose
/// answer rides a message every peer already routes: here the answer is a new type too, so it can
/// only go to a peer that could ask. A 104 peer keeps the whole 104 set — material push, pull,
/// receipts — and is simply never asked for an opening; a seat that needs one from such an
/// executor hears nothing and reaches the half-window arm, which is the same outcome as an
/// executor that is not running at all.
pub const PROTOCOL_VERSION_PALW_INTERVAL: u32 = 105;
/// Bounded authenticated spill-file PALW snapshot chunks; neither direction is sent below it.
pub(crate) const PROTOCOL_VERSION_PALW_SNAPSHOT_CHUNKS: u32 = 106;
/// Bounded zlib snapshots with separate wire/canonical caps and nonce/profile binding.
pub(crate) const PROTOCOL_VERSION_PALW_SNAPSHOT_COMPRESSED: u32 = 107;
/// G14 public prefix-history pages; separated from 107 at the RFC06 + G14 integration merge.
pub(crate) const PROTOCOL_VERSION_PALW_PREFIX_HISTORY: u32 = 108;
/// RFC0037 adopted protocol assignment. Advertising it requires the explicit
/// local --palw-row-stream-ibd opt-in; deployment defaults remain version108.
pub(crate) const PROTOCOL_VERSION_PALW_ROW_STREAM: u32 = 109;
pub(crate) fn palw_row_stream_negotiated_v1(version: u32) -> bool {
    version >= PROTOCOL_VERSION_PALW_ROW_STREAM
}
fn local_protocol_version_v1(enabled: bool) -> u32 {
    if enabled { PROTOCOL_VERSION_PALW_ROW_STREAM } else { PROTOCOL_VERSION }
}
#[cfg(test)]
mod row_stream_protocol_tests {
    use super::*;
    #[test]
    fn row_stream_protocol_assignment_requires_explicit_local_opt_in() {
        assert_eq!(local_protocol_version_v1(false), 108);
        assert_eq!(local_protocol_version_v1(true), 109);
        for peer in [106, 107, 108, 109, u32::MAX] {
            assert!(!palw_row_stream_negotiated_v1(local_protocol_version_v1(false).min(peer)));
            assert_eq!(palw_row_stream_negotiated_v1(local_protocol_version_v1(true).min(peer)), peer >= 109);
        }
    }
}

/// Read-only dialect metadata from the same constants used by handshake and
/// snapshot/history route registration: current, complete snapshot, history pages.
pub fn palw_pruning_protocol_versions_v1() -> (u32, u32, u32) {
    (PROTOCOL_VERSION, PROTOCOL_VERSION_PALW_SNAPSHOT_COMPRESSED, PROTOCOL_VERSION_PALW_PREFIX_HISTORY)
}

/// See `check_orphan_resolution_range`
const BASELINE_ORPHAN_RESOLUTION_RANGE: u32 = 5;

/// Orphans are kept as full blocks so we cannot hold too much of them in memory
const MAX_ORPHANS_UPPER_BOUND: usize = 1024;

/// How many challenger nominations may queue before the oldest is dropped.
///
/// Small on purpose: a nomination is a hint about what is worth checking right now, and a stale one
/// is worse than none. A flow that misses one will be nominated again on the next summary.
const CHALLENGER_NOMINATION_BACKLOG: usize = 16;

/// The min time to wait before allowing another parallel request
const REQUEST_SCOPE_WAIT_TIME: Duration = Duration::from_secs(1);

/// Represents a block event to be logged
#[derive(Debug, PartialEq)]
pub enum BlockLogEvent {
    /// Accepted block via *relay*
    Relay(BlockHash),
    /// Accepted block via *submit block*
    Submit(BlockHash),
    /// Orphaned block with x missing roots
    Orphaned(BlockHash, usize),
    /// Unorphaned x blocks with hash being a representative
    Unorphaned(BlockHash, usize),
}

pub struct BlockEventLogger {
    bps: usize,
    sender: UnboundedSender<BlockLogEvent>,
    receiver: Mutex<Option<UnboundedReceiver<BlockLogEvent>>>,
}

impl BlockEventLogger {
    pub fn new(bps: usize) -> Self {
        let (sender, receiver) = unbounded_channel();
        Self { bps, sender, receiver: Mutex::new(Some(receiver)) }
    }

    pub fn log(&self, event: BlockLogEvent) {
        self.sender.send(event).unwrap();
    }

    /// Start the logger listener. Must be called from an async tokio context
    fn start(&self) {
        let chunk_limit = self.bps * 10; // We prefer that the 1 sec timeout forces the log, but nonetheless still want a reasonable bound on each chunk
        let receiver = self.receiver.lock().take().expect("expected to be called once");
        tokio::spawn(async move {
            let chunk_stream = UnboundedReceiverStream::new(receiver).chunks_timeout(chunk_limit, Duration::from_secs(1));
            tokio::pin!(chunk_stream);
            while let Some(chunk) = chunk_stream.next().await {
                #[derive(Default)]
                struct LogSummary {
                    // Representatives
                    relay_rep: Option<BlockHash>,
                    submit_rep: Option<BlockHash>,
                    orphan_rep: Option<BlockHash>,
                    unorphan_rep: Option<BlockHash>,
                    // Counts
                    relay_count: usize,
                    submit_count: usize,
                    orphan_count: usize,
                    unorphan_count: usize,
                    orphan_roots_count: usize,
                }

                struct LogHash {
                    op: Option<BlockHash>,
                }

                impl From<Option<BlockHash>> for LogHash {
                    fn from(op: Option<BlockHash>) -> Self {
                        Self { op }
                    }
                }

                impl Display for LogHash {
                    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        if let Some(hash) = self.op { hash.fmt(f) } else { Ok(()) }
                    }
                }

                impl LogSummary {
                    fn relay(&self) -> LogHash {
                        self.relay_rep.into()
                    }

                    fn submit(&self) -> LogHash {
                        self.submit_rep.into()
                    }

                    fn orphan(&self) -> LogHash {
                        self.orphan_rep.into()
                    }

                    fn unorphan(&self) -> LogHash {
                        self.unorphan_rep.into()
                    }
                }

                let summary = chunk.into_iter().fold(LogSummary::default(), |mut summary, ev| {
                    match ev {
                        BlockLogEvent::Relay(hash) => {
                            summary.relay_count += 1;
                            summary.relay_rep = Some(hash)
                        }
                        BlockLogEvent::Submit(hash) => {
                            summary.submit_count += 1;
                            summary.submit_rep = Some(hash)
                        }
                        BlockLogEvent::Orphaned(hash, roots_count) => {
                            summary.orphan_roots_count += roots_count;
                            summary.orphan_count += 1;
                            summary.orphan_rep = Some(hash)
                        }
                        BlockLogEvent::Unorphaned(hash, count) => {
                            summary.unorphan_count += count;
                            summary.unorphan_rep = Some(hash)
                        }
                    }
                    summary
                });

                match (summary.submit_count, summary.relay_count) {
                    (0, 0) => {}
                    (1, 0) => info!("Accepted block {} via submit block", summary.submit()),
                    (n, 0) => info!("Accepted {} blocks ...{} via submit block", n, summary.submit()),
                    (0, 1) => info!("Accepted block {} via relay", summary.relay()),
                    (0, m) => info!("Accepted {} blocks ...{} via relay", m, summary.relay()),
                    (n, m) => {
                        info!("Accepted {} blocks ...{}, {} via relay and {} via submit block", n + m, summary.submit(), m, n)
                    }
                }

                match (summary.orphan_count, summary.orphan_roots_count) {
                    (0, 0) => {}
                    (n, m) => info!("Orphaned {} block(s) ...{} and queued {} missing roots", n, summary.orphan(), m),
                }

                match summary.unorphan_count {
                    0 => {}
                    1 => info!("Unorphaned block {}", summary.unorphan()),
                    n => info!("Unorphaned {} block(s) ...{}", n, summary.unorphan()),
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        constants::TX_VERSION,
        subnets::{SUBNETWORK_ID_NATIVE, SUBNETWORK_ID_STAKE_ATTESTATION_SHARD},
    };

    fn tx(subnetwork_id: kaspa_consensus_core::subnets::SubnetworkId) -> Transaction {
        Transaction::new(TX_VERSION, vec![], vec![], 0, subnetwork_id, 0, vec![])
    }

    /// **T53 (ADR-0152 §8.2): a testnet-12 drill and public testnet-12 refuse each other at the
    /// handshake, and so do two drills.** All three answer to `testnet-12`; the drill salt moved each
    /// drill's genesis, and the handshake's own comparison (`handshake_rules_verdict_v1`) refuses
    /// on it — `WrongGenesis`, before any rule is compared. A peer that forges the public genesis
    /// into its version message is still refused, on the fingerprint (it hashes the genesis and the
    /// re-keyed registry), and its identity id disagrees too, so the M1-6 escape does not keep it.
    /// Each chain accepts itself, so the refusals are the genesis and not the fixture.
    #[test]
    fn t53_the_handshake_refuses_a_drill_and_public_testnet_12_to_each_other() {
        use kaspa_consensus_core::config::drill::PalwDrillSaltV1;
        use kaspa_consensus_core::config::params::{Params, palw_t12_drill_params_v1};
        use kaspa_consensus_core::network::{NetworkId, NetworkType};
        let public = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        let drill = palw_t12_drill_params_v1(&PalwDrillSaltV1::from_bytes([0x53; 32]).unwrap());
        let other = palw_t12_drill_params_v1(&PalwDrillSaltV1::from_bytes([0x35; 32]).unwrap());
        let version_of = |p: &Params| {
            Version::new(
                None,
                kaspa_utils::networking::PeerId::from_slice(&[0x53; 16]).unwrap(),
                p.network_name(),
                None,
                PROTOCOL_VERSION,
                p.genesis.hash.as_bytes().to_vec(),
                p.consensus_params_id().as_bytes().to_vec(),
                p.consensus_identity_id().as_bytes().to_vec(),
                p.consensus_schedule_id().as_bytes().to_vec(),
                Vec::new(),
                0,
            )
        };
        assert_eq!(public.network_name(), drill.network_name(), "the premise: one network name");
        let name = public.network_name();

        for (what, local, peer) in
            [("public ← drill", &public, &drill), ("drill ← public", &drill, &public), ("drill ← other drill", &drill, &other)]
        {
            let verdict = handshake_rules_verdict_v1(&name, local.genesis.hash, local, &version_of(peer));
            assert!(matches!(verdict, Err(ProtocolError::WrongGenesis(..))), "{what}: refused on the genesis, got {verdict:?}");
        }

        // The genesis forged to public testnet-12's: the fingerprint still refuses it, and the
        // identity id is no escape.
        let mut forged = version_of(&drill);
        forged.genesis_hash = public.genesis.hash.as_bytes().to_vec();
        assert_ne!(forged.consensus_identity_id, public.consensus_identity_id().as_bytes().to_vec());
        let verdict = handshake_rules_verdict_v1(&name, public.genesis.hash, &public, &forged);
        assert!(matches!(verdict, Err(ProtocolError::WrongConsensusParams(..))), "refused on the fingerprint, got {verdict:?}");

        for (what, p) in [("public", &public), ("drill", &drill)] {
            assert!(
                matches!(handshake_rules_verdict_v1(&name, p.genesis.hash, p, &version_of(p)), Ok(false)),
                "{what} accepts itself"
            );
        }
    }

    /// **A peer kept below the fence it lacks is dropped when this node reaches that fence, and
    /// not one score before** (ADR-0072 SA-2, 2026-09-10).
    ///
    /// The explorer node synced testnet-11 from an empty datadir, met six un-upgraded peers at its
    /// own DAA 0 — kept, correctly, since neither side had reached 2400 — and still held all six
    /// after its IBD reached DAA 3,158, until they were kicked by hand. The properties below are
    /// built the way the handshake stores them; `fork_id_rejudge_v1` is what `rejudge_fork_ids`
    /// runs on each connected peer.
    #[test]
    fn a_peer_kept_below_the_fence_is_dropped_when_this_node_reaches_it() {
        use kaspa_consensus_core::config::params::Params;
        use kaspa_consensus_core::fork_id_v1::{ForkIdMismatch, ForkIdV1, fork_id_v1};
        use kaspa_consensus_core::network::{NetworkId, NetworkType};
        const ADR_0095: u64 = 2400;
        // The two builds differ in ONE fence — ADR-0095's, at 2400 — and in nothing else. An earlier
        // version of this test spelled out the fences scheduled above 2400 and cleared them by hand
        // so it could also spell out what the un-upgraded peer announces next; every later flag day
        // made that list wrong, and the failure named a height rather than the property. Both the
        // peer's next fence and this build's are now read from the schedule, so the test pins the
        // BEHAVIOUR — kept below the disputed fence, dropped at it — and nothing about when the
        // fences after it happen to fall.
        let upgraded = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 11));
        let mut un_upgraded = upgraded.clone();
        un_upgraded.palw_model_benefits = None;

        let stored = |params: &Params, local_daa: u64, peer: ForkIdV1| {
            fork_id_fields_v1(params, local_daa, peer.fired.as_bytes().as_slice(), peer.next)
        };

        // The premise, asserted rather than assumed: below 2400 the two builds agree about every
        // fence, and 2400 is the next one this build expects — so a fence scheduled between the
        // handshake height and 2400 fails HERE, naming itself, instead of turning the refusal into
        // an agreement further down.
        let peer_fork = fork_id_v1(&un_upgraded, 2270);
        assert_eq!(fork_id_v1(&upgraded, 2270).next, ADR_0095, "the disputed fence is the next one this build expects");
        assert_ne!(peer_fork.next, ADR_0095, "the un-upgraded build does not carry the disputed fence");

        // The explorer node's case: met at this node's DAA 0.
        let old_peer = stored(&upgraded, 0, peer_fork);
        assert_eq!(old_peer.fork_id_refusal_height, Some(ADR_0095));
        for daa in [0, 1150, 2270, ADR_0095 - 1] {
            assert_eq!(fork_id_rejudge_v1(&upgraded, daa, &old_peer), None, "kept at {daa}");
        }
        for daa in [ADR_0095, 3_158] {
            assert_eq!(
                fork_id_rejudge_v1(&upgraded, daa, &old_peer),
                Some((ForkIdMismatch::NextFenceDiffers { expected: ADR_0095, got: peer_fork.next }, ADR_0095)),
                "dropped at {daa}"
            );
        }

        // The mirror: an un-upgraded node that kept an upgraded peer at 2241 drops it at 2400.
        let new_peer = stored(&un_upgraded, 2241, fork_id_v1(&upgraded, 2241));
        assert_eq!(new_peer.fork_id_refusal_height, Some(ADR_0095));
        assert_eq!(fork_id_rejudge_v1(&un_upgraded, ADR_0095 - 1, &new_peer), None);
        assert!(fork_id_rejudge_v1(&un_upgraded, ADR_0095, &new_peer).is_some());

        // A peer on this build is never judged again, whatever the heights — and neither is one from
        // a build with no fork-id field on a network whose gate is not armed.
        // (met at the score it is judged at: a connection made BEFORE a crossed fence is re-made at the crossing — see
        // `a_connection_kept_since_before_a_fence_is_dropped_when_this_node_crosses_it`)
        for daa in [0, ADR_0095, 3_158, u64::MAX] {
            let same = stored(&upgraded, daa, fork_id_v1(&upgraded, daa));
            assert_eq!(same.fork_id_refusal_height, None);
            assert_eq!(fork_id_rejudge_v1(&upgraded, daa, &same), None, "same build at {daa}");
        }
        let disarmed = Params::from(NetworkId::new(NetworkType::Mainnet));
        let absent = fork_id_fields_v1(&disarmed, 0, &[], u64::MAX);
        assert_eq!(absent.fork_id_refusal_height, None);
        assert_eq!(fork_id_rejudge_v1(&disarmed, u64::MAX, &absent), None);
    }

    /// **A connection kept since before a fence is dropped when this node crosses it, whatever the handshake said** (the
    /// int-11 drill, 2026-10-03).
    ///
    /// Two in-process nodes of different schedules: the armed build carries the fence at 2400, the old one does not. Met at
    /// DAA 0 the old node announces `next = 1150` — this build's own next fence — so the snapshot AGREES and
    /// `fork_id_refusal_height` is `None` (the gap `palw_hb_transparency_same_chain_fence` measured): before this fix the
    /// connection was never judged again, the old node kept relaying, disqualified every block past 2400 and stalled at
    /// 2399, and only a reconnect logged the refusal. Now the crossing re-judges it; a connection made after the crossing,
    /// or whose announcement proves it carries the fence, is kept.
    #[test]
    fn a_connection_kept_since_before_a_fence_is_dropped_when_this_node_crosses_it() {
        use kaspa_consensus_core::config::params::Params;
        use kaspa_consensus_core::fork_id_v1::{ForkIdMismatch, fork_id_v1};
        use kaspa_consensus_core::network::{NetworkId, NetworkType};
        const FENCE: u64 = 2400;
        let armed = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 11));
        let mut old = armed.clone();
        old.palw_model_benefits = None;
        assert!(
            armed.fence_schedule_v1().contains(&FENCE) && !old.fence_schedule_v1().contains(&FENCE),
            "the premise: they differ in the fence"
        );

        // Met at DAA 0: both announce the same next fence, so nothing in the snapshot disputes anything.
        let old_at_0 = fork_id_v1(&old, 0);
        assert_eq!(old_at_0.next, fork_id_v1(&armed, 0).next, "the premise: the announcements agree below the first fence");
        let met_at_0 = fork_id_fields_v1(&armed, 0, old_at_0.fired.as_bytes().as_slice(), old_at_0.next);
        assert_eq!(met_at_0.fork_id_refusal_height, None, "the gap: the handshake snapshot never turns into a refusal");
        for daa in [0, 1_149] {
            assert_eq!(fork_id_rejudge_v1(&armed, daa, &met_at_0), None, "kept while no gate fence has been crossed, at {daa}");
        }
        // (Every gate fence is a crossing: a snapshot taken at 0 proves nothing about 1,150 either, so the connection is
        // re-made there too — a reconnect costs a handshake, and each fence is crossed once.)
        assert!(fork_id_rejudge_v1(&armed, 1_150, &met_at_0).is_some());
        for daa in [FENCE, FENCE + 1] {
            assert_eq!(
                fork_id_rejudge_v1(&armed, daa, &met_at_0),
                Some((ForkIdMismatch::NotCarriedPastCrossedFence { fence: FENCE }, FENCE)),
                "dropped once this node is at {daa}"
            );
        }
        assert!(
            matches!(fork_id_rejudge_v1(&armed, 9_000, &met_at_0), Some((ForkIdMismatch::NotCarriedPastCrossedFence { .. }, _))),
            "and still, at any later score, until it is re-made"
        );
        // After the refusal the peer reconnects and is judged on a fresh announcement at the crossed height: the old node is
        // refused outright (it lacks the fence), and a node that carries it — met past the fence — is kept for good.
        let old_now = fork_id_v1(&old, FENCE);
        assert!(
            kaspa_consensus_core::fork_id_v1::evaluate_fork_id_v1(&armed, FENCE, old_now.fired.as_bytes().as_slice(), old_now.next)
                .refuses(),
            "the old build, reconnecting, is refused at the handshake"
        );
        let new_now = fork_id_v1(&armed, FENCE);
        let reconnected = fork_id_fields_v1(&armed, FENCE, new_now.fired.as_bytes().as_slice(), new_now.next);
        assert_eq!(fork_id_rejudge_v1(&armed, FENCE + 500, &reconnected), None, "a peer that carries the fence is kept");
        // A peer already past the fence when this node meets it below it proves the fence in its announcement: kept.
        let ahead = fork_id_fields_v1(&armed, FENCE - 10, new_now.fired.as_bytes().as_slice(), new_now.next);
        // Even an ahead peer with an identical fired-height digest can carry
        // a different PQ descriptor. A pre-cut connection must be rechecked.
        let mut different = ahead.clone();
        different.t12_pq_params_mismatch_at = Some(FENCE);
        assert_eq!(fork_id_rejudge_v1(&armed, FENCE - 1, &different), None);
        assert_eq!(fork_id_rejudge_v1(&armed, FENCE, &different), Some((ForkIdMismatch::T12PqParamsDiffer, FENCE)));
        assert_eq!(fork_id_rejudge_v1(&armed, FENCE + 5, &ahead), None, "an announcement that proves the fence is not dropped");
        // A network whose gate is not armed never drops anyone on a crossing.
        let disarmed = Params::from(NetworkId::new(NetworkType::Mainnet));
        let absent = fork_id_fields_v1(&disarmed, 0, &[], u64::MAX);
        assert_eq!(fork_id_rejudge_v1(&disarmed, u64::MAX, &absent), None);
    }

    /// **A node's own reserved funding outpoints are answerable, and de-duplicated** (audit3 H12).
    ///
    /// Found in production, not by reading: `wallet send` from the producer's pay address selected
    /// the panel's `--palw-fee-outpoint` and was rejected only because the panel's own carrier had
    /// already spent it in the mempool that second. Had the timing differed the send would have
    /// succeeded and taken the panel's funding — and a panel that cannot carry a lifecycle object
    /// is the failure the M2-10 startup gate exists to prevent: "not a lost dispute, it is a
    /// slashed bond". H3 taught the wallet about consensus-locked collateral; this is the second
    /// reserved outpoint, and it is node-local so consensus cannot answer for it.
    #[test]
    fn reserved_outpoints_are_declared_once_and_come_back_sorted() {
        use kaspa_consensus_core::tx::{TransactionId, TransactionOutpoint};
        let reserved = ReservedOutpoints::default();
        assert!(reserved.all().is_empty(), "a node reserves nothing until its panel says so");

        let configured = TransactionOutpoint { transaction_id: TransactionId::from_u64_word(0xBB), index: 41 };
        let rolling = TransactionOutpoint { transaction_id: TransactionId::from_u64_word(0xAA), index: 0 };
        reserved.reserve(configured);
        reserved.reserve(rolling);
        reserved.reserve(configured); // the panel re-declares on every tick

        let all = reserved.all();
        assert_eq!(all.len(), 2, "re-declaring is idempotent; both the configured and the rolling outpoint are held");
        assert_eq!(all[0], rolling, "and the answer is ordered, so two readers of this RPC agree");
        assert_eq!(all[1], configured);

        // The property the wallet actually depends on: the panel's fee outpoint is in the set the
        // node hands out, so the input selector can skip it.
        assert!(all.contains(&configured), "the configured --palw-fee-outpoint must be answerable");
    }

    #[test]
    fn fee_reservations_require_a_live_unambiguous_successor() {
        let point = |i| TransactionOutpoint::new(TransactionId::from_u64_word(i), 0);
        let book = ReservedOutpoints::default();
        book.reserve_successor(point(1), point(2));
        assert_eq!(book.all(), [point(2)]);
        assert!(book.successor_probes(64).is_empty());
        book.reserve_successor(point(2), point(3));
        book.reserve_successor(point(2), point(3));
        let old = book.successor_probes(64);
        assert_eq!(old, [point(3)]);
        assert_eq!(book.project(&old), [point(3)]);
        book.reserve_successor(point(3), point(4));
        assert_eq!(book.project(&old), book.all(), "pending change arrived during the read");
        book.reserve_successor(point(3), point(5));
        book.reserve_successor(point(3), point(4));
        assert!(book.successor_probes(64).is_empty());
        assert_eq!(book.project(&[point(4)]), book.all(), "replacement is ambiguous");
        let many = ReservedOutpoints::default();
        for i in 0..64 {
            many.reserve(point(i));
            many.reserve_successor(point(i), point(i + 100));
        }
        assert_eq!(many.successor_probes(64).len(), 64);
        many.reserve(point(64));
        many.reserve_successor(point(64), point(164));
        assert!(many.successor_probes(64).is_empty());
        assert_eq!(many.all().len(), 130);
    }

    #[test]
    #[ignore = "requires T12_FEE_AUDIT, audited spent, live and unknown rows"]
    fn fee_reservations_replay_public_history() {
        let parse = |s: &str| {
            let (id, index) = s.split_once(':').unwrap();
            TransactionOutpoint::new(id.parse().unwrap(), index.parse().unwrap())
        };
        let data = std::fs::read_to_string(std::env::var("T12_FEE_AUDIT").unwrap()).unwrap();
        let book = ReservedOutpoints::default();
        let mut expected = Vec::new();
        let mut live = Vec::new();
        for line in data.lines() {
            let fields = line.split_ascii_whitespace().collect::<Vec<_>>();
            match fields.as_slice() {
                ["spent", from, to] => {
                    book.reserve(parse(from));
                    book.reserve_successor(parse(from), parse(to));
                }
                ["live", point, count] => {
                    live.push((parse(point), count.parse::<usize>().unwrap()));
                    expected.push(parse(point));
                }
                ["unknown", point] => {
                    book.reserve(parse(point));
                    expected.push(parse(point));
                }
                _ => panic!("invalid fee audit record"),
            }
        }
        let full = book.all();
        let probes = book.successor_probes(64);
        assert_eq!((full.len(), probes.len(), expected.len()), (763, 3, 7));
        live.sort_by_key(|(_, n)| *n);
        assert_eq!(live.iter().map(|(_, n)| *n).collect::<Vec<_>>(), [209, 232, 315]);
        for (tip, count) in live {
            assert!(probes.contains(&tip));
            let remaining: Vec<_> = probes.iter().copied().filter(|p| *p != tip).collect();
            let restored = book.project(&remaining);
            assert_eq!(restored.len(), 7 + count);
            assert!(expected.iter().all(|p| restored.contains(p)));
        }
        expected.sort_unstable_by_key(|p| (p.transaction_id, p.index));
        assert_eq!(book.project(&probes), expected);
        assert_eq!(book.project(&[]), full);
        assert_eq!(book.all(), full);
        assert_eq!(book.inner.read().len(), 763);
        let bytes = |entries: &[TransactionOutpoint]| {
            let rows = entries.iter().map(|p| format!(r#""{}:{}""#, p.transaction_id, p.index)).collect::<Vec<_>>();
            rows.join(",").len() + 2
        };
        println!(
            "fee audit: JSON array bytes {} -> {}, retained rows {}, capacity {}, link bytes per entry {}",
            bytes(&full),
            bytes(&expected),
            full.len(),
            book.inner.read().capacity(),
            std::mem::size_of::<FeeLinks>()
        );
    }

    #[test]
    #[ignore = "requires T12_FEE_FOLLOW from scripts/ops/testnet12_fee_follow.py"]
    fn fee_reservations_replay_public_follow() {
        let parse = |s: &str| {
            let (id, index) = s.split_once(':').unwrap();
            TransactionOutpoint::new(id.parse().unwrap(), index.parse().unwrap())
        };
        let sorted = |mut points: Vec<TransactionOutpoint>| {
            points.sort_unstable_by_key(|p| (p.transaction_id, p.index));
            points
        };
        let data = std::fs::read_to_string(std::env::var("T12_FEE_FOLLOW").unwrap()).unwrap();
        let book = ReservedOutpoints::default();
        let mut protected = Vec::new();
        let mut chains = Vec::new();
        let mut common = 0;
        for line in data.lines() {
            let mut fields = line.split_ascii_whitespace();
            match fields.next().unwrap() {
                kind @ ("common" | "unknown") => {
                    let point = parse(fields.next().unwrap());
                    assert!(fields.next().is_none());
                    if kind == "common" {
                        common += 1;
                    }
                    book.reserve(point);
                    protected.push(point);
                }
                "chain" => {
                    let prior = fields.next().unwrap().parse::<usize>().unwrap();
                    let path = fields.map(parse).collect::<Vec<_>>();
                    book.reserve(path[0]);
                    for pair in path[..=prior].windows(2) {
                        book.reserve_successor(pair[0], pair[1]);
                    }
                    chains.push((prior, path));
                }
                _ => panic!("invalid fee follow record"),
            }
        }
        assert_eq!((common, protected.len()), (25, 29));
        let lengths = chains.iter().map(|(prior, path)| (*prior, path.len() - 1 - *prior)).collect::<Vec<_>>();
        assert_eq!(lengths, [(315, 8), (232, 9), (209, 9)]);
        let old = chains.iter().map(|(prior, path)| path[*prior]).collect::<Vec<_>>();
        let new = chains.iter().map(|(_, path)| *path.last().unwrap()).collect::<Vec<_>>();
        assert_eq!(book.all().len(), 788);
        assert_eq!(sorted(book.successor_probes(64)), sorted(old.clone()));
        assert_eq!(book.project(&old), sorted([protected.clone(), old.clone()].concat()));
        for (prior, path) in &chains {
            for pair in path[*prior..].windows(2) {
                book.reserve_successor(pair[0], pair[1]);
            }
        }
        let full = book.all();
        assert_eq!(full.len(), 814);
        assert_eq!(book.project(&old), full, "stale confirmations cannot hide a replaced tail");
        let compact = sorted([protected, new.clone()].concat());
        assert_eq!(compact.len(), 32);
        assert_eq!(sorted(book.successor_probes(64)), sorted(new.clone()));
        assert_eq!(book.project(&new), compact);
        // Simulate each branch losing its newest output. The old tail may
        // again be unspent. Keep both reservations until a fresh lookup.
        for (i, (_, path)) in chains.iter().enumerate() {
            let mut confirmed = new.clone();
            confirmed.remove(i);
            let restored = book.project(&confirmed);
            assert!(restored.contains(&old[i]) && restored.contains(&new[i]));
            let mut expected = compact.clone();
            expected.extend_from_slice(&path[..path.len() - 1]);
            assert_eq!(restored, sorted(expected));
            let fresh = book.successor_probes(64);
            assert_eq!(sorted(fresh.clone()), sorted(new.clone()));
            assert_eq!(book.project(&fresh), compact, "new tail re-confirmed");
        }
        assert_eq!(book.project(&[]), full);
        assert_eq!(book.all(), full, "projection must not discard recovery records");
        let array_bytes = |rows: &[TransactionOutpoint]| {
            2 + rows.iter().map(|p| format!(r#""{}:{}""#, p.transaction_id, p.index).len()).sum::<usize>()
                + rows.len().saturating_sub(1)
        };
        println!(
            "fee follow: retained={} capacity={} projected={} JSON array bytes {} -> {}",
            full.len(), book.inner.read().capacity(), compact.len(), array_bytes(&full), array_bytes(&compact)
        );
    }

    /// **One peer's `found: false` must not end a node's life** (audit3 H2/H9).
    ///
    /// The server holds exactly one pruning-point snapshot and serves it only on an exact match, so
    /// `found: false` is what any peer answers once its own pruning point has advanced — which it
    /// does routinely during a multi-minute header sync. That answer used to reach
    /// `chain_participation().quarantine()`, whose only exit is an operator restarting with
    /// `--clear-quarantine`: the node stopped mining, stopped attesting, and reported
    /// `is_synced=false` across restarts, for a chain it had committed correctly.
    #[test]
    fn a_sidecar_shortfall_is_retried_and_a_chain_failure_is_not() {
        // A chain that did not finish syncing is the case quarantine exists for — unchanged, and
        // it does not wait for a count.
        assert!(post_commit_failure_should_quarantine(false, 0));
        assert!(post_commit_failure_should_quarantine(false, 1));

        // A sidecar shortfall is survivable while there is another peer to ask…
        assert!(!post_commit_failure_should_quarantine(true, 1), "the FIRST refusal must not be fatal");
        for seen in 1..FlowContext::SIDECAR_SHORTFALL_TOLERANCE {
            assert!(!post_commit_failure_should_quarantine(true, seen), "shortfall {seen} is still retryable");
        }
        // …and finite, because a node that can get its sidecars from nobody really is running a
        // chain it cannot vouch for.
        assert!(post_commit_failure_should_quarantine(true, FlowContext::SIDECAR_SHORTFALL_TOLERANCE));
        assert!(post_commit_failure_should_quarantine(true, FlowContext::SIDECAR_SHORTFALL_TOLERANCE + 5));
        assert!(FlowContext::SIDECAR_SHORTFALL_TOLERANCE > 1, "a tolerance of one is the old behaviour wearing a counter");
    }

    /// **A log formatter fed by an unauthenticated peer cannot be an amplifier** (audit3 H11).
    ///
    /// `describe_fingerprint` is called on three peer-controlled `bytes` fields inside
    /// `initialize_connection`, before the peer is registered in the hub or given a flow. It used
    /// to be one heap allocation per input byte and two output bytes per input byte, with the
    /// transport accepting messages up to 1 GB and the proto declaring the fields as plain `bytes`
    /// with no cap: one connection, one upload, ~10^9 allocations and a ~2 GiB String.
    #[test]
    fn describe_fingerprint_is_bounded_by_the_field_width_not_by_the_peer() {
        let cap = kaspa_p2p_lib::convert::messages::MAX_HANDSHAKE_FINGERPRINT_BYTES;
        assert_eq!(describe_fingerprint(&[]), "absent (peer predates this field)");
        assert_eq!(describe_fingerprint(&[0xab, 0xcd]), "abcd");

        // A full-width fingerprint renders whole — the diagnostic still does its job.
        let full = vec![0x5au8; cap];
        assert_eq!(describe_fingerprint(&full).len(), cap * 2, "a real fingerprint is shown in full");

        // And an absurd one renders SHORT, and says so.
        let absurd = vec![0u8; 8 << 20];
        let rendered = describe_fingerprint(&absurd);
        assert!(rendered.len() < cap * 2 + 64, "the rendering is bounded, got {} chars", rendered.len());
        assert!(rendered.contains("oversized"), "and it names what happened: {rendered}");
    }

    #[test]
    fn rpc_priority_is_high_only_for_attestation_shards() {
        assert_eq!(rpc_transaction_priority(&tx(SUBNETWORK_ID_STAKE_ATTESTATION_SHARD)), Priority::High);
        assert_eq!(rpc_transaction_priority(&tx(SUBNETWORK_ID_NATIVE)), Priority::Low);
    }

    #[test]
    fn low_priority_rpc_broadcasts_are_throttled() {
        assert!(!rpc_transaction_should_throttle_broadcast(Priority::High));
        assert!(rpc_transaction_should_throttle_broadcast(Priority::Low));
    }
}

/// LIVE-R1: what a confirmed verified resync reports (the daemon writes it beside the data directory).
#[derive(Clone, Debug)]
pub struct ResyncReport {
    pub confirmed_unix_ms: u64,
    pub sink: BlockHash,
    pub sink_daa: u64,
    pub confirming_outbound_peers: usize,
    pub eligible_outbound_peers: usize,
}

/// LIVE-R1: called once when a verified resync is confirmed.
pub type ResyncReporter = Arc<dyn Fn(&ResyncReport) + Send + Sync>;

struct BootConsensusIdsV1 {
    params: Hash256,
    identity: Hash256,
    schedule: Hash256,
}

pub struct FlowContextInner {
    pub node_id: PeerId,
    pub consensus_manager: Arc<ConsensusManager>,
    pub config: Arc<Config>,
    // The final Config is immutable. Its Params hashes include the full genesis registry;
    // neither reconnecting a peer nor reviewing an IBD candidate should serialize it again.
    boot_consensus_ids: OnceLock<BootConsensusIdsV1>,
    /// At cold start the selected ledger survives but the authenticated Original cache is empty.
    pub(crate) qf1_cold_material: crate::ibd::ColdOriginalRefill,
    hub: Hub,
    orphans_pool: AsyncRwLock<OrphanBlocksPool>,
    shared_block_requests: Arc<Mutex<HashMap<BlockHash, RequestScopeMetadata>>>,
    transactions_spread: Arc<AsyncRwLock<TransactionsSpread>>,
    shared_transaction_requests: Arc<Mutex<HashMap<TransactionId, RequestScopeMetadata>>>,
    // kaspa-pq EVM Lane §14.2: pending-EVM-tx gossip state, fully separate from
    // the UTXO tx spread (independent queue, longer batching interval).
    evm_transactions_spread: EvmTransactionsSpread,
    shared_evm_transaction_requests: Arc<Mutex<HashMap<EvmH256, RequestScopeMetadata>>>,
    // ADR-0115: ticks of the EVM relay's own clock (`evm_relay_tick`), independent of block arrival.
    evm_relay_ticks: AtomicU64,
    // kaspa-pq EVM Lane §14.2 / §9.2: pending EVM deposit-claim gossip state.
    // Identity is the deposit-lock outpoint (one claim per lock); same low-priority
    // profile as the EVM-tx spread.
    evm_deposit_claims_spread: AsyncRwLock<EvmDepositClaimsSpread>,
    shared_evm_deposit_claim_requests: Arc<Mutex<HashMap<TransactionOutpoint, RequestScopeMetadata>>>,
    is_ibd_running: Arc<AtomicBool>,
    ibd_metadata: Arc<RwLock<Option<IbdMetadata>>>,
    /// Identifies the IBD attempt that currently owns the participation state, so one that finishes
    /// late cannot restore a state the node has already moved past.
    ibd_lease: Arc<RwLock<Option<IbdLease>>>,
    /// Chains peers advertised while an IBD held the latch, keyed by chain rather than by peer.
    ibd_candidates: Arc<RwLock<IbdCandidateRegistry>>,
    /// LIVE-R1 N2: which chain this node's peers relay, for the partition watchdog
    /// (`flowcontext::partition_watch`).
    /// Watch observations and native-resync ownership share one lock: an expired ordinary verdict
    /// must never release a newly armed native hold. No await or reporter callback holds this lock.
    partition_participation: Arc<Mutex<crate::flowcontext::partition_refresh::PartitionParticipation>>,
    /// The chain this node has decided to sync next, reserved so that cancelling an IBD hands the
    /// latch to the winner rather than to whoever relays first. See [`PreferredIbdCandidate`].
    preferred_ibd_candidate: Arc<RwLock<Option<PreferredIbdCandidate>>>,
    /// Wakes the flow that should serve a reserved candidate, so the handoff does not depend on that
    /// peer happening to relay something.
    handoff_tx: broadcast::Sender<CandidateId>,
    /// Nominates a candidate for proof verification. Broadcast because only the IBD flow of a peer
    /// that actually offers the chain can fetch its proof — `PruningPointProof` is routed to that
    /// flow — and every idle IBD flow listens to see whether the nomination is theirs to serve.
    challenger_tx: broadcast::Sender<CandidateId>,
    /// Set once `staging.commit()` has swapped in a new active consensus during the running IBD.
    /// A failure after this point is not a no-op — see `finish_ibd_after_failure`.
    active_consensus_replaced: Arc<AtomicBool>,
    /// Consecutive post-commit IBDs that failed ONLY because a peer could not serve a
    /// pruning-point sidecar (audit3 H2/H9). Reset by any IBD that gets past them.
    sidecar_shortfalls: Arc<std::sync::atomic::AtomicU32>,
    /// **Outpoints this NODE has reserved and no wallet may spend** (audit3 H12).
    ///
    /// The PALW panel funds every lifecycle object it carries — a court disclosure, a verdict, a
    /// quorum — from `--palw-fee-outpoint` or the rolling outpoint it persists from one. That
    /// output sits at the producer's own pay address, which is also where its mining rewards land,
    /// so it is exactly what an operator's `wallet send` selects. Nothing told the wallet, and the
    /// consequence is the one the M2-10 startup gate exists to prevent: a node that can open claims
    /// and cannot answer for them, which on a clocked ladder "is not a lost dispute, it is a
    /// slashed bond".
    ///
    /// Node-local rather than chain state, which is why it lives here and not in consensus: the
    /// chain has no opinion about which of a producer's outputs its own panel intends to spend.
    palw_reserved_outpoints: Arc<ReservedOutpoints>,
    /// **The directory this node's PALW panel serves material from** (ADR-0084 Decision 5) —
    /// `None` on a node running no panel. Node-local like the reserved outpoints above, and
    /// published over the same wallet-facing RPC for the same reason: a submitter on this host
    /// must stage a claim's material and answer envelope where THIS panel reads, and the
    /// directory is derived from the app dir rather than named by any flag.
    palw_retention_dir: RwLock<Option<std::path::PathBuf>>,
    /// **What this node's producer and panel are doing** (ADR-0122 §6.5), for `getPalwNodeStatus`
    /// — the facts that until now only the node's log said: why the producer holds, how many draws
    /// it has made, its last block, whether a panel runs. Node-local, like the two above.
    palw_runtime: RwLock<PalwNodeRuntimeV1>,
    pub address_manager: Arc<Mutex<AddressManager>>,
    connection_manager: RwLock<Option<Arc<ConnectionManager>>>,
    mining_manager: MiningManagerProxy,
    pub(crate) tick_service: Arc<TickService>,
    notification_root: Arc<ConsensusNotificationRoot>,

    // Special sampling logger used only for high-bps networks where logs must be throttled
    block_event_logger: Option<BlockEventLogger>,

    bps: usize,

    // Orphan parameters
    orphan_resolution_range: u32,
    max_orphans: usize,

    // Mining rule engine
    mining_rule_engine: Arc<MiningRuleEngine>,

    /// ADR-0042 Decision 7 transport: the PALW material/receipt gossip's dedup, caps and inbox.
    /// Present on every node (the state is a few KB); active only where the flow feeds it, and the
    /// flow refuses everything on a network with no ConsensusV2 ruleset.
    palw_gossip: crate::palw_gossip::PalwGossipCenter,
    palw_prefix_history: crate::palw_prefix_history::PalwPrefixHistoryBrokerV1,

    /// ADR-0125 §7.3: round blocks by permit — one relayed a permit, and the evidence of two.
    palw_round_relay: crate::palw_round_relay::PalwRoundRelayV1,
    /// RFC-0008 v2 §10.3: the EXEC v2 lane's relay memory (node-local backpressure).
    palw_exec_v2_relay: crate::palw_exec_v2_relay::PalwExecV2RelayV1,

    /// The 2026-09-24 heartbeat audit, H2: heartbeats by slot — one announced a slot.
    palw_heartbeat_relay: crate::palw_heartbeat_relay::PalwHeartbeatRelayV1,
}

/// **This node's PALW runtime** (ADR-0122 §6.5): the producer's state and why, its counts and its
/// last block, and whether a panel runs. Written by the producer and the panel, read by
/// `getPalwNodeStatus`. Every field is what the node's own log already prints; this is the same
/// fact where a program can read it without a log on the same host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PalwNodeRuntimeV1 {
    // Local scheduling only. RPC exposes the existing hold, never the monotonic clock.
    base_cadence: Option<(Instant, Duration, u64)>,
    // Source intake only. Do not overwrite the underlying producer status.
    source_storage_hold_since: Option<u64>,
    /// `off` (no producer), `disabled`, `syncing`, `holding`, `drawing`, `stopped`.
    pub producer_state: &'static str,
    /// The hold's or the refusal's sentence, as the producer logs it; empty while drawing.
    pub producer_reason: String,
    /// Unix seconds at which the state or its reason last changed.
    pub producer_since_unix: u64,
    pub producer_bond: String,
    pub producer_class: String,
    pub draws: u64,
    pub produced_blocks: u64,
    pub receipt_blocks: u64,
    pub network_lost: u64,
    pub last_block: String,
    pub last_block_unix: u64,
    pub last_draw_unix: u64,
    pub panel_running: bool,
    pub panel_submitter: bool,
    /// Per-class facts this node's panel last published: artifact, working set, replay, hold.
    pub panel_classes: Vec<PalwLocalPanelClassV1>,
    /// **The memory reservation ledger, as last published** (ADR-0151 follow-up, items 3 and 6):
    /// the operator's declared per-node share (0 = none declared), the host's live headroom
    /// (0 = the platform cannot say), what this process's duties hold, and what one more duty may
    /// take. `memory_bounded` is false when neither bound is known and every request is granted.
    pub memory_share_bytes: u64,
    pub memory_headroom_bytes: u64,
    pub memory_reserved_bytes: u64,
    pub memory_available_bytes: u64,
    pub memory_bounded: bool,
    /// Who holds what, rendered: `producer of class … job … (7.90 GiB); …` — the line a hold
    /// names, so an OOM is never again diagnosed from `dmesg`.
    pub memory_holders: String,
    /// **The selected chain's last blocks, by lane** (`palw_lane_watch`, the 2026-09-23 route-matrix
    /// audit's #1): how many the window holds, how many carried PALW work (an attempt of either
    /// attempt lane, or a receipt spend — never the round blocks merged beside them, which the mix
    /// line counts apart), how many were heartbeats, the newest work block's DAA (0 = none in the
    /// window), the one-line mix, and the alarm — empty unless the node is nearly synced and the
    /// newest 30 selected-chain blocks carry no PALW work. Lanes, not blocks: a heartbeat-only chain
    /// passes every block-count check.
    pub lane_window_blocks: u64,
    pub lane_work_blocks: u64,
    pub lane_heartbeat_blocks: u64,
    pub lane_last_work_daa: u64,
    pub lane_mix: String,
    pub lane_alarm: String,
    /// **The verification debt, as last published** (the 2026-10-01 panel backlog; `getPalwNodeStatus`
    /// `verification`): `key=value` pairs from the three places that know it — the memory ledger's
    /// readings with and without the reclaimable pages, the seat's slots, schedule and receipts filed
    /// in the last hour, and the producer's backpressure gate. Empty until the owner first publishes.
    pub verification_memory: String,
    pub verification_seat: String,
    pub verification_producer: String,
    /// RFC-0007: this seat's verification vertices (`vertex_*=` pairs), published by the panel; empty below the fence.
    pub verification_vertex: String,
    /// RFC-0006's pre-fence shadow: the cell verifier's agreement with the whole replay (`shard_shadow_*` pairs).
    pub verification_shard_shadow: String,
}

/// One class this node's panel is (or is not) serving.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PalwLocalPanelClassV1 {
    pub class_id: String,
    pub model_name: String,
    pub seat_id: String,
    pub artifact_loaded: bool,
    pub artifact_root: String,
    /// A full-seat replay's whole need — the figure the pre-check compares.
    pub working_set_bytes: u64,
    pub replay_capable: bool,
    pub hold_code: String,
    pub hold_message: String,
    /// **The resource profile, by role** (ADR-0151 follow-up, items 1 and 6): the representation
    /// this node holds the class's cache in (`A16-KV-i16`, …; empty for a family without one), the
    /// artifact's resident bytes (its file plus the tables derived at load), and what each role
    /// needs on this node — the same derivation the gates reserve. `partial_seat_working_set_bytes`
    /// is the widest segment's, which ends where the job ends and so equals the full seat's until a
    /// server can hand a seat the checkpoint at its segment's start.
    pub runtime_profile: String,
    pub artifact_resident_bytes: u64,
    pub producer_working_set_bytes: u64,
    pub full_seat_working_set_bytes: u64,
    pub partial_seat_working_set_bytes: u64,
    /// Whether the ledger could cover each role NOW — capacity, never capability on the chain.
    pub producer_capable: bool,
    pub full_seat_capable: bool,
    pub partial_seat_capable: bool,
}

impl PalwNodeRuntimeV1 {
    /// Record in the same runtime write as the successful G14 BASE submission.
    pub fn begin_base_cadence(&mut self, submitted: Instant, interval: Duration) {
        self.base_cadence = Some((submitted, interval, self.last_block_unix));
    }

    /// Only the producer samples its local volume. A status RPC must never
    /// start a scan, wait for disk I/O or expose a local directory name.
    pub fn set_source_storage_hold(&mut self, blocked: bool) {
        if blocked {
            self.source_storage_hold_since.get_or_insert_with(unix_now_secs);
        } else {
            self.source_storage_hold_since = None;
        }
    }

    /// A model or funding hold may be visited before the producer checks its
    /// cadence. A source request cannot unblock that clock. Keep the actual
    /// hold intact so it becomes visible again at the original boundary.
    fn producer_snapshot(mut self, now: Instant) -> Self {
        if let Some(since) = self.source_storage_hold_since
            && matches!(self.producer_state, "drawing" | "holding")
            && self.producer_reason != "retention storage budget paused"
        {
            self.producer_state = "holding";
            self.producer_reason = "local attempt retention unavailable".to_owned();
            self.producer_since_unix = since;
        }
        if let Some((start, interval, since)) = self.base_cadence
            && matches!(self.producer_state, "drawing" | "holding")
        {
            let wait = interval.saturating_sub(now.saturating_duration_since(start));
            if !wait.is_zero() {
                self.producer_state = "holding";
                self.producer_reason = format!("G14 BASE cadence: next attempt submission in {} ms", wait.as_millis().max(1));
                self.producer_since_unix = since;
            }
        }
        self
    }

    /// Move the producer to `state` for `reason`, stamping the time only when either changes, so
    /// `producer_since_unix` says how long it has been in the state it is in.
    pub fn set_producer(&mut self, state: &'static str, reason: &str) {
        if self.producer_state != state || self.producer_reason != reason {
            self.producer_state = state;
            self.producer_reason = reason.to_string();
            self.producer_since_unix = unix_now_secs();
        }
    }
}

#[cfg(test)]
mod base_cadence_tests {
    use super::{Duration, Instant, PalwNodeRuntimeV1};

    #[test]
    fn base_cadence_survives_intervening_holds_until_the_exact_boundary() {
        let start = Instant::now();
        let interval = Duration::from_secs(120);
        let mut runtime = PalwNodeRuntimeV1::default();
        runtime.set_producer("drawing", "");
        assert_eq!(runtime.clone().producer_snapshot(start), runtime);
        runtime.last_block_unix = 1000;
        runtime.begin_base_cadence(start, interval);
        let immediate = runtime.clone().producer_snapshot(start);
        assert_eq!(immediate.producer_state, "holding");
        assert_eq!(immediate.producer_since_unix, 1000);
        runtime.set_producer("holding", "model block opportunity unavailable");
        for ms in [87822, 89383, 89934, 119999] {
            let observed = runtime.clone().producer_snapshot(start + Duration::from_millis(ms));
            assert_eq!(observed.producer_state, "holding");
            assert!(observed.producer_reason.starts_with("G14 BASE cadence:"));
        }
        assert_eq!(runtime.clone().producer_snapshot(start + interval), runtime);
        runtime.set_producer("drawing", "");
        assert_eq!(runtime.clone().producer_snapshot(start + interval), runtime);
    }

    #[test]
    fn source_room_recovery_preserves_cadence_and_real_producer_state() {
        let now = Instant::now();
        let mut runtime = PalwNodeRuntimeV1::default();
        runtime.set_producer("holding", "waiting for selected MOE3 source request");
        let original = runtime.clone();
        runtime.set_source_storage_hold(true);
        let held = runtime.clone().producer_snapshot(now);
        assert_eq!(held.producer_reason, "local attempt retention unavailable");
        runtime.set_source_storage_hold(false);
        assert_eq!(runtime.clone().producer_snapshot(now), original);
        runtime.set_producer("drawing", "");
        runtime.set_source_storage_hold(true);
        assert_eq!(runtime.clone().producer_snapshot(now).producer_state, "holding");
        runtime.begin_base_cadence(now, Duration::from_secs(1));
        assert!(runtime.clone().producer_snapshot(now).producer_reason.starts_with("G14 BASE cadence:"));
        assert_eq!(runtime.clone().producer_snapshot(now + Duration::from_secs(1)).producer_reason, held.producer_reason);
        runtime.set_source_storage_hold(false);
        assert!(runtime.clone().producer_snapshot(now).producer_reason.starts_with("G14 BASE cadence:"));
        assert_eq!(runtime.clone().producer_snapshot(now + Duration::from_secs(1)).producer_state, "drawing");
        runtime.set_source_storage_hold(true);
        for state in ["off", "disabled", "stopped", "syncing"] {
            runtime.set_producer(state, "unavailable");
            assert_eq!(runtime.clone().producer_snapshot(now), runtime);
        }
    }

    #[test]
    fn cadence_does_not_relabel_an_unavailable_producer() {
        let mut runtime = PalwNodeRuntimeV1::default();
        let start = Instant::now();
        runtime.begin_base_cadence(start, Duration::from_secs(120));
        for state in ["disabled", "off", "syncing", "stopped"] {
            runtime.set_producer(state, "unavailable");
            assert_eq!(runtime.clone().producer_snapshot(start), runtime);
        }
    }
}

/// Unix seconds (`kaspa_core::time::unix_now` is milliseconds).
pub fn unix_now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[derive(Clone)]
pub struct FlowContext {
    inner: Arc<FlowContextInner>,
}

pub struct IbdRunningGuard {
    indicator: Arc<AtomicBool>,
}

impl Drop for IbdRunningGuard {
    fn drop(&mut self) {
        let result = self.indicator.compare_exchange(true, false, Ordering::SeqCst, Ordering::SeqCst);
        assert!(result.is_ok())
    }
}

/// Render a peer's handshake fingerprint for an error message, distinguishing "an older build that
/// does not send this" from "a different value", since the operator response differs.
/// **The outpoints this node has reserved for its own use** (audit3 H12).
///
/// Its own type rather than a bare set behind a lock, so the behaviour a wallet depends on —
/// declaring twice is idempotent, and the answer is ordered so two readers agree — is stated and
/// testable instead of being three lines inside `FlowContext`.
#[derive(Default)]
pub struct ReservedOutpoints {
    // Append-only. Indices stay stable even as the table grows, so recording a
    // link never requires another copy of either 64-byte transaction ID.
    inner: RwLock<indexmap::IndexMap<TransactionOutpoint, FeeLinks>>,
}

#[derive(Default)]
struct FeeLinks {
    previous: FeeLink,
    next: FeeLink,
}

#[derive(Default, Copy, Clone, PartialEq)]
enum FeeLink {
    #[default]
    Unknown,
    Unique(usize),
    Conflicting,
}

impl FeeLink {
    fn record(&mut self, index: usize) {
        *self = match *self {
            Self::Unknown => Self::Unique(index),
            Self::Unique(existing) if existing == index => *self,
            _ => Self::Conflicting,
        };
    }
}

impl ReservedOutpoints {
    pub fn reserve(&self, outpoint: TransactionOutpoint) {
        self.inner.write().entry(outpoint).or_default();
    }

    fn reserve_successor(&self, previous: TransactionOutpoint, next: TransactionOutpoint) {
        let mut state = self.inner.write();
        let prior = state.get_index_of(&previous);
        state.entry(next).or_default();
        let Some(prior) = prior else { return };
        if previous != next {
            let current = state.get_index_of(&next).unwrap();
            state[prior].next.record(current);
            state[current].previous.record(prior);
        }
    }

    fn successor_probes(&self, limit: usize) -> Vec<TransactionOutpoint> {
        let state = self.inner.read();
        let mut probes = Vec::new();
        for (index, (point, links)) in state.iter().enumerate() {
            let FeeLink::Unique(previous) = links.previous else { continue };
            if links.next == FeeLink::Unknown && state[previous].next == FeeLink::Unique(index) {
                // Never let hash iteration or truncation choose whose locks to hide.
                if probes.len() == limit {
                    return Vec::new();
                }
                probes.push(*point);
            }
        }
        probes
    }

    fn project(&self, confirmed_successors: &[TransactionOutpoint]) -> Vec<TransactionOutpoint> {
        let state = self.inner.read();
        let mut consumed = HashSet::new();
        for successor in confirmed_successors {
            let Some(mut current) = state.get_index_of(successor) else { continue };
            // A new submission or replacement can arrive during the ledger read.
            if state[current].next != FeeLink::Unknown {
                continue;
            }
            while let FeeLink::Unique(previous) = state[current].previous {
                if state[previous].next != FeeLink::Unique(current) || !consumed.insert(previous) {
                    break;
                }
                current = previous;
            }
        }
        let mut out: Vec<_> = state.keys().enumerate().filter_map(|(i, p)| (!consumed.contains(&i)).then_some(*p)).collect();
        drop(state);
        out.sort_unstable_by_key(|outpoint| (outpoint.transaction_id, outpoint.index));
        out
    }

    pub fn all(&self) -> Vec<TransactionOutpoint> {
        self.project(&[])
    }
}

/// **Does a post-commit IBD failure mean this node can no longer vouch for what it is running?**
///
/// Split out as a pure rule so it can be stated and tested rather than inferred from a field, an
/// atomic and three branches (audit3 H2/H9). `seen` is how many consecutive post-commit failures
/// have been sidecar-only, counting this one.
fn post_commit_failure_should_quarantine(sidecar_shortfall: bool, seen: u32) -> bool {
    if !sidecar_shortfall {
        // The chain itself did not finish syncing. This is the case `quarantine` was written for.
        return true;
    }
    seen >= FlowContext::SIDECAR_SHORTFALL_TOLERANCE
}

/// **Bounded, because the input is an unauthenticated peer's** (audit3 H11). The conversion at
/// `TryFrom<protowire::VersionMessage>` already refuses anything wider than a fingerprint, so this
/// cap is the second of two — but it is the one that makes the function safe to call on ANY byte
/// string, which is what a log-formatting helper has to be. It used to be
/// `bytes.iter().map(|b| format!("{b:02x}")).collect()`: one heap allocation per input byte and two
/// output bytes per input byte, called on three peer-controlled fields inside
/// `initialize_connection` before the peer is registered in the hub or given a flow. With the
/// transport's 1 GB message ceiling that was ~10^9 allocations and a ~2 GiB String per connection,
/// for the cost of one upload.
fn describe_fingerprint(bytes: &[u8]) -> String {
    use std::fmt::Write;
    if bytes.is_empty() {
        return "absent (peer predates this field)".to_owned();
    }
    let shown = bytes.len().min(kaspa_p2p_lib::convert::messages::MAX_HANDSHAKE_FINGERPRINT_BYTES);
    let mut out = String::with_capacity(shown * 2 + 24);
    for b in &bytes[..shown] {
        let _ = write!(out, "{b:02x}");
    }
    if bytes.len() > shown {
        let _ = write!(out, "… ({} bytes, oversized)", bytes.len());
    }
    out
}

#[derive(Debug, Clone, Copy)]
struct IbdMetadata {
    /// The peer from which current IBD is syncing from
    peer: PeerKey,
    /// The DAA score of the relay block which triggered the current IBD
    daa_score: u64,
    /// The blue work the relay block which triggered the current IBD claimed. Recorded so that
    /// completion can say what was adopted, next to what was passed over.
    blue_work: BlueWorkType,
}

pub struct RequestScopeMetadata {
    pub timestamp: Instant,
    pub obtained: bool,
}

pub struct RequestScope<T: PartialEq + Eq + std::hash::Hash> {
    set: Arc<Mutex<HashMap<T, RequestScopeMetadata>>>,
    pub req: T,
}

impl<T: PartialEq + Eq + std::hash::Hash> RequestScope<T> {
    pub fn new(set: Arc<Mutex<HashMap<T, RequestScopeMetadata>>>, req: T) -> Self {
        Self { set, req }
    }

    /// Scope holders should use this function to report that the request has
    /// successfully been obtained from the peer and is now being processed
    pub fn report_obtained(&self) {
        if let Some(e) = self.set.lock().get_mut(&self.req) {
            e.obtained = true;
        }
    }
}

impl<T: PartialEq + Eq + std::hash::Hash> Drop for RequestScope<T> {
    fn drop(&mut self) {
        self.set.lock().remove(&self.req);
    }
}

impl Deref for FlowContext {
    type Target = FlowContextInner;

    fn deref(&self) -> &Self::Target {
        self.inner.as_ref()
    }
}

fn rpc_transaction_priority(transaction: &Transaction) -> Priority {
    if transaction.subnetwork_id == SUBNETWORK_ID_STAKE_ATTESTATION_SHARD { Priority::High } else { Priority::Low }
}

fn rpc_transaction_should_throttle_broadcast(priority: Priority) -> bool {
    matches!(priority, Priority::Low)
}

impl FlowContext {
    pub fn new(
        consensus_manager: Arc<ConsensusManager>,
        address_manager: Arc<Mutex<AddressManager>>,
        config: Arc<Config>,
        mining_manager: MiningManagerProxy,
        tick_service: Arc<TickService>,
        notification_root: Arc<ConsensusNotificationRoot>,
        hub: Hub,
        mining_rule_engine: Arc<MiningRuleEngine>,
    ) -> Self {
        // Set up the same optional, already adopted capability before the
        // first block notification. A miner may wake after a missed import.
        if let Some(profile) = config.params.isolated_gc2_profile() {
            mining_manager.observe_gc2_acceptance(profile);
        }
        mining_manager.observe_auth_queue(&config.params);
        let bps = config.bps() as usize;
        let orphan_resolution_range = BASELINE_ORPHAN_RESOLUTION_RANGE + (bps as f64).log2().ceil() as u32;

        // The maximum amount of orphans allowed in the orphans pool. This number is an approximation
        // of how many orphans there can possibly be on average bounded by an upper bound.
        let max_orphans = (2u64.pow(orphan_resolution_range) as usize * config.ghostdag_k_history().upper_bound() as usize)
            .min(MAX_ORPHANS_UPPER_BOUND);
        Self {
            inner: Arc::new(FlowContextInner {
                node_id: Uuid::new_v4().into(),
                consensus_manager,
                palw_gossip: crate::palw_gossip::PalwGossipCenter::default(),
                palw_prefix_history: crate::palw_prefix_history::PalwPrefixHistoryBrokerV1::default(),
                palw_round_relay: Default::default(),
                palw_exec_v2_relay: Default::default(),
                palw_heartbeat_relay: Default::default(),
                // RFC-0008 v2: past the EXEC payload fence an anchoring block waits for its lane heads; below it nothing is read.
                orphans_pool: AsyncRwLock::new(
                    OrphanBlocksPool::new(max_orphans).with_exec_v2(config.params.palw_exec_payload_v2_fence()),
                ),
                shared_block_requests: Arc::new(Mutex::new(HashMap::new())),
                transactions_spread: Arc::new(AsyncRwLock::new(TransactionsSpread::new(hub.clone()))),
                shared_transaction_requests: Arc::new(Mutex::new(HashMap::new())),
                evm_transactions_spread: EvmTransactionsSpread::new(),
                shared_evm_transaction_requests: Arc::new(Mutex::new(HashMap::new())),
                evm_relay_ticks: AtomicU64::new(0),
                evm_deposit_claims_spread: AsyncRwLock::new(EvmDepositClaimsSpread::new(hub.clone())),
                shared_evm_deposit_claim_requests: Arc::new(Mutex::new(HashMap::new())),
                is_ibd_running: Default::default(),
                ibd_metadata: Default::default(),
                ibd_lease: Default::default(),
                ibd_candidates: Default::default(),
                partition_participation: Default::default(),
                challenger_tx: broadcast::channel(CHALLENGER_NOMINATION_BACKLOG).0,
                preferred_ibd_candidate: Default::default(),
                handoff_tx: broadcast::channel(CHALLENGER_NOMINATION_BACKLOG).0,
                active_consensus_replaced: Default::default(),
                sidecar_shortfalls: Default::default(),
                palw_reserved_outpoints: Default::default(),
                palw_retention_dir: RwLock::new(None),
                palw_runtime: RwLock::new(PalwNodeRuntimeV1::default()),
                hub,
                address_manager,
                connection_manager: Default::default(),
                mining_manager,
                tick_service,
                notification_root,
                // The three-peer protected drill audits the first acceptance of a specific receipt.
                // A one-second summary can discard its hash when a heartbeat arrived in the same batch.
                block_event_logger: (!config.params.has_protected_lifecycle_drill_genesis_v1()).then(|| BlockEventLogger::new(bps)),
                bps,
                orphan_resolution_range,
                max_orphans,
                config,
                qf1_cold_material: Default::default(),
                boot_consensus_ids: OnceLock::new(),
                mining_rule_engine,
            }),
        }
    }

    pub fn block_invs_channel_size(&self) -> usize {
        self.bps * Router::incoming_flow_baseline_channel_size()
    }

    pub fn orphan_resolution_range(&self) -> u32 {
        self.orphan_resolution_range
    }

    pub fn max_orphans(&self) -> usize {
        self.max_orphans
    }

    pub fn start_async_services(&self) {
        if let Some(logger) = self.block_event_logger.as_ref() {
            logger.start();
        }
    }

    pub fn set_connection_manager(&self, connection_manager: Arc<ConnectionManager>) {
        self.connection_manager.write().replace(connection_manager);
    }

    pub fn drop_connection_manager(&self) {
        self.connection_manager.write().take();
    }

    pub fn connection_manager(&self) -> Option<Arc<ConnectionManager>> {
        self.connection_manager.read().clone()
    }

    pub fn consensus(&self) -> ConsensusInstance {
        self.consensus_manager.consensus()
    }

    fn boot_consensus_ids(&self) -> &BootConsensusIdsV1 {
        self.inner.boot_consensus_ids.get_or_init(|| BootConsensusIdsV1 {
            params: self.config.params.consensus_params_id(),
            identity: self.config.params.consensus_identity_id(),
            schedule: self.config.params.consensus_schedule_id(),
        })
    }

    pub(crate) fn boot_consensus_params_id(&self) -> Hash256 {
        self.boot_consensus_ids().params
    }

    pub(crate) fn isolated_gc2_profile(&self) -> Option<kaspa_consensus_core::palw_gc2::profile::Gc2Profile> {
        self.config.params.isolated_gc2_profile()
    }
    pub(crate) fn isolated_gc2_profile_id(&self) -> Vec<u8> {
        self.config.params.isolated_gc2_profile().map_or_else(Vec::new, |profile| profile.id().as_bytes().to_vec())
    }

    pub fn palw_gossip(&self) -> &crate::palw_gossip::PalwGossipCenter {
        &self.palw_gossip
    }

    pub fn palw_prefix_history(&self) -> &crate::palw_prefix_history::PalwPrefixHistoryBrokerV1 {
        &self.palw_prefix_history
    }

    /// ADR-0125 §7.3: the round lane's relay memory and its equivocation evidence.
    pub fn palw_round_relay(&self) -> &crate::palw_round_relay::PalwRoundRelayV1 {
        &self.palw_round_relay
    }

    /// RFC-0008 v2 §10.3: the EXEC v2 lane's relay memory.
    pub fn palw_exec_v2_relay(&self) -> &crate::palw_exec_v2_relay::PalwExecV2RelayV1 {
        &self.palw_exec_v2_relay
    }

    /// **ADR-0125 §7.3: may this validated block be announced onward?** Every block but a round
    /// block may; a round block may when it is the first this node has seen for its permit. A
    /// second, different signed block for the permit is kept, not announced, and queued as
    /// evidence. Where the lane is not configured the question does not arise.
    pub async fn palw_round_relay_admits(&self, consensus: &ConsensusProxy, block: &Block) -> bool {
        use crate::palw_round_relay::PalwRoundRelayVerdictV1 as V;
        let Some(lane) = self.config.params.palw_execution_lane_fence() else {
            return true;
        };
        if block.header.pow_algo_id != kaspa_consensus_core::pow_layer0::POW_ALGO_ID_PALW_ROUND_V1 {
            return true;
        }
        // PXE2 uses its own signed anchor below, not a PXR1 selected parent.
        if !block.header.palw_commitment.starts_with(&kaspa_consensus_core::palw_execution_lane_v1::PALW_EXEC_CARRIAGE_MAGIC_V1) {
            return true;
        }
        let hash = block.hash();
        let Ok(ghostdag) = consensus.async_get_ghostdag_data(hash).await else {
            debug!("[palw-round-relay] {hash}: missing selected parent, keeping without announcement");
            return false;
        };
        let anchor = consensus.async_get_header(ghostdag.selected_parent).await.ok();
        let Some(span) = crate::palw_round_relay::anchor_span(&lane, ghostdag.selected_parent, anchor.as_deref()) else {
            debug!("[palw-round-relay] {hash}: parent unavailable, keeping without announcement");
            return false;
        };
        match self.palw_round_relay.observe(hash, &block.header, span) {
            V::NotRound | V::First => true,
            V::Repeat => false,
            V::Equivocation => {
                warn!(
                    "[palw-round-relay] round block {hash} is a second signed block for a permit already seen — kept, not relayed, filed as evidence"
                );
                false
            }
        }
    }

    /// Ancestors validated on retry and released orphans share the same
    /// EXEC relay memory as a direct arrival. No orphan lock is held here.
    pub(crate) async fn broadcast_unblocked_blocks(
        &self,
        consensus: &ConsensusProxy,
        blocks: Vec<&Block>,
        exclude: Option<PeerKey>,
    ) {
        let inventory = crate::palw_round_relay::unblocked_inventory(blocks, self.config.params.palw_exec_payload_v2_fence(), |block| {
            self.palw_lane_relay_admits(consensus, block)
        })
        .await;
        let msgs = inventory
            .into_iter()
            .map(|hash| make_message!(Payload::InvRelayBlock, InvRelayBlockMessage { hash: Some(hash.into()) }))
            .collect();
        self.hub.broadcast_many(msgs, exclude).await;
    }

    /// **May this validated block be announced onward?** One door for both relay call sites:
    /// ADR-0125 §7.3's round-lane rule and the heartbeat audit's H2 slot rule.
    pub async fn palw_lane_relay_admits(&self, consensus: &ConsensusProxy, block: &Block) -> bool {
        self.palw_round_relay_admits(consensus, block).await
            && self.palw_exec_v2_relay_admits(consensus, block).await
            && self.palw_heartbeat_relay_admits(consensus, block).await
    }

    /// **RFC-0008 v2 amendment 1, §10.3: may a validated `PXE2` lane block be announced onward?** Every block but a lane block past
    /// `palw_exec_payload_v2` may; an `EXEC_TX` block when it is the first for its `(span, round, permit index)`; an `EXEC_SLICE` block
    /// when the sink state says its root, executor, index and verification claim stand and its executor has announced fewer than its
    /// quota of slice blocks in the span (`crate::palw_exec_v2_relay`). Node-local backpressure: validity never reads it, and the block
    /// is stored either way. Where the payload is not armed — every shipped preset — the question does not arise.
    pub async fn palw_exec_v2_relay_admits(&self, consensus: &ConsensusProxy, block: &Block) -> bool {
        use crate::palw_exec_v2_relay::PalwExecV2RelayVerdictV1 as V;
        use kaspa_consensus_core::palw_exec_v2::{PalwExecSubtypeV2, PalwExecV2Envelope};
        let Some(fence) = self.config.params.palw_exec_payload_v2_fence() else {
            return true;
        };
        if block.header.pow_algo_id != kaspa_consensus_core::pow_layer0::POW_ALGO_ID_PALW_ROUND_V1
            || !fence.is_active(block.header.daa_score)
        {
            return true;
        }
        let Some(lane) = self.config.params.palw_execution_lane_fence() else {
            return true;
        };
        // Header-validated, so it decodes; a block that does not is no v2 carrier and the policy has no opinion of it.
        let Ok(envelope) = PalwExecV2Envelope::decode(&block.header.palw_commitment) else {
            return true;
        };
        let anchor = consensus.async_get_header(envelope.anchor).await.ok();
        let Some(span) = crate::palw_round_relay::anchor_span(&lane, envelope.anchor, anchor.as_deref()) else {
            debug!("[palw-exec-v2-relay] {}: signed anchor unavailable, keeping without announcement", block.hash());
            return false;
        };
        let verdict = match (envelope.subtype, &envelope.tx_permit, &envelope.work_slice) {
            (PalwExecSubtypeV2::Tx, Some(permit), None) => {
                self.palw_exec_v2_relay.observe_permit(block.hash(), span, permit.round, permit.permit_index)
            }
            (PalwExecSubtypeV2::Slice, None, Some(slice)) => {
                if !consensus.async_palw_exec_v2_slice_relayable_v1(slice.clone()).await {
                    debug!(
                        "[palw-exec-v2-relay] slice block {} is not relayable against the sink state — kept, not relayed",
                        block.hash()
                    );
                    return false;
                }
                self.palw_exec_v2_relay.take_slice_quota(envelope.executor_bond, span)
            }
            _ => return true,
        };
        match verdict {
            V::Relay => true,
            V::PermitRepeat => {
                debug!("[palw-exec-v2-relay] {} is a second block for an announced permit — kept, not relayed", block.hash());
                false
            }
            V::OverQuota => {
                debug!("[palw-exec-v2-relay] {}: its executor's slice quota for the span is spent — kept, not relayed", block.hash());
                false
            }
        }
    }

    /// Whether the heartbeat lane's relay rules (H2) govern a block at `daa_score`: where the clock
    /// cursor does. Below it the lane keeps ADR-0066's selected-parent slot rule, which bounds a
    /// chain of beats by itself, and a `(score, parent score)` key names no slot.
    pub fn palw_heartbeat_relay_governs(&self, daa_score: u64) -> bool {
        self.config.params.palw_clock_cursor.is_some_and(|fence| fence.is_active(daa_score))
    }

    /// **H2 (the 2026-09-24 heartbeat audit): announce the first heartbeat per slot and no other.**
    /// Every block but a heartbeat may be announced; a heartbeat may when it is the first this node
    /// has validated for its `(DAA score, selected parent's DAA score)`. A second one is kept — it
    /// is valid and can still be merged, and a descendant that needs it fetches it as an orphan
    /// root — but it is not announced, so a slot's surplus beats stop at the first hop instead of
    /// costing every peer a download and a validation. See [`crate::palw_heartbeat_relay`].
    pub async fn palw_heartbeat_relay_admits(&self, consensus: &ConsensusProxy, block: &Block) -> bool {
        use crate::palw_heartbeat_relay::PalwHeartbeatRelayVerdictV1 as V;
        if block.header.pow_algo_id != kaspa_consensus_core::pow_layer0::POW_ALGO_ID_HEARTBEAT_V1
            || !self.palw_heartbeat_relay_governs(block.header.daa_score)
        {
            return true;
        }
        let hash = block.hash();
        // A read failure is a node-local fact: announce, as before, rather than silence a beat.
        let Ok(ghostdag) = consensus.async_get_ghostdag_data(hash).await else {
            return true;
        };
        let Ok(parent) = consensus.async_get_header(ghostdag.selected_parent).await else {
            return true;
        };
        match self.palw_heartbeat_relay.observe(hash, &block.header, parent.daa_score) {
            V::NotHeartbeat | V::First => true,
            // H-1: a second beat for the slot is still announced when it carries a pending carrier.
            // The first beat may carry nothing, and a beat kept at the first hop keeps its carriers
            // out of every other node's DAG until some descendant pulls it in as an orphan root.
            V::Repeat => {
                let exempt = self.palw_heartbeat_h1_exempt(block, true).await;
                debug!(
                    "[palw-heartbeat-relay] heartbeat {hash} is not the first for its slot (DAA {} over {}) — {}",
                    block.header.daa_score,
                    parent.daa_score,
                    if exempt { "announced: it carries a pending lifecycle carrier (ADR-0152 H-1)" } else { "kept, not announced" }
                );
                exempt
            }
        }
    }

    /// **ADR-0152 v3.1 H-1's relay half (P2-9): is this heartbeat spared H2's two rules?**
    ///
    /// H2 bounds what one peer can make this node download (the allowance) and what a slot's
    /// surplus beats cost the network (one announcement per slot). H-1 says neither may drop a
    /// heartbeat for carrying a conviction, DA or reporter object. The decision is
    /// [`crate::palw_heartbeat_relay::palw_heartbeat_h1_exemption_v1`] (gate, the beat's own proof
    /// of work, at most eight payloads decoded, ONE mempool query, the claim ledger — see
    /// `palw_heartbeat_relay`'s module doc); this runs it off the async threads, in one
    /// `spawn_blocking`, since it takes the mempool lock and hashes a header.
    ///
    /// `claim` spends the beat's open carriers on it: a VALIDATED beat only — the one the allowance
    /// spared (`HandleRelayInvsFlow`, right after its `block_task`) and a `Repeat` at its
    /// announcement ([`Self::palw_heartbeat_relay_admits`]); the allowance gate itself, which runs
    /// before validation, only asks. All three run before the block's `on_new_block` takes its
    /// transactions out of the mempool. Only where R-core+ is in force; elsewhere nothing is
    /// spared, as before, and no thread is spawned.
    pub async fn palw_heartbeat_h1_exempt(&self, block: &Block, claim: bool) -> bool {
        if block.header.pow_algo_id != kaspa_consensus_core::pow_layer0::POW_ALGO_ID_HEARTBEAT_V1
            || !self.config.params.palw_rcore_plus_active_at(block.header.daa_score)
        {
            return false;
        }
        let (ctx, block) = (self.clone(), block.clone());
        tokio::task::spawn_blocking(move || {
            let mempool = ctx.mining_manager().clone();
            crate::palw_heartbeat_relay::palw_heartbeat_h1_exemption_v1(
                &ctx.config.params,
                &block,
                &ctx.palw_heartbeat_relay,
                crate::palw_heartbeat_relay::palw_heartbeat_pow_passes_v1,
                |candidates| mempool.has_pooled_transactions_blocking(candidates),
                claim,
            )
        })
        .await
        // A panicked worker is a node-local fault: spare nothing, as H2 would.
        .unwrap_or(false)
    }

    /// Whether this network runs the PALW ConsensusV2 ruleset — the gate on every PALW gossip
    /// message, in and out. On any other network the band does not exist on the wire.
    pub fn palw_v2_active(&self) -> bool {
        matches!(self.config.params.palw_consensus_mode, kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(_))
    }

    /// Broadcast a claim's execution material to every peer, marking it seen so the echo is not a
    /// second inbox event. The producer calls this after publishing (and periodically while its
    /// claim is unresolved); the bytes prove themselves against the claim's committed roots.
    pub async fn broadcast_palw_material(&self, claim: kaspa_hashes::Hash64, bytes: Vec<u8>) {
        if !self.palw_v2_active() {
            return;
        }
        // **Nothing over the cap leaves this node** (ADR-0084 Decision 3). The receiver refuses
        // a material over `PALW_MATERIAL_MAX_BYTES` — but only after it has arrived, and on
        // testnet-11 5f a 748 MB announcement to five peers did not arrive inside the 120 s flow
        // window: the ping and relay flows timed out, the routers were torn down, and the block
        // queued behind it was lost (card §6l). The announcement is a courtesy since protocol 104
        // (a seat that needs the bytes asks for them); the pull, answered with the claim's answer
        // envelope when the capture does not fit, is the obligation. So the refusal is here, before
        // the broadcast, and named once per attempt.
        if bytes.len() > crate::palw_gossip::PALW_MATERIAL_MAX_BYTES {
            warn!(
                "PALW material for claim {claim} is {} bytes, over the {} byte transport cap — not announced (seats pull the \
                 claim's answer envelope instead; ADR-0084)",
                bytes.len(),
                crate::palw_gossip::PALW_MATERIAL_MAX_BYTES
            );
            return;
        }
        // **A private material is never announced** (ADR-0077 Decision 16; private-prompts
        // design, 2026-09-05). Under `PanelDa` the prompt rides only the authenticated pull, to
        // the bonds `PalwChainStateV2::claim_readers_v2` names; a broadcast would hand it to every
        // peer. Retained and served, not gossiped — and said so once per claim, at the one place
        // both the producer and the panel announce from.
        if crate::palw_gossip::material_is_private(&bytes) {
            info!("PALW material for claim {claim} is a PanelDa (mode-2) material — retained for its readers, not announced");
            return;
        }
        self.palw_gossip.mark_own_material(claim, &bytes);
        let msg = kaspa_p2p_lib::make_message!(
            kaspa_p2p_lib::pb::kaspad_message::Payload::PalwTraceMaterialBroadcast,
            kaspa_p2p_lib::pb::PalwTraceMaterialBroadcastMessage { claim_id: Some(claim.into()), material: bytes }
        );
        self.hub().broadcast(msg, None).await;
    }

    /// **Ask the network for a claim's material** — the pull half of the transport.
    ///
    /// Sent when a panel seat holds a duty and no material: the producer may be gone, but any
    /// peer that heard the broadcast once (or produced it) re-serves it — to EVERYBODY, on the
    /// push message, so one answered request refills the whole neighbourhood. Version-filtered:
    /// a pre-pull peer has no route for this type and an unroutable payload disconnects it.
    pub async fn request_palw_material(&self, claim: kaspa_hashes::Hash64) {
        if !self.palw_v2_active() {
            return;
        }
        let msg = kaspa_p2p_lib::make_message!(
            kaspa_p2p_lib::pb::kaspad_message::Payload::PalwMaterialRequest,
            // Unsigned: this is the pre-SA-2 shape, kept so a node whose panel has not registered
            // an authorizer can still ask. `request_palw_material_signed` is the form SA-2
            // prefers and the one the seat uses.
            kaspa_p2p_lib::pb::PalwMaterialRequestMessage {
                claim_id: Some(claim.into()),
                requester_pubkey: Vec::new(),
                signature: Vec::new(),
                requested_daa: 0,
            }
        );
        self.hub().broadcast_to_peers_with_min_version(msg, PROTOCOL_VERSION_PALW_PULL).await;
    }

    /// Broadcast one signed seat receipt (borsh(`PalwSeatReceiptV2`)) to every peer.
    pub async fn broadcast_palw_seat_receipt(&self, bytes: Vec<u8>) {
        if !self.palw_v2_active() {
            return;
        }
        self.palw_gossip.mark_own_receipt(&bytes);
        self.palw_gossip.drill_loop_back_receipt(&bytes);
        let msg = kaspa_p2p_lib::make_message!(
            kaspa_p2p_lib::pb::kaspad_message::Payload::PalwSeatReceiptBroadcast,
            kaspa_p2p_lib::pb::PalwSeatReceiptBroadcastMessage { receipt: bytes }
        );
        self.hub().broadcast(msg, None).await;
    }

    pub fn hub(&self) -> &Hub {
        &self.hub
    }

    pub fn mining_manager(&self) -> &MiningManagerProxy {
        &self.mining_manager
    }

    pub fn try_set_ibd_running(&self, peer: PeerKey, relay_daa_score: u64, relay_blue_work: BlueWorkType) -> Option<IbdRunningGuard> {
        // A reservation closes the latch to everyone but the reserved chain's sources. This is what
        // makes a switch a handoff rather than a fresh race: without it, abandoning an IBD would
        // simply re-run the arrival-order lottery, and the branch just rejected could win it.
        if let Some(preferred) = self.preferred_ibd_candidate.read().as_ref()
            && !preferred.preferred_sources.contains(&peer)
        {
            return None;
        }
        if self.is_ibd_running.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
            self.ibd_metadata.write().replace(IbdMetadata { peer, daa_score: relay_daa_score, blue_work: relay_blue_work });
            // Deliberately NOT cleared. A validated pruning proof costs the prover minutes and this
            // node a large transfer, and the reason an IBD is starting may well be that the last one
            // was abandoned for a candidate verified during it. Throwing that away would mean
            // re-fetching the same proofs and, worse, forgetting which chain won — the registry
            // expires by TTL instead.
            self.active_consensus_replaced.store(false, Ordering::SeqCst);
            // Stop participating NOW. `staging.commit()` happens partway through an IBD, so waiting
            // for the IBD to report success leaves a window in which this node is already running
            // the new chain and still mining and attesting on it.
            // The lease is what lets a late-finishing attempt be told from the current one.
            *self.ibd_lease.write() = Some(self.chain_participation().enter_ibd());
            Some(IbdRunningGuard { indicator: self.is_ibd_running.clone() })
        } else {
            None
        }
    }

    /// What the currently running IBD's syncer claimed, for comparison against passed-over offers.
    pub fn ibd_relay_blue_work(&self) -> Option<BlueWorkType> {
        self.ibd_metadata.read().map(|md| md.blue_work)
    }

    /// Note that `peer` offered something while an IBD held the latch, so it can be asked what
    /// chain it is on. Records only that the peer is worth asking — an inv hash is not a chain.
    pub fn observe_ibd_candidate_peer(&self, peer: PeerKey) {
        self.ibd_candidates.write().observe_peer(peer, Instant::now());
    }

    /// Whether `peer` may be asked for a candidate summary now, claiming the rate-limit budget.
    pub fn claim_ibd_summary_request(&self, peer: PeerKey) -> bool {
        self.ibd_candidates.write().claim_summary_request(peer, Instant::now())
    }

    /// A summary arrived from `peer`; leave it alone for a while.
    pub fn note_ibd_summary_success(&self, peer: PeerKey) {
        self.ibd_candidates.write().note_summary_success(peer, Instant::now());
    }

    /// Asking `peer` failed; retry soon, backing off.
    pub fn note_ibd_summary_failure(&self, peer: PeerKey) {
        self.ibd_candidates.write().note_summary_failure(peer, Instant::now());
    }

    /// Record what a peer says it is on. Merges into an existing candidate when the chain matches,
    /// so peers on the same branch become sources of one candidate rather than rivals.
    pub fn observe_ibd_candidate_summary(&self, peer: PeerKey, header: &Header, pruning_point: BlockHash) -> CandidateId {
        self.ibd_candidates.write().observe_summary(peer, header, pruning_point, Instant::now())
    }

    pub fn set_ibd_candidate_validation(&self, id: CandidateId, validation: CandidateValidation) {
        self.ibd_candidates.write().set_validation(id, validation);
    }

    /// A proof fetch failed in transport (not judged). Charges the candidate's retry budget so a
    /// flapping source cannot pin it at `proof_attempts == 0` and block the commit forever. See
    /// [`IbdCandidateRegistry::note_proof_transport_failure`].
    pub fn note_ibd_candidate_transport_failure(&self, id: CandidateId) {
        self.ibd_candidates.write().note_proof_transport_failure(&id);
    }

    /// Ask whoever can to verify the strongest chain nobody has checked yet.
    ///
    /// A no-op when there is nothing worth checking. Verified candidates are never re-nominated,
    /// and a candidate already being verified is not nominated again, so this is safe to call on
    /// every summary that arrives.
    /// Write off verification attempts that have held the single slot too long.
    ///
    /// Called from the relay flow's idle poll rather than only at the commit barrier. The barrier
    /// runs during an IBD; after one finishes there may be no further IBD at all, so a request whose
    /// flow died would hold the nomination slot for as long as the lease and nothing would ever
    /// clear it. That is not hypothetical — it is what a failing recovery round looked like.
    pub fn expire_stale_verifications(&self) -> Vec<CandidateId> {
        self.ibd_candidates.write().expire_proof_requests(Instant::now(), CHALLENGER_VERIFICATION_LEASE)
    }

    pub fn nominate_challenger(&self) {
        let nominee = {
            let registry = self.ibd_candidates.read();
            registry.strongest_unverified().and_then(|c| match c.validation {
                CandidateValidation::SummaryReceived { claimed_blue_work } => Some((c.id, claimed_blue_work)),
                _ => None,
            })
        };
        match nominee {
            Some((id, claimed_blue_work)) => {
                self.ibd_candidates
                    .write()
                    .set_validation(id, CandidateValidation::ProofRequested { since: Instant::now(), claimed_blue_work });
                record_stage(RecoveryStage::CandidateNominated, None, Some(id), None, self.chain_participation().state().as_str(), "");
                // Failure means no IBD flow is listening, which simply means nobody can serve it.
                let _ = self.challenger_tx.send(id);
            }
            None => record_stage(
                RecoveryStage::Observation,
                None,
                None,
                None,
                self.chain_participation().state().as_str(),
                "nothing to nominate: no SummaryReceived candidate, or a verification is already in flight",
            ),
        }
    }

    pub fn subscribe_challenger_nominations(&self) -> broadcast::Receiver<CandidateId> {
        self.challenger_tx.subscribe()
    }

    pub fn subscribe_ibd_handoffs(&self) -> broadcast::Receiver<CandidateId> {
        self.handoff_tx.subscribe()
    }

    /// Reserve the next IBD for a chain this node verified, and wake whoever can serve it.
    ///
    /// Called when the commit barrier abandons a sync for a better candidate. Until the reservation
    /// is consumed or cleared, `try_set_ibd_running` refuses every peer that does not offer this
    /// chain — otherwise the latch would go to whichever peer relayed next, which may be the branch
    /// just rejected. The switch would then be decided by arrival order, which is the thing the
    /// switch exists to stop.
    pub fn reserve_preferred_ibd_candidate(&self, candidate_id: CandidateId, verified_blue_work: BlueWorkType) -> bool {
        let (header, preferred_sources) = {
            let registry = self.ibd_candidates.read();
            match registry.get(&candidate_id) {
                Some(c) => (c.header.clone(), c.sources.clone()),
                None => {
                    record_stage(
                        RecoveryStage::Rejected,
                        None,
                        Some(candidate_id),
                        None,
                        self.chain_participation().state().as_str(),
                        "cannot reserve: candidate is no longer in the registry",
                    );
                    return false;
                }
            }
        };
        if preferred_sources.is_empty() {
            record_stage(
                RecoveryStage::Rejected,
                None,
                Some(candidate_id),
                None,
                self.chain_participation().state().as_str(),
                "cannot reserve: no connected peer still offers this chain",
            );
            return false;
        }
        let switch_generation = self.ibd_candidates.read().switches();
        let now = Instant::now();
        self.preferred_ibd_candidate.write().replace(PreferredIbdCandidate {
            candidate_id,
            preferred_sources,
            header,
            verified_blue_work,
            switch_generation,
            reserved_at: now,
            unclaimed_since: now,
        });
        record_stage(
            RecoveryStage::PreferredCandidateReserved,
            None,
            Some(candidate_id),
            None,
            self.chain_participation().state().as_str(),
            format!(
                "verified_blue_work={verified_blue_work} sources={} generation={switch_generation}",
                self.ibd_candidates.read().sources_of(&candidate_id).len()
            ),
        );
        // Failure means no IBD flow is listening; the reservation still stands and will be honoured
        // when one of the sources next relays.
        let _ = self.handoff_tx.send(candidate_id);
        true
    }

    pub fn preferred_ibd_candidate(&self) -> Option<PreferredIbdCandidate> {
        self.preferred_ibd_candidate.read().clone()
    }

    /// Release the reservation. Called once the reserved chain has had its turn at the latch,
    /// whether it succeeded or failed — a reservation that outlived its attempt would lock the node
    /// out of syncing from anyone.
    pub fn clear_preferred_ibd_candidate(&self) {
        self.preferred_ibd_candidate.write().take();
    }

    /// Note that the reserved chain has just taken the latch, restarting its unclaimed clock.
    ///
    /// A reservation survives a failed attempt on purpose, so the no-progress clock has to measure
    /// time spent waiting rather than time spent trying. The absolute lifetime is untouched — that
    /// one is what stops an endlessly-retrying reservation from waiting forever in instalments.
    pub fn note_preferred_candidate_claimed(&self) {
        if let Some(preferred) = self.preferred_ibd_candidate.write().as_mut() {
            preferred.unclaimed_since = Instant::now();
        }
    }

    /// Release a reservation that has stopped making progress, so the node can sync from anyone.
    ///
    /// Call only when no IBD is running: a sync in flight is progress, and cutting a reservation out
    /// from under its own attempt would re-open the race this node already decided.
    ///
    /// Releasing a reservation does NOT resume participation. It re-opens the latch, nothing else —
    /// the gate stays shut until a chain is actually committed.
    pub fn expire_stale_preferred_candidate(&self) -> bool {
        let Some((candidate_id, reason)) = ({
            let guard = self.preferred_ibd_candidate.read();
            guard.as_ref().and_then(|p| p.expiry_reason(Instant::now()).map(|r| (p.candidate_id, r)))
        }) else {
            return false;
        };
        self.preferred_ibd_candidate.write().take();
        warn!("releasing the IBD reservation for {}: {}", candidate_id.virtual_selected_parent, reason);
        record_stage(RecoveryStage::Rejected, None, Some(candidate_id), None, self.chain_participation().state().as_str(), reason);
        true
    }

    /// The candidate registry, for the commit barrier and for reporting.
    pub fn ibd_candidates(&self) -> &Arc<RwLock<IbdCandidateRegistry>> {
        &self.ibd_candidates
    }

    /// Forget a disconnected peer as a source. Candidates it shared with other peers survive: a
    /// dropped connection is a source failover, not a reason to reconsider which chain to follow.
    pub fn forget_ibd_candidate_peer(&self, peer: &PeerKey) {
        self.ibd_candidates.write().forget_peer(peer);
        self.partition_participation.lock().watch.forget_peer(peer);
        self.refresh_partition_participation();
    }

    /// **LIVE-R1: start or resume an operator-requested resync's confirmation hold.** An initial
    /// resync moves the old data directory aside; a pending report restores the hold after a restart
    /// without moving the partial database. Participation stays held until long-lived outbound peers
    /// confirm the chain (`PartitionWatch::resync_verdict`); then `reporter` is called once. A new
    /// resync is never initiated by network input.
    pub fn begin_verified_resync(&self, reporter: ResyncReporter) {
        self.partition_participation.lock().begin(reporter, self.chain_participation());
        warn!(
            "VERIFIED RESYNC: peer confirmation pending for this data directory; this node will not mine, attest or report synced until \
             at least {} long-lived outbound peers confirm the chain it synced.",
            crate::flowcontext::partition_watch::RESYNC_MIN_CONFIRMING_PEERS
        );
    }

    /// Whether a verified resync is still waiting for its confirmation.
    pub fn verified_resync_pending(&self) -> bool {
        self.partition_participation.lock().pending().is_some()
    }

    /// **LIVE-R1 N2: the partition watchdog, asked after every relayed block is processed.** Records
    /// whether `block` (relayed by `peer`) extends this node's chain, then holds or releases chain
    /// participation on the verdict — see `flowcontext::partition_watch` for the threat model. Holding
    /// changes participation only (no mining, no attesting, unsynced), never the sink.
    ///
    /// Asked too for every announcement of a block this node already has (C4 F-C4R4-09: credit is not a race). A block is "ours" on
    /// this node's selected chain (either side of the sink) and "other" only when it extends the refused branch's chain; a sibling
    /// the chain merges notes nobody.
    pub async fn observe_relay_for_partition(&self, session: &ConsensusSessionOwned, peer: PeerKey, block: BlockHash) {
        use crate::flowcontext::{
            partition_refresh::{PartitionObservation, snapshot_matches},
            partition_watch::BlockPlace,
        };
        // Capture native ownership before any async reads. A begin/rearm during those reads
        // invalidates this completion, including a formerly ordinary (None) completion.
        let expected = self.partition_participation.lock().pending();
        let sink = session.async_get_sink().await;
        let refusal = session.palw_partition_refusal_v1();
        let (Ok(down), Ok(up)) =
            (session.async_is_chain_ancestor_of(sink, block).await, session.async_is_chain_ancestor_of(block, sink).await)
        else {
            return;
        };
        let extends_refused = match refusal {
            Some(r) => session.async_is_chain_ancestor_of(r.refused, block).await.unwrap_or(false),
            None => false,
        };
        let report = if expected.is_some() {
            // Bind the report DAA to that exact immutable sink, not to a later virtual snapshot.
            let Ok(header) = session.async_get_header(sink).await else { return };
            Some(ResyncReport {
                confirmed_unix_ms: unix_now(),
                sink,
                sink_daa: header.daa_score,
                confirming_outbound_peers: 0,
                eligible_outbound_peers: 0,
            })
        } else {
            None
        };
        let update = {
            let mut state = self.partition_participation.lock();
            let current = self.consensus().unguarded_session();
            let current_snapshot = snapshot_matches(session, &current, sink, refusal);
            // A pruning session does not pin manager adoption. Never confirm from an old active
            // instance or while its chain is still being adopted/reviewed by the existing gate.
            if !current_snapshot {
                return;
            }
            state.observe(
                PartitionObservation {
                    expected: &expected,
                    block,
                    peer,
                    place: BlockPlace { on_our_chain: down || up, extends_refused },
                    refusal,
                    peers: &self.partition_peer_views(),
                    now: Instant::now(),
                    report,
                },
                self.chain_participation(),
            )
        };
        self.log_partition_update(update);
    }

    fn partition_peer_views(&self) -> Vec<crate::flowcontext::partition_watch::PeerView> {
        use crate::flowcontext::partition_watch::PeerView;
        self.hub()
            .active_peers()
            .iter()
            .map(|p| PeerView { key: p.key(), outbound: p.is_outbound(), connected_for: Duration::from_millis(p.time_connected()) })
            .collect()
    }

    /// Ordinary observation expiry also runs when actors poll participation, even if every clock
    /// producer is held and no new block arrives. This never confirms a pending native resync.
    fn refresh_partition_participation(&self) {
        let update = {
            let state = self.partition_participation.lock();
            let current = self.consensus().unguarded_session();
            state.refresh(
                current.palw_partition_refusal_v1(),
                &self.partition_peer_views(),
                Instant::now(),
                self.chain_participation(),
            )
        };
        self.log_partition_update(update);
    }

    fn log_partition_update(&self, update: crate::flowcontext::partition_refresh::PartitionUpdate) {
        use crate::flowcontext::{partition_refresh::PartitionUpdate, partition_watch::PartitionVerdict};
        let PartitionUpdate::Ordinary { verdict, changed } = update else {
            if let PartitionUpdate::Confirmed { reporter, report } = update {
                info!(
                    "VERIFIED RESYNC confirmed: sink {} (DAA {}) is extended by {} of {} long-lived outbound \
                     peers and refuses nothing heavier. Participating again; the previous data directory is kept where the \
                     daemon moved it, for the operator to delete.",
                    report.sink, report.sink_daa, report.confirming_outbound_peers, report.eligible_outbound_peers
                );
                // The reporter may read FlowContext again; never call it under the state mutex.
                reporter(&report);
            }
            return;
        };
        match verdict {
            PartitionVerdict::Hold { refusal, on_other, on_ours, eligible } => {
                if changed {
                    kaspa_core::error!(
                        "PARTITION HOLD: this node keeps a branch its peers have left. Its sink {} (DAA {}) has refused the heavier, \
                         fully validated chain at {} (DAA {}, advanced {} ticks while refused, {} resolves) on the PALW deep-reorg \
                         rule, and {on_other} of its {eligible} long-lived outbound peers relay only that chain ({on_ours} relay this \
                         one). Not mining, not attesting, reporting unsynced — so this branch stops growing toward its finality depth \
                         and the split stays healable. Released by itself if the condition clears; otherwise resync from the \
                         network's chain (`kaspad --palw-verified-resync`, which keeps this data directory aside).",
                        refusal.sink,
                        refusal.own_daa,
                        refusal.refused,
                        refusal.refused_daa,
                        refusal.refused_span_daa(),
                        refusal.resolves
                    );
                }
            }
            PartitionVerdict::Clear(reason) => {
                if changed {
                    info!("Partition hold released ({reason:?}): this node participates again.");
                }
            }
        }
    }

    /// **C4 F-C4R4-09**: `peer` announced `block`, which this node already requested from another peer: it is noted with the block's
    /// deliverer once the block is processed.
    pub fn note_partition_announcement(&self, peer: PeerKey, block: BlockHash) {
        self.partition_participation.lock().watch.note_announced(block, peer);
    }

    pub fn is_ibd_running(&self) -> bool {
        self.is_ibd_running.load(Ordering::SeqCst)
    }

    /// If IBD is running, returns the IBD peer we are syncing from
    pub fn ibd_peer_key(&self) -> Option<PeerKey> {
        if self.is_ibd_running() { self.ibd_metadata.read().map(|md| md.peer) } else { None }
    }

    /// If IBD is running, returns the DAA score of the relay block which triggered it
    pub fn ibd_relay_daa_score(&self) -> Option<u64> {
        if self.is_ibd_running() { self.ibd_metadata.read().map(|md| md.daa_score) } else { None }
    }

    // PR-9.5e: generic over the hash width because
    // `shared_block_requests` holds `BlockHash` (now `Hash64`)
    // while `shared_transaction_requests` holds `TransactionId`
    // (also `Hash64`). Both implement `std::hash::Hash + Eq +
    // Copy`, so the same HashMap-entry logic works for both.
    fn try_adding_request_impl<H>(req: H, map: &Arc<Mutex<HashMap<H, RequestScopeMetadata>>>) -> Option<RequestScope<H>>
    where
        H: std::hash::Hash + Eq + Copy,
    {
        match map.lock().entry(req) {
            Entry::Occupied(mut e) => {
                if e.get().obtained {
                    None
                } else {
                    let now = Instant::now();
                    if now > e.get().timestamp + REQUEST_SCOPE_WAIT_TIME {
                        e.get_mut().timestamp = now;
                        Some(RequestScope::new(map.clone(), req))
                    } else {
                        None
                    }
                }
            }
            Entry::Vacant(e) => {
                e.insert(RequestScopeMetadata { timestamp: Instant::now(), obtained: false });
                Some(RequestScope::new(map.clone(), req))
            }
        }
    }

    pub fn try_adding_block_request(&self, req: BlockHash) -> Option<RequestScope<BlockHash>> {
        Self::try_adding_request_impl(req, &self.shared_block_requests)
    }

    pub fn try_adding_transaction_request(&self, req: TransactionId) -> Option<RequestScope<TransactionId>> {
        Self::try_adding_request_impl(req, &self.shared_transaction_requests)
    }

    /// §14.2: cross-peer dedup for pending-EVM-tx requests (same scope semantics
    /// as UTXO tx requests; `EvmH256` is `Hash + Eq + Copy` like the other keys).
    pub fn try_adding_evm_transaction_request(&self, req: EvmH256) -> Option<RequestScope<EvmH256>> {
        Self::try_adding_request_impl(req, &self.shared_evm_transaction_requests)
    }

    /// §14.2: cross-peer dedup for pending EVM deposit-claim requests. The claim's
    /// identity is its deposit-lock `TransactionOutpoint` (`Hash + Eq + Copy`).
    pub fn try_adding_evm_deposit_claim_request(&self, req: TransactionOutpoint) -> Option<RequestScope<TransactionOutpoint>> {
        Self::try_adding_request_impl(req, &self.shared_evm_deposit_claim_requests)
    }

    pub async fn add_orphan(&self, consensus: &ConsensusProxy, orphan_block: Block) -> Option<OrphanOutput> {
        self.orphans_pool.write().await.add_orphan(consensus, orphan_block).await
    }

    pub async fn is_known_orphan(&self, hash: BlockHash) -> bool {
        self.orphans_pool.read().await.is_known_orphan(hash)
    }

    pub async fn get_orphan_roots_if_known(&self, consensus: &ConsensusProxy, orphan: BlockHash) -> OrphanOutput {
        self.orphans_pool.read().await.get_orphan_roots_if_known(consensus, orphan).await
    }

    pub async fn unorphan_blocks(&self, consensus: &ConsensusProxy, root: BlockHash) -> Vec<(Block, BlockValidationFuture)> {
        let (blocks, block_tasks, virtual_state_tasks) = self.orphans_pool.write().await.unorphan_blocks(consensus, root).await;
        let mut unorphaned_blocks = Vec::with_capacity(blocks.len());
        let results = join_all(block_tasks).await;
        for ((block, result), virtual_state_task) in blocks.into_iter().zip(results).zip(virtual_state_tasks) {
            match result {
                Ok(_) => {
                    unorphaned_blocks.push((block, virtual_state_task));
                }
                Err(e) => warn!("Validation failed for orphan block {}: {}", block.hash(), e),
            }
        }

        // Log or send to event logger
        if !unorphaned_blocks.is_empty() {
            if let Some(logger) = self.block_event_logger.as_ref() {
                logger.log(BlockLogEvent::Unorphaned(unorphaned_blocks[0].0.hash(), unorphaned_blocks.len()));
            } else {
                match unorphaned_blocks.len() {
                    1 => info!("Unorphaned block {}", unorphaned_blocks[0].0.hash()),
                    n => info!("Unorphaned {} blocks: {}", n, unorphaned_blocks.iter().map(|b| b.0.hash()).reusable_format(", ")),
                }
            }
        }
        unorphaned_blocks
    }

    pub async fn revalidate_orphans(&self, consensus: &ConsensusProxy) -> (Vec<BlockHash>, Vec<BlockValidationFuture>) {
        self.orphans_pool.write().await.revalidate_orphans(consensus).await
    }

    /// Adds the rpc-submitted block to the DAG and propagates it to peers.
    pub async fn submit_rpc_block(&self, consensus: &ConsensusProxy, block: Block) -> Result<(), ProtocolError> {
        self.submit_rpc_block_if_current(consensus, block, |_| true).await.map(|_| ())
    }

    /// Locally generated blocks can lose their parent while re-deriving transaction
    /// IDs. A false result means we never enqueued validation or announced this block.
    /// This local policy does not restrict peer blocks or generic RPC submission.
    pub async fn submit_rpc_block_if_current(
        &self,
        consensus: &ConsensusProxy,
        block: Block,
        current: impl FnOnce(&Block) -> bool + Send,
    ) -> Result<bool, ProtocolError> {
        if block.transactions.is_empty() {
            return Err(RuleError::NoTransactions)?;
        }
        // Bridge audit BR-1: a submitted payload the header does not commit to is refused before
        // consensus, with the rule error consensus would report (consensus refuses it too, without
        // condemning the block id).
        if let Some(fault) = crate::evm_payload_delivery::evm_payload_delivery_fault(&block) {
            return Err(fault)?;
        }
        let hash = block.hash();
        // **This is where an in-process block enters consensus, so its cached tx ids are re-derived
        // here** (the 2026-09-26 testnet-12 split at DAA 198). Every PALW lane (producer, receipt
        // spend, heartbeat, round) submits the `Block` it built through this call, without the
        // byte round trip that recomputes ids on P2P and RPC input; consensus then keys the
        // block's outpoints and acceptance data by whatever `id()` the builder left cached. One
        // stale coinbase id put b6 alone on a different `utxo_commitment` for the chain block that
        // merged its block. The block hash does not change, so what is stored and relayed is the
        // block every peer receives — only with the ids every peer computes for it.
        let (block, stale_ids) = block.with_current_tx_ids().map_err(RuleError::LocalNativeCapacityUnavailable)?;
        if stale_ids > 0 {
            warn!(
                "Block {} was submitted with {} transaction id(s) that did not match their transactions' bytes (a builder edited a \
                 transaction after finalizing it); re-derived them before validation so this node stores the ids its peers compute",
                hash, stale_ids
            );
        }
        let heartbeat_trace = crate::heartbeat_trace::Trace::begin(consensus, &block);
        if !current(&block) {
            return Ok(false);
        }
        let BlockValidationFutures { block_task, virtual_state_task } = consensus.validate_and_insert_block(block.clone());
        if let Err(err) = block_task.await {
            warn!("Validation failed for block {}: {}", hash, err);
            return Err(err)?;
        }
        // Broadcast as soon as the block has been validated and inserted into the DAG — a round
        // block only if it is the first this node holds for its permit (ADR-0125 §7.3), a
        // heartbeat only if it is the first for its slot (H2).
        let broadcast = self.palw_lane_relay_admits(consensus, &block).await;
        if broadcast {
            self.hub.broadcast(make_message!(Payload::InvRelayBlock, InvRelayBlockMessage { hash: Some(hash.into()) }), None).await;
        }

        if let Some(trace) = heartbeat_trace {
            trace.finish("submit", broadcast, consensus);
        }
        self.on_new_block(consensus, Default::default(), block, virtual_state_task).await?;
        self.log_block_event(BlockLogEvent::Submit(hash));

        Ok(true)
    }

    pub fn log_block_event(&self, event: BlockLogEvent) {
        if let Some(logger) = self.block_event_logger.as_ref() {
            logger.log(event)
        } else {
            match event {
                BlockLogEvent::Relay(hash) => info!("Accepted block {} via relay", hash),
                BlockLogEvent::Submit(hash) => info!("Accepted block {} via submit block", hash),
                BlockLogEvent::Orphaned(orphan, roots_count) => {
                    info!("Received a block with {} missing ancestors, adding to orphan pool: {}", roots_count, orphan)
                }
                _ => {}
            }
        }
    }

    /// Updates the mempool after a new block arrival, relays newly unorphaned transactions
    /// and possibly rebroadcast manually added transactions when not in IBD.
    ///
    /// _GO-KASPAD: OnNewBlock + broadcastTransactionsAfterBlockAdded_
    pub async fn on_new_block(
        &self,
        consensus: &ConsensusProxy,
        ancestor_batch: BlockProcessingBatch,
        block: Block,
        virtual_state_task: BlockValidationFuture,
    ) -> Result<(), ProtocolError> {
        let hash = block.hash();
        let mut blocks = self.unorphan_blocks(consensus, hash).await;

        let unblocked = blocks.iter().map(|(block, _)| block).collect();
        self.broadcast_unblocked_blocks(consensus, unblocked, None).await;

        // Process blocks in topological order
        blocks.sort_by(|a, b| a.0.header.blue_work.partial_cmp(&b.0.header.blue_work).unwrap());
        // Use a ProcessQueue so we get rid of duplicates
        let mut transactions_to_broadcast = ProcessQueue::new();
        for (block, virtual_state_task) in ancestor_batch.zip().chain(once((block, virtual_state_task))).chain(blocks.into_iter()) {
            // Body acceptance does not promise that local native capacity can
            // finish virtual resolution. Keep the mempool intact on that
            // retryable local refusal; it is not peer or block invalidity.
            match virtual_state_task.await {
                Err(RuleError::ConsensusExiting) => {
                    debug!("block {} virtual work stopped locally; mempool post-processing deferred", block.hash());
                    return Err(RuleError::ConsensusExiting.into());
                }
                Err(RuleError::LocalNativeCapacityUnavailable(unavailable)) => {
                    warn!("block {} awaits local native capacity; mempool post-processing deferred: {unavailable}", block.hash());
                    continue;
                }
                Err(RuleError::LocalNativeStateContextUnavailable(unavailable)) => {
                    warn!("block {} awaits own native context; mempool post-processing deferred: {unavailable}", block.hash());
                    continue;
                }
                Ok(_) => crate::heartbeat_trace::virtual_complete(consensus, &block),
                _ => {}
            }
            // A GC2 EXEC arrival (local, relayed or unorphaned) is not
            // acceptance. Resolve the actual selected receipt even when
            // this notification is for a different branch or an attachment.
            let manager = self.mining_manager().clone();
            let update = if let Some(profile) = self.config.params.isolated_gc2_profile().filter(|profile| {
                profile.exec_annex_activation_daa().is_some()
            }) {
                manager.handle_gc2_block_transactions(consensus, profile, block.header.daa_score, block.transactions.clone()).await
            } else {
                manager.handle_new_block_transactions(consensus, block.header.daa_score, block.transactions.clone()).await
            };
            if let Ok(txs) = update {
                transactions_to_broadcast.enqueue_chunk(txs.into_iter().map(|x| x.id()));
            }
        }

        // The virtual has moved: a peer kept on a fork-id warning may now be past its fence.
        // Before the sync check below, because a node catching up is exactly the one that met its
        // peers at a low score.
        self.rejudge_fork_ids().await;

        // Transaction relay is disabled if the node is out of sync
        if !self.is_nearly_synced(consensus).await {
            return Ok(());
        }

        // TODO: Throttle these transactions as well if needed
        self.broadcast_transactions(transactions_to_broadcast, false).await;

        // EVM transaction inventory has its own service clock. Never wait
        // here for a second selected-ledger read or low-priority EVM gossip.
        // Deposit claims still flush on block arrival.
        self.evm_deposit_claims_spread.write().await.flush_due().await;

        if self.should_run_mempool_scanning_task().await {
            // Spawn a task executing the removal of expired low priority transactions and, if time has come too,
            // the revalidation of high priority transactions.
            //
            // The TransactionSpread member ensures at most one instance of this task is running at any
            // given time.
            let mining_manager = self.mining_manager().clone();
            let consensus_clone = consensus.clone();
            let context = self.clone();
            debug!("<> Starting mempool scanning task #{}...", self.mempool_scanning_job_count().await);
            tokio::spawn(async move {
                mining_manager.clone().expire_low_priority_transactions(&consensus_clone).await;
                if context.should_rebroadcast().await {
                    let (tx, mut rx) = unbounded_channel();
                    tokio::spawn(async move {
                        mining_manager.revalidate_high_priority_transactions(&consensus_clone, tx).await;
                    });
                    while let Some(transactions) = rx.recv().await {
                        let _ = context
                            .broadcast_transactions(
                                transactions,
                                true, // We throttle high priority even when the network is not flooded since they will be rebroadcast if not accepted within reasonable time.
                            )
                            .await;
                    }
                }
                context.mempool_scanning_is_done().await;
                debug!("<> Mempool scanning task is done");
            });
        }
        Ok(())
    }

    pub async fn is_nearly_synced(&self, session: &ConsensusSessionOwned) -> bool {
        // Network readiness is not a validity predicate. A recent sink
        // timestamp cannot renew a stale locally adopted GC2 checkpoint.
        let _ = self.is_consensus_participation_allowed();
        let sink_daa_score_and_timestamp = session.async_get_sink_daa_score_timestamp().await;
        self.mining_rule_engine.is_nearly_synced(sink_daa_score_and_timestamp)
            && self.checkpoint_allows_participation(session)
    }

    pub async fn should_mine(&self, session: &ConsensusSessionOwned) -> bool {
        if !self.is_consensus_participation_allowed() {
            return false;
        }
        let sink_daa_score_and_timestamp = session.async_get_sink_daa_score_timestamp().await;
        self.mining_rule_engine.should_mine(sink_daa_score_and_timestamp)
            && self.checkpoint_allows_participation(session)
    }

    fn checkpoint_allows_participation(&self, session: &ConsensusSessionOwned) -> bool {
        self.isolated_gc2_profile().is_none()
            || session.with_consensus_api_v1(|api| {
                self.consensus_manager.is_current_consensus_v1(api)
                    && api.gc2_publication_ready_v1().is_ok()
                    && self.consensus_manager.is_current_consensus_v1(api)
            })
    }

    /// The gate every participation path consults — mining, both validators, compute.
    pub fn chain_participation(&self) -> &Arc<ChainParticipationGate> {
        self.mining_rule_engine.chain_participation()
    }

    /// Whether this node may act on the chain it is holding: mine, attest, sign, call itself synced.
    ///
    /// Deliberately not `should_mine`, which folds in the sync-rate rule and peer connectivity —
    /// conditions about mining throughput, not about whether the chain under us has been settled.
    /// A validator that reused `should_mine` would inherit the sync-rate override, which can hold
    /// `true` on a chain nobody has compared.
    pub fn is_consensus_participation_allowed(&self) -> bool {
        if self.chain_participation().partition_hold() {
            self.refresh_partition_participation();
        }
        self.chain_participation().allows_participation()
            && (self.isolated_gc2_profile().is_none()
                || self.checkpoint_allows_participation(&self.consensus().unguarded_session()))
    }

    /// Whether this node's chain is settled — participation without the LIVE-R1 partition hold. The
    /// IBD and candidate-recovery paths ask this one: the hold stops mining and attesting, it is not a
    /// reason to re-open chain recovery (that answers a different question, by blue work and proofs).
    pub fn is_chain_settled(&self) -> bool {
        self.chain_participation().chain_settled()
    }

    /// Record that an IBD has replaced the active consensus (`staging.commit()` returned).
    ///
    /// From here on the node is running on the new chain whether or not the rest of the IBD
    /// succeeds, so a later failure cannot simply be reported and forgotten — see
    /// [`FlowContext::finish_ibd_after_failure`].
    pub fn mark_active_consensus_replaced(&self) {
        self.active_consensus_replaced.store(true, Ordering::SeqCst);
        // …and durably, because the in-memory flag dies with the process and a restart is exactly
        // when the question gets asked. Without it every interrupted IBD restored as quarantined,
        // including the common case where nothing had been adopted (ADR-0068 launch audit, F19).
        self.chain_participation().mark_chain_replaced();
    }

    /// Settle the gate after an IBD that failed.
    ///
    /// If the active consensus was already replaced, the node is now running a chain whose sync
    /// never finished: quarantine, because nothing here can tell whether that chain is usable and
    /// guessing means signing on it. If nothing was replaced, the failure changed nothing and the
    /// node goes back to whatever it was doing.
    pub fn finish_ibd_after_failure(&self) -> bool {
        self.finish_ibd_after_failure_kind(false)
    }

    /// How many consecutive post-commit IBDs may fail on a sidecar alone before the node gives up
    /// and fails closed. Above one, because a peer answering `found: false` is ordinary: it holds a
    /// single snapshot keyed to its own pruning point, so any peer whose pruning point advanced
    /// during a multi-minute header sync answers that to a perfectly honest request. Finite,
    /// because a node that cannot complete its sidecars from anybody really is running a chain it
    /// cannot vouch for (audit3 H2/H9).
    pub const SIDECAR_SHORTFALL_TOLERANCE: u32 = 3;

    /// Local capacity is not a verdict against the adopted chain. Keep its
    /// incomplete import durably closed to participation and allow a fresh IBD.
    /// Do not spend a peer-side sidecar-shortfall count on a local refusal.
    pub fn finish_ibd_after_local_resource_failure(&self) -> bool {
        let replaced = self.active_consensus_replaced.swap(false, Ordering::SeqCst);
        let gate = self.chain_participation();
        let recovering = gate.state() == kaspa_core::chain_participation::ChainParticipation::ImportRecovery;
        let lease = self.ibd_lease.write().take();
        if replaced || recovering {
            if lease.is_some_and(|lease| gate.hold_for_import_recovery(lease)) {
                return false;
            }
            // No current ownership token: do not guess that it is safe to
            // release a different attempt's hold.
            gate.quarantine();
            return true;
        }
        if let Some(lease) = lease {
            gate.release_after_noop_ibd(lease);
        }
        false
    }

    /// Settle the gate after an IBD that failed, saying whether the failure was ONLY a peer being
    /// unable to serve a pruning-point sidecar.
    ///
    /// **A sidecar shortfall is not "cannot fix by itself"** (audit3 H2/H9), which is the bar
    /// `quarantine`'s own doc sets. The chain is committed and correct; one auxiliary snapshot did
    /// not arrive from THIS peer, and the fix is to ask a different one — which the node never did,
    /// because the first refusal latched a state whose only exit is an operator restarting with
    /// `--clear-quarantine`. A node that hits it stops mining, stops attesting and reports
    /// `is_synced=false` across restarts, and enough of them at once stall DNS finality. So the
    /// shortfall is counted rather than latched, and only a node that cannot get its sidecars from
    /// anybody, repeatedly, is treated as unable to vouch for what it is running.
    pub fn finish_ibd_after_failure_kind(&self, sidecar_shortfall: bool) -> bool {
        let replaced = self.active_consensus_replaced.swap(false, Ordering::SeqCst);
        let recovering = self.chain_participation().state() == kaspa_core::chain_participation::ChainParticipation::ImportRecovery;
        if replaced || recovering {
            let seen = if sidecar_shortfall { self.sidecar_shortfalls.fetch_add(1, Ordering::SeqCst) + 1 } else { 0 };
            if !post_commit_failure_should_quarantine(sidecar_shortfall, seen) {
                // Not Ready — the node still holds a chain it cannot advance past the pruning point
                // without the sidecar, and `is_synced` stays false. It is simply free to try
                // another peer, which is the whole difference.
                if self.ibd_lease.write().take().is_some_and(|lease| self.chain_participation().hold_for_import_recovery(lease)) {
                    return false;
                }
            }
            self.chain_participation().quarantine();
        } else if let Some(lease) = self.ibd_lease.write().take() {
            self.chain_participation().release_after_noop_ibd(lease);
        }
        replaced || recovering
    }

    /// Declare an outpoint this node's own PALW panel intends to spend, so a wallet asking the
    /// node which of its outputs are untouchable is told about it (audit3 H12). Idempotent; both
    /// the configured `--palw-fee-outpoint` and every rolling successor are declared.
    pub fn palw_reserve_outpoint(&self, outpoint: kaspa_consensus_core::tx::TransactionOutpoint) {
        self.palw_reserved_outpoints.reserve(outpoint);
    }

    /// Record the actual input and change from a locally submitted fee payment.
    /// An unreserved input does not establish a fee lineage.
    pub fn palw_reserve_successor(&self, previous: TransactionOutpoint, next: TransactionOutpoint) {
        self.palw_reserved_outpoints.reserve_successor(previous, next);
    }

    /// Probe only endpoints that can establish a known local fee lineage.
    pub fn palw_reserved_successor_probes(&self, limit: usize) -> Vec<TransactionOutpoint> {
        self.palw_reserved_outpoints.successor_probes(limit)
    }

    /// Wallet-facing projection from successor outpoints proven present at the
    /// response's selected ledger. The reservation set remains available for reorg.
    pub fn palw_reserved_outpoints_at(&self, confirmed_successors: &[TransactionOutpoint]) -> Vec<TransactionOutpoint> {
        self.palw_reserved_outpoints.project(confirmed_successors)
    }

    /// Everything this node has reserved, for the wallet-facing RPC.
    pub fn palw_reserved_outpoints(&self) -> Vec<kaspa_consensus_core::tx::TransactionOutpoint> {
        self.palw_reserved_outpoints.all()
    }

    /// Declare the directory this node's panel serves PALW material from (ADR-0084 Decision 5).
    /// Called once by the panel service as it registers its resolvers.
    pub fn palw_declare_retention_dir(&self, dir: std::path::PathBuf) {
        *self.palw_retention_dir.write() = Some(dir);
    }

    /// The panel's retention directory, for the wallet-facing RPC; `None` on a node with no panel.
    pub fn palw_retention_dir(&self) -> Option<std::path::PathBuf> {
        self.palw_retention_dir.read().clone()
    }

    /// This node's PALW runtime, as `getPalwNodeStatus` serves it (ADR-0122 §6.5).
    pub fn palw_runtime(&self) -> PalwNodeRuntimeV1 {
        let runtime = self.palw_runtime.read().clone();
        runtime.producer_snapshot(Instant::now())
    }

    /// Change the runtime record. The producer and the panel are its only writers.
    pub fn update_palw_runtime(&self, f: impl FnOnce(&mut PalwNodeRuntimeV1)) {
        f(&mut self.palw_runtime.write());
    }

    /// An IBD got past the sidecars, so the run of shortfalls is over.
    pub fn clear_sidecar_shortfalls(&self) {
        self.sidecar_shortfalls.store(0, Ordering::SeqCst);
    }

    /// Settle the gate after an IBD that succeeded, holding the node for at least `min_review`.
    ///
    /// Deliberately does NOT quarantine on an unverified competing claim. A passed-over offer is
    /// just an inv hash from some peer: it may be a side block, a merge block, or simply a newer
    /// block on the very chain we just synced. None of those are competing branches, and all of
    /// them out-weigh an older tip, so quarantining on "someone claimed more work" would fire on
    /// routine relay traffic and take honest nodes offline. Quarantine is reserved for the case
    /// this node can state without guessing — see [`FlowContext::finish_ibd_after_failure`].
    ///
    /// **Only an IBD that ADOPTED something re-enters the review.** This entered it
    /// unconditionally, on the reading that any finished IBD produces "a chain nothing has yet
    /// been compared against". Most IBDs produce nothing of the sort: they are forward syncs on
    /// the chain this node already committed to, and on a fast network they are routine. Each one
    /// re-armed the floor through `fetch_max`, so a node that IBDs more often than the floor is
    /// long never leaves review — it cannot mine, cannot attest, and reports `is_synced=false`,
    /// which is what a DNS seeder gates on.
    ///
    /// Measured on testnet-11: a node AT THE TIP (557 of 558 blocks, load 0.4) ran 22 IBDs in 16
    /// minutes and was held the entire time, its floor resetting to ~168s before each expiry.
    ///
    /// `active_consensus_replaced` is exactly the signal, and this function was clearing it
    /// without reading it. It is set in one place — where a staging consensus is committed, which
    /// is the node replacing its chain with a different one. A forward sync sets nothing, so it is
    /// as much a no-op for the gate as a FAILED IBD that replaced nothing, and it takes the same
    /// path back: restore whatever the node was before, review floor included if it was in one.
    ///
    /// The `ever_ready` half is not optional. A node's FIRST sync replaces nothing (there is no
    /// incumbent to stage against) and is precisely the case the review exists for — a chain the
    /// node raced onto and has compared against nothing. Without this it would go straight to
    /// Ready on it.
    pub fn finish_ibd_after_success(&self, min_review: Duration) {
        let replaced = self.active_consensus_replaced.swap(false, Ordering::SeqCst);
        let lease = self.ibd_lease.write().take();
        if lease.is_some_and(|lease| self.chain_participation().finish_import_recovery(lease, min_review.as_millis() as u64)) {
            return;
        }
        if replaced || !self.chain_participation().ever_ready() {
            self.chain_participation().enter_candidate_review(min_review.as_millis() as u64);
        } else if let Some(lease) = lease {
            self.chain_participation().release_after_noop_ibd(lease);
        }
    }

    /// Notifies that the UTXO set was reset due to pruning point change via IBD.
    pub fn on_pruning_point_utxoset_override(&self) {
        // Notifications from the flow context might be ignored if the inner channel is already closing
        // due to global shutdown, hence we ignore the possible error
        let _ = self.notification_root.notify(Notification::PruningPointUtxoSetOverride(PruningPointUtxoSetOverrideNotification {}));
    }

    /// Notifies that a transaction has been added to the mempool.
    pub async fn on_transaction_added_to_mempool(&self) {
        // TODO: call a handler function or a predefined registered service
    }

    /// Adds the rpc-submitted transaction to the mempool and propagates it to peers.
    ///
    /// kaspa-pq DoS hardening: only stake-attestation shards get high-priority/no-expiry
    /// treatment. Ordinary RPC txs (wallet sends, consolidation, bond/deposit funding, etc.)
    /// must remain low priority and broadcast-throttled, otherwise an operator-side loop can
    /// flood the high-priority lane and starve attestation liveness.
    pub async fn submit_rpc_transaction(
        &self,
        consensus: &ConsensusProxy,
        transaction: Transaction,
        orphan: Orphan,
    ) -> Result<(), ProtocolError> {
        let priority = rpc_transaction_priority(&transaction);
        let transaction_insertion = self
            .mining_manager()
            .clone()
            .validate_and_insert_transaction(consensus, transaction, priority, orphan, RbfPolicy::Forbidden)
            .await?;
        self.broadcast_transactions(
            transaction_insertion.accepted.iter().map(|x| x.id()),
            rpc_transaction_should_throttle_broadcast(priority),
        )
        .await;
        Ok(())
    }

    /// Replaces the rpc-submitted transaction into the mempool and propagates it to peers.
    ///
    /// Returns the removed mempool transaction on successful replace by fee.
    ///
    /// kaspa-pq DoS hardening: same priority split as [`Self::submit_rpc_transaction`].
    pub async fn submit_rpc_transaction_replacement(
        &self,
        consensus: &ConsensusProxy,
        transaction: Transaction,
    ) -> Result<Arc<Transaction>, ProtocolError> {
        let priority = rpc_transaction_priority(&transaction);
        let transaction_insertion = self
            .mining_manager()
            .clone()
            .validate_and_insert_transaction(consensus, transaction, priority, Orphan::Forbidden, RbfPolicy::Mandatory)
            .await?;
        self.broadcast_transactions(
            transaction_insertion.accepted.iter().map(|x| x.id()),
            rpc_transaction_should_throttle_broadcast(priority),
        )
        .await;
        // The combination of args above of Orphan::Forbidden and RbfPolicy::Mandatory should always result
        // in a removed transaction returned, however we prefer failing gracefully in case of future internal mempool changes
        transaction_insertion.removed.ok_or(ProtocolError::Other(
            "Replacement transaction was actually accepted but the *replaced* transaction was not returned from the mempool",
        ))
    }

    /// The locally authorized carrier path checks its guard in the actual worker.
    /// Successful insertions follow the ordinary RPC priority and broadcast policy.
    pub async fn submit_rpc_transaction_guarded(
        &self,
        consensus: &ConsensusProxy,
        transaction: Transaction,
        rbf_policy: RbfPolicy,
        guard: kaspa_mining::manager::LocalTransactionSubmissionGuard,
    ) -> Result<Option<Arc<Transaction>>, ProtocolError> {
        let priority = rpc_transaction_priority(&transaction);
        let insertion = self
            .mining_manager()
            .clone()
            .validate_and_insert_transaction_guarded(consensus, transaction, priority, Orphan::Forbidden, rbf_policy, guard)
            .await?;
        self.broadcast_transactions(insertion.accepted.iter().map(|tx| tx.id()), rpc_transaction_should_throttle_broadcast(priority))
            .await;
        Ok(insertion.removed)
    }

    /// Publish the resident holder's two funded carriers under the selected tip and import epoch
    /// used to prepare them. A previously admitted member can survive a partial submission.
    pub async fn submit_qf1_material_pair(
        &self,
        session: &ConsensusProxy,
        tip: BlockHash,
        epoch: u64,
        pair: [Transaction; 2],
    ) -> std::io::Result<()> {
        self.submit_qf1_material_pair_in_view(session, tip, epoch, None, pair).await
    }

    /// A locally replayed approval also pins the virtual publication which
    /// supplied its assignment and deadline. Check both members independently.
    pub async fn submit_qf1_material_pair_in_view(
        &self,
        session: &ConsensusProxy,
        tip: BlockHash,
        epoch: u64,
        generation: Option<u64>,
        pair: [Transaction; 2],
    ) -> std::io::Result<()> {
        use kaspa_mining::model::tx_query::TransactionQuery;
        use std::io;
        let pool = self.mining_manager();
        if pair.iter().any(|tx| tx.inputs.len() != 1) || pair[0].inputs[0].previous_outpoint == pair[1].inputs[0].previous_outpoint {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "expected distinct funded PANEL carriers"));
        }
        for tx in &pair {
            if pool.outpoint_is_spent_in_mempool(&tx.inputs[0].previous_outpoint)
                && !pool.clone().has_transaction(tx.id(), TransactionQuery::TransactionsOnly).await
            {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "another transaction uses a PANEL funding input"));
            }
        }
        for tx in pair {
            if pool.clone().has_transaction(tx.id(), TransactionQuery::TransactionsOnly).await {
                continue;
            }
            let manager = self.consensus_manager.clone();
            let guard: kaspa_mining::manager::LocalTransactionSubmissionGuard = Box::new(move |api| {
                let (s, stable) = api.pruning_import_status().map_err(|err| err.to_string())?;
                if !stable || s.epoch != epoch || s.active.is_some() || s.utxos_started || s.utxos_imported {
                    return Err("PANEL material import epoch changed".into());
                }
                // The native sink is an atomic snapshot. Check it again under
                // the mempool write lock without taking a consensus lock.
                let manager = manager.clone();
                Ok(Box::new(move |api| {
                    if api.get_sink() != tip || !manager.is_current_consensus_v1(api) {
                        return Err("PANEL material selected parent changed".into());
                    }
                    if generation.is_some() && api.palw_producer_read_generation_v1() != generation {
                        return Err("PANEL material publication changed".into());
                    }
                    Ok(())
                }))
            });
            tokio::time::timeout(
                Duration::from_secs(2),
                self.submit_rpc_transaction_guarded(session, tx, RbfPolicy::Forbidden, guard),
            )
            .await
            .map_err(io::Error::other)?
            .map_err(io::Error::other)?;
        }
        Ok(())
    }

    /// Returns true if the time has come for running the task cleaning mempool transactions.
    async fn should_run_mempool_scanning_task(&self) -> bool {
        self.transactions_spread.write().await.should_run_mempool_scanning_task()
    }

    /// Returns true if the time has come for a rebroadcast of the mempool high priority transactions.
    async fn should_rebroadcast(&self) -> bool {
        self.transactions_spread.read().await.should_rebroadcast()
    }

    async fn mempool_scanning_job_count(&self) -> u64 {
        self.transactions_spread.read().await.mempool_scanning_job_count()
    }

    async fn mempool_scanning_is_done(&self) {
        self.transactions_spread.write().await.mempool_scanning_is_done()
    }

    /// Queue native transaction announcements, including the tail of an idle batch.
    pub async fn broadcast_transactions<I: IntoIterator<Item = TransactionId>>(&self, transaction_ids: I, should_throttle: bool) {
        TransactionsSpread::broadcast_transactions(&self.transactions_spread, transaction_ids, should_throttle).await
    }

    /// §14.2: queue pending-EVM-tx hashes for inv broadcast to EVM-relay-capable
    /// (protocol ≥ 101) peers. Lower priority than UTXO tx gossip by design:
    /// the spread batches on a longer interval and its invs are shed (not
    /// disconnected) on receiver overflow.
    pub async fn broadcast_evm_transactions<I: IntoIterator<Item = EvmH256>>(&self, tx_hashes: I) {
        self.evm_transactions_spread.enqueue(tx_hashes);
    }

    async fn selected_evm_inventory(&self) -> Option<(EvmRelayView, Vec<EvmH256>)> {
        let session = self.consensus().session().await;
        let view = EvmRelayView::capture(&session);
        let hashes = self.mining_manager().clone().selected_evm_pending_hashes(&session).await.ok()?;
        drop(session);
        view.try_publish(&self.consensus_manager, || ())?;
        Some((view, hashes))
    }

    /// The P2P service polls this single consumer until shutdown. Reconcile
    /// after dequeue, including after a failed read or consensus replacement.
    pub(crate) async fn run_evm_inventories(&self) {
        loop {
            let batch = self.evm_transactions_spread.next_batch().await;
            let selected = if self.config.params.evm_pq_launch.is_some() {
                let Some(selected) = self.selected_evm_inventory().await else {
                    self.evm_transactions_spread.defer(batch);
                    continue;
                };
                Some(selected)
            } else {
                None
            };
            if let Err(batch) = batch.send(&self.hub, &self.consensus_manager, selected) {
                self.evm_transactions_spread.defer(batch);
            }
        }
    }

    #[cfg(feature = "evm")]
    pub(crate) async fn submit_selected_evm_transaction(
        &self, raw: Vec<u8>, peer: Option<std::net::IpAddr>,
    ) -> Result<EvmH256, EvmMempoolError> {
        use kaspa_consensus_core::evm::{EvmAddress, FlatHeadAccount, MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK};
        let cut = self.config.params.evm_pq_launch.map(|p| p.activation_daa);
        let mining = self.mining_manager().clone();
        let rpc = peer.is_none();
        if !rpc && cut.is_none() {
            return mining.submit_evm_transaction(raw);
        }
        if cut.is_some() && raw.len() > MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK {
            return Err(EvmMempoolError::Inadmissible("EVM payload exceeds the block limit".into()));
        }
        let waiting = mining.pending_evm(peer, &raw)?;
        let salt = self.config.palw_drill_genesis_salt.clone();
        // The session excludes pruning. MiningManager independently pins
        // the active instance for the actual queue mutation.
        self.consensus().session().await.spawn_blocking(move |c| {
            let _waiting = waiting;
            let generation = c.palw_producer_read_generation_v1()
                .ok_or_else(|| EvmMempoolError::StateUnavailable("no selected EVM publication".into()))?;
            let pq = if cut.is_some_and(|start| c.get_virtual_daa_score() >= start) {
                let binding = kaspa_consensus_core::pq_accounts::claimed_binding(&raw)
                    .ok_or_else(|| EvmMempoolError::Inadmissible("PQ envelope required".into()))?;
                let mut view = c.pq_evm_pool_view(&[binding])
                    .map_err(|e| EvmMempoolError::StateUnavailable(e.to_string()))?
                    .ok_or_else(|| EvmMempoolError::StateUnavailable("PQ activation changed".into()))?;
                if view.generation != generation {
                    return Err(EvmMempoolError::StateUnavailable("EVM publication changed before admission".into()));
                }
                let context = view.contexts.pop().flatten()
                    .ok_or_else(|| EvmMempoolError::StateUnavailable("no selected-branch owner binding".into()))?;
                Some((view, context))
            } else {
                None
            };
            let state = if rpc {
                let sender = match &pq {
                    Some((_, ctx)) => EvmAddress::from_bytes(ctx.sender),
                    None => {
                        let sender = mining.evm_recover_sender(&raw)?;
                        if let Some(why) = kaspa_evm::tx::palw_drill_evm_sender_refusal_v1(salt.as_ref(), &sender.as_bytes()) {
                            return Err(EvmMempoolError::Inadmissible(why));
                        }
                        sender
                    }
                };
                Some(match c.get_evm_flat_account_at_head(sender) {
                    Ok(FlatHeadAccount::AtHead(Some(a))) => (a.nonce, a.balance.try_to_u128().unwrap_or(u128::MAX)),
                    Ok(FlatHeadAccount::AtHead(None)) => (0, 0),
                    _ => c.get_evm_account_states(&[sender])
                        .map_err(|e| EvmMempoolError::StateUnavailable(e.to_string()))?
                        .get(&sender).copied().unwrap_or((0, 0)),
                })
            } else {
                None
            };
            match pq {
                Some((view, ctx)) => match mining.submit_pq_evm_transaction(c, &view, raw, ctx, state) {
                    // A peer may have a different selected binding or deadline.
                    Err(EvmMempoolError::Inadmissible(why)) if !rpc => Err(EvmMempoolError::StateUnavailable(why)),
                    other => other,
                },
                None => mining.submit_legacy_evm_at(c, generation, raw, state),
            }
        }).await
    }

    /// Adds the rpc-submitted EVM transaction to the EVM mempool (class-1
    /// admission inside) and, on success, queues it for P2P relay (§14.2).
    ///
    /// Audit H-1: the RPC ingress (both `eth_sendRawTransaction` and the gRPC
    /// `SubmitEvmTransaction`, which funnel through here) routes to the STATEFUL
    /// admission path: it reads the sender's canonical `(nonce, balance)` from the
    /// sink's committed EVM snapshot and rejects clearly-unselectable txs (unfunded /
    /// below-state-nonce / far-future-nonce) BEFORE they occupy a pool slot — closing
    /// the gap where the stateless path let them squat the mempool. It FAILS CLOSED
    /// (returns the retryable [`EvmMempoolError::StateUnavailable`]) when no canonical
    /// view is available (no committed snapshot at the sink — early / pre-activation),
    /// never falling back to the stateless submit (that fallback IS the gap).
    ///
    /// The P2P relay path intentionally KEEPS the stateless submit (no cheap canonical
    /// view there, by design — see `v8::txrelay_evm`). Below the EVM feature gate (the
    /// native, non-evm build) this is byte-identical to the previous stateless ingress.
    #[cfg(feature = "evm")]
    pub async fn submit_rpc_evm_transaction(&self, raw: Vec<u8>) -> Result<EvmH256, EvmMempoolError> {
        let submitted = self.submit_selected_evm_transaction(raw, None).await;
        let hash = match submitted {
            Ok(hash) => hash,
            // ADR-0115: a client sending a pending transaction again is asking for it to travel. The
            // first announcement went out once, to whoever was connected then — a producer that was
            // restarting never heard of it — so the duplicate is announced again before it is reported.
            Err(EvmMempoolError::Duplicate(hash)) => {
                self.broadcast_evm_transactions(once(hash)).await;
                return Err(EvmMempoolError::Duplicate(hash));
            }
            Err(e) => return Err(e),
        };
        self.broadcast_evm_transactions(once(hash)).await;
        Ok(hash)
    }

    /// Native (non-evm) build: the lane is inert; admission refuses with
    /// `Inadmissible` (this build cannot decode/recover EVM txs). Byte-identical to
    /// the pre-H-1 ingress — no canonical-state read, no new dependency.
    #[cfg(not(feature = "evm"))]
    pub async fn submit_rpc_evm_transaction(&self, raw: Vec<u8>) -> Result<EvmH256, EvmMempoolError> {
        let hash = match self.mining_manager().clone().submit_evm_transaction(raw) {
            Ok(hash) => hash,
            // ADR-0115: the evm build's rule, kept identical here.
            Err(EvmMempoolError::Duplicate(hash)) => {
                self.broadcast_evm_transactions(once(hash)).await;
                return Err(EvmMempoolError::Duplicate(hash));
            }
            Err(e) => return Err(e),
        };
        self.broadcast_evm_transactions(once(hash)).await;
        Ok(hash)
    }

    /// **ADR-0115: the EVM relay's own clock.** Called every [`EVM_RELAY_TICK`] by the P2P service,
    /// whether or not blocks arrive (on testnet-11 they are 15–60 minutes apart, and the relay used to
    /// move only when one did). The spread drains independently. Every
    /// [`EVM_REANNOUNCE_EVERY_TICKS`] ticks the pool is expired and pruned against the committed state
    /// and every pending hash is announced again to every EVM-relay peer. A peer asks only for the
    /// hashes it lacks, so an announcement a peer already heard costs 32 bytes and nothing else — and a
    /// producer that restarted, or connected after the first announcement, gets the transaction at the
    /// next round instead of never.
    pub async fn evm_relay_tick(&self) {
        let tick = self.evm_relay_ticks.fetch_add(1, Ordering::Relaxed) + 1;
        if !tick.is_multiple_of(EVM_REANNOUNCE_EVERY_TICKS) {
            return;
        }
        let session = self.consensus().unguarded_session();
        // The same gate as every tx relay: a node that is catching up has nothing current to offer.
        if !self.is_nearly_synced(&session).await {
            return;
        }
        let Some((_, hashes)) = self.selected_evm_inventory().await else { return };
        if !hashes.is_empty() {
            debug!("EVM relay: announcing {} pending transactions again (ADR-0115)", hashes.len());
            // Only hints. PQ networks reselect the batch again at dispatch.
            self.broadcast_evm_transactions(hashes).await;
        }
    }

    /// §14.2 / §9.2: queue deposit-lock outpoints for claim-inv broadcast to
    /// EVM-relay-capable (protocol ≥ 101) peers. Same low-priority profile as the
    /// EVM-tx spread.
    pub async fn broadcast_evm_deposit_claims<I: IntoIterator<Item = TransactionOutpoint>>(&self, outpoints: I) {
        self.evm_deposit_claims_spread.write().await.broadcast_evm_deposit_claims(outpoints).await
    }

    /// Queues an rpc-submitted (pre-validated) deposit claim into the local claim
    /// queue and, on success, gossips its lock outpoint for P2P relay (§14.2) so
    /// it reaches the dominant selected-chain producer regardless of which node
    /// the depositor submitted to. Returns `false` only when the queue is full.
    pub async fn submit_rpc_evm_deposit_claim(&self, claim: DepositClaim) -> bool {
        let outpoint = claim.deposit_outpoint;
        let queued = self.mining_manager().clone().submit_evm_deposit_claim(claim);
        if queued {
            self.broadcast_evm_deposit_claims(once(outpoint)).await;
        }
        queued
    }
}

#[async_trait]
impl ConnectionInitializer for FlowContext {
    fn validate_registered_connection(&self, router: &Router) -> Result<(), ProtocolError> {
        let props = router.properties();
        if let Some(at) = props.t12_pq_params_mismatch_at {
            let daa = self.consensus().unguarded_session().get_virtual_daa_score();
            if daa >= at {
                return Err(ProtocolError::WrongForkId(
                    self.config.network_name(), daa, at,
                    kaspa_consensus_core::fork_id_v1::ForkIdMismatch::T12PqParamsDiffer.to_string(),
                ));
            }
        }
        Ok(())
    }

    async fn initialize_connection(&self, router: Arc<Router>) -> Result<(), ProtocolError> {
        // Build the handshake object and subscribe to handshake messages
        let mut handshake = KaspadHandshake::new(&router);

        // We start the router receive loop only after we registered to handshake routes
        router.start();

        let network_name = self.config.network_name();

        let local_address = self.address_manager.lock().best_local_address();

        // **ADR-0072 SA-2 — the fork id, and the DAA score it is taken at.**
        //
        // `unguarded_session` rather than `session().await`: this runs before the peer is in the
        // hub or holds a flow, and blocking a handshake on the consensus session lock would let one
        // connection attempt wait on an IBD commit. The score is a snapshot and does not need to be
        // more than that — a node one block either side of a fence advertises a fired set the gate
        // already accepts as "the same schedule seen from another height".
        let local_daa_score = self.consensus().unguarded_session().get_virtual_daa_score();
        let local_fork_id = kaspa_consensus_core::fork_id_v1::fork_id_v1(&self.config.params, local_daa_score);

        let local_protocol_version = local_protocol_version_v1(self.config.palw_row_stream_ibd);
        // Build the local version message
        // Subnets are not currently supported
        let mut self_version_message = Version::new(
            local_address,
            self.node_id,
            network_name.clone(),
            None,
            local_protocol_version,
            self.config.genesis.hash.as_bytes().to_vec(),
            self.boot_consensus_ids().params.as_bytes().to_vec(),
            self.boot_consensus_ids().identity.as_bytes().to_vec(),
            self.boot_consensus_ids().schedule.as_bytes().to_vec(),
            local_fork_id.fired.as_bytes().to_vec(),
            local_fork_id.next,
        );
        self_version_message.isolated_gc2_profile_id = self.isolated_gc2_profile_id();
        self_version_message.gc2_certificate_relay = self.isolated_gc2_profile().is_some();
        // Negotiate support once. On a connection spanning activation,
        // every incoming and outgoing piece still checks the local release.
        let notice_fragments = self.isolated_gc2_profile().is_some_and(|profile| {
            kaspa_consensus_core::palw_gc2::court_v3::registration::notice_frame_contract(profile).is_some()
        });
        self_version_message.gc2_notice_fragments = notice_fragments;
        self_version_message.add_user_agent(name(), version(), &self.config.user_agent_comments);
        // TODO: get number of live services
        // TODO: disable_relay_tx from config/cmd

        // Perform the handshake
        let peer_version_message = handshake.handshake(self_version_message.into()).await?;
        // Get time_offset as accurate as possible by computing right after the handshake
        let time_offset = unix_now() as i64 - peer_version_message.timestamp;

        let peer_version: Version = peer_version_message.try_into()?;
        router.set_identity(peer_version.id);
        // Avoid duplicate connections
        if self.hub.has_peer(router.key()) {
            return Err(ProtocolError::PeerAlreadyExists(router.key()));
        }
        // And loopback connections...
        if self.node_id == router.identity() {
            return Err(ProtocolError::LoopbackConnection(router.key()));
        }

        if peer_version.network != network_name {
            return Err(ProtocolError::WrongNetwork(network_name, peer_version.network));
        }
        handshake_isolated_gc2_profile_verdict_v1(
            &self.isolated_gc2_profile_id(), &peer_version.isolated_gc2_profile_id,
        )?;
        if let Some(profile) = self.isolated_gc2_profile() {
            if !peer_version.gc2_certificate_relay || peer_version.protocol_version < PROTOCOL_VERSION_PALW_PREFIX_HISTORY {
                return Err(ProtocolError::Other("isolated GC2 peer lacks carrier-independent certificate relay"));
            }
            router.set_gc2_notice_transport_v3(profile, notice_fragments && peer_version.gc2_notice_fragments)?;
        }

        // Answering to the same network name does not mean running the same rules: the genesis,
        // then the rules (`handshake_rules_verdict_v1`, whose doc carries the reasons). `Ok(true)`
        // is a peer that agrees on every rule in force now and schedules a future fence
        // differently — kept, and reported here.
        let different_params = handshake_rule_ids_verdict_v1(
            &network_name,
            self.config.genesis.hash,
            self.boot_consensus_ids().params,
            self.boot_consensus_ids().identity,
            &peer_version,
        )?;
        let pq_mismatch = self.config.params.t12_pq_params_mismatch_at(different_params);
        let check_pq_peer = |daa| {
            if pq_mismatch.is_some_and(|at| daa >= at) {
                return Err(ProtocolError::WrongConsensusParams(
                    network_name.clone(),
                    self.boot_consensus_ids().params.to_string(),
                    describe_fingerprint(&peer_version.consensus_params_id),
                ));
            }
            Ok(())
        };
        check_pq_peer(local_daa_score)?;
        if different_params {
            warn!(
                "peer {} agrees on every rule in force now and schedules a FUTURE fence differently (local {}, \
                 peer {}); keeping the peer — the two builds agree on every block either can produce today and \
                 diverge at the earliest height they disagree about. If that height is already behind this chain, \
                 they are diverging NOW: compare the two builds' fence values before trusting this peer's tip",
                peer_version.id,
                self.boot_consensus_ids().schedule,
                describe_fingerprint(&peer_version.consensus_schedule_id),
            );
        }

        // **ADR-0072 SA-2 — and this is the check the two above cannot make.**
        //
        // `consensus_identity_id` refuses a peer that disagrees about a rule in force NOW, and the
        // warning above reports one that disagrees about a fence in the FUTURE without refusing it,
        // because refusing there would partition the network for the whole rollout (M1-6). Both are
        // computed with every fence normalised away, which is exactly what makes them blind to the
        // moment the schedule stops being about the future: at the fence, a build that carries it
        // and a build that does not disagree about every block produced from there on, and both
        // still fingerprint as peers. The un-upgraded minority keeps extending the old arm and
        // refuses the majority's blocks, and nothing in the handshake says a word.
        //
        // So the position goes on the wire. Everything compared here is derived locally — this
        // node's own `Params` and its own DAA score; the peer's bytes are only ever compared
        // against digests this node computed, never interpreted — and the verdict distinguishes
        // "behind on the same schedule" (every syncing node, kept) from "a different schedule"
        // (refused, but only once this node has actually crossed something).
        //
        // Armed only where an operator scheduled a gate fence: `fork_id_gate_armed_v1` reads
        // `palw_attempt_activation` (ADR-0072) and `palw_difficulty_priced_rows` (ADR-0083) —
        // testnet-11 schedules the second at DAA 1150 (2026-09-04), every other shipped preset
        // leaves both `None` and returns `Unfenced` before comparing anything. Three presets DO
        // schedule crescendo, which is why the gate is armed by those fields rather than by "has
        // this node crossed a fence" — see the module doc. Below its fence an armed gate only
        // warns (the arm below); from the fence it refuses the build that does not carry it.
        //
        // **And a peer kept on a warning is judged again, at the height its verdict turns.** A
        // handshake is one snapshot, and a node syncing from an empty datadir meets every
        // un-upgraded peer below the fence they lack — measured 2026-09-10, the explorer node kept
        // six of them past DAA 3,158. The height is computed here, stored with the peer, and
        // `rejudge_fork_ids` acts on it as this node's score climbs.
        let fork_id_record =
            fork_id_fields_v1(&self.config.params, local_daa_score, &peer_version.fork_id_fired, peer_version.fork_id_next);
        match kaspa_consensus_core::fork_id_v1::evaluate_fork_id_v1(
            &self.config.params,
            local_daa_score,
            &peer_version.fork_id_fired,
            peer_version.fork_id_next,
        ) {
            ForkIdVerdict::Unfenced | ForkIdVerdict::Agree => {}
            ForkIdVerdict::DisagreeBeforeAnyFence(mismatch) => {
                warn!(
                    "peer {} advertises a different fence schedule ({}), and this node has not reached the height the two \
                     schedules part at (DAA {}); keeping the peer — the two builds agree about every block either can \
                     produce today. {}",
                    peer_version.id,
                    mismatch,
                    local_daa_score,
                    match fork_id_record.fork_id_refusal_height {
                        Some(height) => format!("It will be judged again, and refused, when this node reaches DAA {height}"),
                        None => "Nothing on this build's schedule turns that into a refusal".to_string(),
                    },
                );
            }
            ForkIdVerdict::DisagreePastFence { mismatch, fired_through } => {
                return Err(ProtocolError::WrongForkId(network_name, local_daa_score, fired_through, mismatch.to_string()));
            }
        }

        debug!("protocol versions - self: {}, peer: {}", local_protocol_version, peer_version.protocol_version);

        // Register all flows according to version
        let (flows, applied_protocol_version) = match peer_version.protocol_version.min(local_protocol_version) {
            PROTOCOL_VERSION_PALW_ROW_STREAM => {
                (v8::register(self.clone(), router.clone(), PROTOCOL_VERSION_PALW_ROW_STREAM), PROTOCOL_VERSION_PALW_ROW_STREAM)
            }
            PROTOCOL_VERSION => (v8::register(self.clone(), router.clone(), PROTOCOL_VERSION), PROTOCOL_VERSION),
            PROTOCOL_VERSION_PALW_SNAPSHOT_COMPRESSED => (
                v8::register(self.clone(), router.clone(), PROTOCOL_VERSION_PALW_SNAPSHOT_COMPRESSED),
                PROTOCOL_VERSION_PALW_SNAPSHOT_COMPRESSED,
            ),
            PROTOCOL_VERSION_PALW_SNAPSHOT_CHUNKS => (
                v8::register(self.clone(), router.clone(), PROTOCOL_VERSION_PALW_SNAPSHOT_CHUNKS),
                PROTOCOL_VERSION_PALW_SNAPSHOT_CHUNKS,
            ),
            PROTOCOL_VERSION_PALW_INTERVAL => {
                (v8::register(self.clone(), router.clone(), PROTOCOL_VERSION_PALW_INTERVAL), PROTOCOL_VERSION_PALW_INTERVAL)
            }
            // Back-compat: the 104 set (everything but ADR-0077 Decision 8's interval lane). Such
            // a peer is never SENT an interval message — both sends are version-filtered — and
            // never emits one, so a seat pulling an opening from a 104 executor hears nothing and
            // reaches the half-window arm exactly as it would for an executor that is offline.
            PROTOCOL_VERSION_PALW_PULL => {
                (v8::register(self.clone(), router.clone(), PROTOCOL_VERSION_PALW_PULL), PROTOCOL_VERSION_PALW_PULL)
            }
            // Back-compat: the 103 set (everything but the material pull). Claim/EVM relays and
            // the PALW push gossip are all present; such a peer is never sent a
            // PalwMaterialRequest (the send is version-filtered), so nothing unroutable reaches it.
            PROTOCOL_VERSION_PRE_PALW_PULL => {
                (v8::register(self.clone(), router.clone(), PROTOCOL_VERSION_PRE_PALW_PULL), PROTOCOL_VERSION_PRE_PALW_PULL)
            }
            // §14.2 back-compat: an EVM-tx-relay (101) peer that predates the
            // deposit-claim relay. Register the 101 flow set (EVM-tx relay, NO
            // claim relay) — claim messages (oneof 67-70) are version-filtered to
            // >= 102, so we never send one to a 101 peer (unroutable → disconnect).
            PROTOCOL_VERSION_EVM_RELAY => {
                (v8::register(self.clone(), router.clone(), PROTOCOL_VERSION_EVM_RELAY), PROTOCOL_VERSION_EVM_RELAY)
            }
            // §14.2 back-compat: pre-EVM-relay kaspa-pq binaries. Same flow set
            // minus the EVM relay flows; all EVM gossip towards such peers is
            // version-filtered (an unroutable payload type disconnects them).
            PROTOCOL_VERSION_NO_EVM_RELAY => {
                (v8::register(self.clone(), router.clone(), PROTOCOL_VERSION_NO_EVM_RELAY), PROTOCOL_VERSION_NO_EVM_RELAY)
            }
            8 => (v8::register(self.clone(), router.clone(), 8), 8),
            7 => (v7::register(self.clone(), router.clone()), 7),
            v => return Err(ProtocolError::VersionMismatch(local_protocol_version, v)),
        };

        // Build and register the peer properties
        let peer_properties = Arc::new(PeerProperties {
            user_agent: peer_version.user_agent.to_owned(),
            advertised_protocol_version: peer_version.protocol_version,
            protocol_version: applied_protocol_version,
            disable_relay_tx: peer_version.disable_relay_tx,
            subnetwork_id: peer_version.subnetwork_id.to_owned(),
            time_offset,
            t12_pq_params_mismatch_at: pq_mismatch,
            ..fork_id_record
        });
        router.set_properties(peer_properties);

        // Send and receive the ready signal
        handshake.exchange_ready_messages().await?;
        // This connection was not in the hub while READY was in flight.
        if pq_mismatch.is_some() {
            check_pq_peer(self.consensus().unguarded_session().get_virtual_daa_score())?;
        }

        info!("Registering p2p flows for peer {} for protocol version {}", router, applied_protocol_version);

        // Launch all flows. Note we launch only after the ready signal was exchanged
        for flow in flows {
            flow.launch();
        }

        // **ADR-0115: a peer that connects after a transaction was announced never heard of it.** Tell
        // it what the pool holds, once, now — it asks only for what it lacks (and ignores all of it while
        // it is still syncing; the relay's clock covers that case a few minutes later).
        // A temporary history gap or instance swap skips only the inventory.
        if applied_protocol_version >= PROTOCOL_VERSION_EVM_RELAY && let Some((view, hashes)) = self.selected_evm_inventory().await {
            for chunk in hashes.chunks(crate::flowcontext::evm_transactions::MAX_INV_PER_EVM_TX_INV_MSG) {
                let msg = make_message!(
                    Payload::InvEvmTransactions,
                    kaspa_p2p_lib::pb::InvEvmTransactionsMessage { hashes: chunk.iter().map(|h| h.as_bytes().to_vec()).collect() }
                );
                let Ok(enqueue) = router.prepare_enqueue(msg) else { break };
                if view.try_publish(&self.consensus_manager, enqueue).is_none() {
                    break;
                }
            }
        }

        if router.is_outbound() || peer_version.address.is_some() {
            let mut address_manager = self.address_manager.lock();

            if router.is_outbound() {
                address_manager.add_address(router.net_address().into());
            }

            if let Some(peer_ip_address) = peer_version.address {
                address_manager.add_address(peer_ip_address);
            }
        }

        // Note: we deliberately do not hold the handshake in memory so at this point receivers for handshake subscriptions
        // are dropped, hence effectively unsubscribing from these messages. This means that if the peer re-sends them
        // it is considered a protocol error and the connection will disconnect

        Ok(())
    }
}

/// **What the handshake refuses a peer's RULES on: the genesis, then the consensus fingerprint**
/// (with the identity escape of audit M1-6). `Ok(false)` is a peer on the same rules; `Ok(true)` a
/// peer that agrees on every rule in force now and schedules a future fence differently, which the
/// caller keeps and reports.
///
/// **The genesis first.** Answering to the same network name does not mean running the same
/// rules: testnet-22 forked because an older build computed different overlay commitments while
/// presenting a handshake indistinguishable from a correct node's. The two peered, synced from each
/// other, and disagreed about block validity — which no amount of candidate selection downstream
/// can repair, because by then both sides believe they are right. So they are separated here,
/// before either can become an IBD source for the other. It is also what refuses a testnet-12
/// DRILL and public testnet-12 to each other (ADR-0152 §8.2, T53): both answer to `testnet-12`, and
/// the drill salt moved the drill's genesis.
///
/// Peers predating these fields send them empty. Treated as a mismatch rather than waved through:
/// an unknown rule set is exactly the case this check exists for, and the protocol version bump
/// means anything that omits them is an older build.
///
/// **Refuse on the rules; report on the schedule** (audit M1-6). The exact comparison is what a
/// peer predating the split expects, and it is still what runs against one. Between two builds that
/// carry the identity id, the gate moves to the half whose difference actually invalidates history:
/// a build that merely SCHEDULES a fence at a future height agrees with an un-upgraded peer about
/// every block either can produce today, and refusing it there partitions the network for the whole
/// rollout — which is what made "ship consensus changes as an activation, never a re-genesis"
/// impossible to obey. They diverge at H, where fork choice is the right instrument.
///
/// **"Scheduled" is not "already in force"** (re-audit R-1). `consensus_identity_id` keeps a fence
/// that is active at GENESIS distinguishable, because two builds that disagree about one of those
/// disagree about block 1 — they are not on the same chain, and letting them peer turns a handshake
/// refusal into a silent fork. The residual, which the caller's warning must not overstate: two
/// builds that both arm a fence in the past at DIFFERENT non-zero heights still land on `Ok(true)`,
/// and they can disagree about history between those heights.
///
/// A pure function of the local chain and the peer's version message, so the refusal is tested on
/// the handshake's own comparison and not on a restatement of it.
#[cfg(test)]
fn handshake_rules_verdict_v1(
    network_name: &str,
    local_genesis: BlockHash,
    local_params: &kaspa_consensus_core::config::params::Params,
    peer_version: &Version,
) -> Result<bool, ProtocolError> {
    handshake_rule_ids_verdict_v1(
        network_name,
        local_genesis,
        local_params.consensus_params_id(),
        local_params.consensus_identity_id(),
        peer_version,
    )
}

fn handshake_isolated_gc2_profile_verdict_v1(local: &[u8], peer: &[u8]) -> Result<(), ProtocolError> {
    if local != peer {
        return Err(ProtocolError::WrongIsolatedGc2Profile(describe_fingerprint(local), describe_fingerprint(peer)));
    }
    Ok(())
}

fn handshake_rule_ids_verdict_v1(
    network_name: &str,
    local_genesis: BlockHash,
    local_params_id: Hash256,
    local_identity: Hash256,
    peer_version: &Version,
) -> Result<bool, ProtocolError> {
    if peer_version.genesis_hash != local_genesis.as_bytes().to_vec() {
        return Err(ProtocolError::WrongGenesis(
            network_name.to_owned(),
            local_genesis.to_string(),
            describe_fingerprint(&peer_version.genesis_hash),
        ));
    }
    if peer_version.consensus_params_id == local_params_id.as_bytes().to_vec() {
        return Ok(false);
    }
    let identity_agrees =
        !peer_version.consensus_identity_id.is_empty() && peer_version.consensus_identity_id == local_identity.as_bytes();
    if !identity_agrees {
        return Err(ProtocolError::WrongConsensusParams(
            network_name.to_owned(),
            local_params_id.to_string(),
            describe_fingerprint(&peer_version.consensus_params_id),
        ));
    }
    Ok(true)
}

/// **The fork-id half of a peer's properties, as the handshake stores it**: what the peer
/// advertised, and the local score from which this node's gate refuses it. One function so the
/// handshake and the tests that pin the re-judge build the record the same way.
fn fork_id_fields_v1(
    params: &kaspa_consensus_core::config::params::Params,
    local_daa_score: u64,
    peer_fired: &[u8],
    peer_next: u64,
) -> PeerProperties {
    PeerProperties {
        fork_id_fired: peer_fired.to_vec(),
        fork_id_next: peer_next,
        fork_id_refusal_height: kaspa_consensus_core::fork_id_v1::fork_id_refusal_height_v1(
            params,
            local_daa_score,
            peer_fired,
            peer_next,
        ),
        fork_id_judged_at_daa: local_daa_score,
        ..Default::default()
    }
}

/// **One connected peer, judged again at this node's current score** — the refusal to disconnect
/// it with, or `None` to keep it.
///
/// Only a peer whose stored refusal height this node has reached is evaluated at all, so the
/// common case (a peer that agreed at the handshake, height `None`) costs one comparison. The
/// evaluation itself is the handshake's own, on the fork id the peer advertised there.
fn fork_id_rejudge_v1(
    params: &kaspa_consensus_core::config::params::Params,
    local_daa_score: u64,
    properties: &PeerProperties,
) -> Option<(kaspa_consensus_core::fork_id_v1::ForkIdMismatch, u64)> {
    if let Some(at) = properties.t12_pq_params_mismatch_at.filter(|at| *at <= local_daa_score) {
        return Some((kaspa_consensus_core::fork_id_v1::ForkIdMismatch::T12PqParamsDiffer, at));
    }
    // The named refusal first: a snapshot that already disagreed is refused for what it said.
    let named = if properties.fork_id_refusal_height.is_none_or(|height| height > local_daa_score) {
        None
    } else {
        match kaspa_consensus_core::fork_id_v1::evaluate_fork_id_v1(
            params,
            local_daa_score,
            &properties.fork_id_fired,
            properties.fork_id_next,
        ) {
            ForkIdVerdict::DisagreePastFence { mismatch, fired_through } => Some((mismatch, fired_through)),
            _ => None,
        }
    };
    if named.is_some() {
        return named;
    }
    // A connection judged below a gate fence this node has since crossed, whose announcement cannot prove it carries the
    // fence (the int-11 drill: an old node stayed connected across the fence and stalled at H − 1, never dropped).
    if let Some(crossed) = kaspa_consensus_core::fork_id_v1::fork_id_crossing_rejudge_v1(
        params,
        local_daa_score,
        properties.fork_id_judged_at_daa,
        &properties.fork_id_fired,
    ) {
        return Some((kaspa_consensus_core::fork_id_v1::ForkIdMismatch::NotCarriedPastCrossedFence { fence: crossed }, crossed));
    }
    None
}

impl FlowContext {
    /// **Judge again every peer whose fork-id verdict has turned since its handshake** (ADR-0072
    /// SA-2, 2026-09-10).
    ///
    /// The handshake keeps a peer that disagrees about a fence neither side has reached, and stores
    /// the local DAA score from which the gate would refuse it (`fork_id_refusal_height_v1`). This
    /// is where that height is acted on: every peer whose height this node has reached is evaluated
    /// again with the fork id it advertised, and a refusal disconnects it with the text the handshake
    /// would have used, so a log search for the refusal finds both. Without it a node that synced
    /// from an empty datadir kept every un-upgraded peer it met below the fence for as long as the
    /// connection lived — six of them on the explorer node, measured 2026-09-10.
    ///
    /// Called after a block is processed and when an IBD completes: the two ways this node's virtual
    /// DAA moves. Cheap when nothing is due — one score read and one comparison per peer — and a
    /// no-op wherever the gate is not armed.
    pub async fn rejudge_fork_ids(&self) {
        if !kaspa_consensus_core::fork_id_v1::fork_id_gate_armed_v1(&self.config.params) {
            return;
        }
        let local_daa_score = self.consensus().unguarded_session().get_virtual_daa_score();
        for peer in self.hub.active_peers() {
            if let Some((mismatch, fired_through)) = fork_id_rejudge_v1(&self.config.params, local_daa_score, &peer.properties()) {
                let refusal =
                    ProtocolError::WrongForkId(self.config.network_name(), local_daa_score, fired_through, mismatch.to_string());
                warn!("P2P, judged connected peer {} again and disconnecting it: {}", peer.net_address(), refusal);
                // The peer's operator reads the reason in their own log as a received reject — the
                // same line the handshake would have sent them.
                let _ = self
                    .hub
                    .send(
                        peer.key(),
                        make_message!(Payload::Reject, kaspa_p2p_lib::pb::RejectMessage { reason: refusal.to_reject_message() }),
                    )
                    .await;
                self.hub.terminate(peer.key()).await;
            }
        }
    }
}

/// **ADR-0077 Decision 8's asks** (workstream B2) — kept in their own `impl` block, at the end of
/// the file, so that this lane and the handshake/version code above never share a merge hunk.
impl FlowContext {
    /// **Ask the network for one checkpoint interval's opening** (ADR-0077 Decision 8).
    ///
    /// Sent by a free-prompt seat for each interval its draw names. Broadcast to every capable
    /// peer, the shape `request_palw_material` starts from: the executor's own node answers from
    /// its retained capture, and any node that still holds a whole payload for the claim (a
    /// foreign retention) can answer too. The answer comes back to this node alone and is admitted
    /// only because this node asked (`note_interval_pull_request` first, or the center drops it as
    /// unsolicited). Version-filtered to the interval lane: a 104 peer has no route for the
    /// request type and would disconnect on it.
    ///
    /// `pubkey` / `signature` / `requested_daa` are ADR-0077 SA-2's authentication, assembled by
    /// the caller — the panel service, which is the only party holding the bond's ML-DSA-87 key.
    /// This layer carries them and checks nothing: a transport that verified signatures would be a
    /// transport holding opinions about who is bonded.
    pub async fn request_palw_interval_opening(
        &self,
        claim: kaspa_hashes::Hash64,
        interval_index: u32,
        pubkey: Vec<u8>,
        signature: Vec<u8>,
        requested_daa: u64,
        leaf_index: Option<u64>,
    ) {
        if !self.palw_v2_active() {
            return;
        }
        let msg = kaspa_p2p_lib::make_message!(
            kaspa_p2p_lib::pb::kaspad_message::Payload::PalwIntervalOpeningRequest,
            kaspa_p2p_lib::pb::PalwIntervalOpeningRequestMessage {
                claim_id: Some(claim.into()),
                interval_index,
                requester_pubkey: pubkey,
                signature,
                requested_daa,
                leaf_index: leaf_index.unwrap_or(0),
            }
        );
        self.hub().broadcast_to_peers_with_min_version(msg, PROTOCOL_VERSION_PALW_INTERVAL).await;
    }

    /// **The signed whole-capture pull** (ADR-0077 SA-2's last sentence: "the same rule covers
    /// `request_palw_material` today"). Identical to [`Self::request_palw_material`] but carrying
    /// the requester's bond key and signature, so a serving node can refuse a stranger. Preferred
    /// by every caller that holds a key; the unsigned form stays for a node that does not.
    pub async fn request_palw_material_signed(
        &self,
        claim: kaspa_hashes::Hash64,
        pubkey: Vec<u8>,
        signature: Vec<u8>,
        requested_daa: u64,
    ) {
        if !self.palw_v2_active() {
            return;
        }
        let msg = kaspa_p2p_lib::make_message!(
            kaspa_p2p_lib::pb::kaspad_message::Payload::PalwMaterialRequest,
            kaspa_p2p_lib::pb::PalwMaterialRequestMessage {
                claim_id: Some(claim.into()),
                requester_pubkey: pubkey,
                signature,
                requested_daa,
            }
        );
        self.hub().broadcast_to_peers_with_min_version(msg, PROTOCOL_VERSION_PALW_PULL).await;
    }
}

#[cfg(test)]
mod isolated_gc2_handshake_tests {
    use super::handshake_isolated_gc2_profile_verdict_v1;

    #[test]
    fn isolated_profile_matches_before_any_history_or_fence_comparison() {
        let first = [1u8; 64];
        let second = [2u8; 64];
        assert!(handshake_isolated_gc2_profile_verdict_v1(&[], &[]).is_ok());
        assert!(handshake_isolated_gc2_profile_verdict_v1(&first, &first).is_ok());
        assert!(handshake_isolated_gc2_profile_verdict_v1(&first, &[]).is_err());
        assert!(handshake_isolated_gc2_profile_verdict_v1(&[], &first).is_err());
        assert!(handshake_isolated_gc2_profile_verdict_v1(&first, &second).is_err());
    }
}
