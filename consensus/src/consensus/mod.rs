pub mod cache_policy_builder;
pub mod ctl;
mod exec_carrier;
mod gc2_material_status;
mod gc2_material_gate;
mod gc2_material_finality;
mod legacy_court;
mod gc2_dealer_funding;
mod gc2_original_history;
pub mod factory;
pub mod services;
pub mod storage;
pub mod test_consensus;

mod evm_replay_market_owned_v2;
#[cfg(test)]
mod evm_view_projection_hook_v2;
mod palw_material_hold;
mod material_reorg;
#[cfg(feature = "private-integration-config")]
pub mod isolated_owner;
mod utxo_set_override;
pub use utxo_set_override::genesis_initial_utxo_set;
mod t12_native_scope;

use crate::pipeline::virtual_processor::PalwWeighFaultV2;
use kaspa_consensus_core::Hash64;

use crate::{
    config::Config,
    errors::{BlockProcessResult, RuleError},
    model::{
        services::reachability::ReachabilityService,
        stores::{
            DB,
            acceptance_data::AcceptanceDataStoreReader,
            block_transactions::BlockTransactionsStoreReader,
            dns_state::DnsStateStoreReader,
            ghostdag::{GhostdagData, GhostdagStoreReader},
            headers::{CompactHeaderData, HeaderStoreReader},
            headers_selected_tip::HeadersSelectedTipStoreReader,
            past_pruning_points::PastPruningPointsStoreReader,
            pruning::PruningStoreReader,
            relations::RelationsStoreReader,
            selected_chain::SelectedChainStore,
            stake_bonds::StakeBondsStoreReader,
            statuses::StatusesStoreReader,
            tips::{TipsStore, TipsStoreReader},
            utxo_set::UtxoSetStoreReader,
            virtual_state::VirtualState,
        },
    },
    pipeline::{
        ProcessingCounters,
        body_processor::BlockBodyProcessor,
        deps_manager::{BlockProcessingMessage, BlockResultSender, BlockTask, VirtualStateProcessingMessage},
        header_processor::HeaderProcessor,
        pruning_processor::processor::{PruningProcessingMessage, PruningProcessor},
        virtual_processor::{VirtualStateProcessor, errors::PruningImportResult},
    },
    processes::{
        ghostdag::ordering::SortableBlock,
        window::{WindowManager, WindowType},
    },
};
use kaspa_consensus_core::{
    BlockHashSet, BlueWorkType, ChainPath, HashMapCustomHasher,
    acceptance_data::{AcceptanceData, MergesetBlockAcceptanceData},
    api::{
        BlockValidationFutures, ConsensusApi, ConsensusStats,
        args::{TransactionValidationArgs, TransactionValidationBatchArgs},
        stats::BlockCount,
    },
    block::{
        Block, BlockTemplate, TemplateBuildMode, TemplateTransactionSelector, TemplateTransactionSelectorFactory, VirtualStateApproxId,
    },
    blockhash::BlockHashExtensions,
    blockstatus::BlockStatus,
    coinbase::MinerData,
    daa_score_timestamp::DaaScoreTimestamp,
    dns_finality::{
        ActiveValidatorSet, AttestationQualityDeficit, CanonicalLaggedEpochAnchor, DnsConfirmation, StakeBondPage, StakeBondQuery,
        StakeBondRecord, ValidatorAttestationTarget, ValidatorRecord, dns_confirmation_from_state, epoch_meets_quality_floor,
        is_bond_active_at, paginate_stake_bonds, ready_epoch_from_tip_blue_score, required_stake_for_quality_floor,
        stake_attestation_message,
    },
    errors::{
        coinbase::CoinbaseResult,
        consensus::{ConsensusError, ConsensusResult},
        difficulty::DifficultyError,
        pruning::PruningImportError,
        tx::TxResult,
    },
    header::Header,
    mass::{ContextualMasses, NonContextualMasses},
    merkle::calc_hash_merkle_root,
    mining_rules::MiningRules,
    network::NetworkType,
    pruning::{
        PruningImportSessionStateV1, PruningImportSessionV1, PruningPointProof, PruningPointTrustedData, PruningPointsList,
        PruningProofMetadata,
    },
    trusted::{ExternalGhostdagData, TrustedBlock},
    tx::{
        MutableTransaction, Transaction, TransactionId, TransactionIndexType, TransactionOutpoint, TransactionQueryResult,
        TransactionType, UtxoEntry,
    },
};
use kaspa_consensus_notify::root::ConsensusNotificationRoot;

use crossbeam_channel::{
    Receiver as CrossbeamReceiver, Sender as CrossbeamSender, bounded as bounded_crossbeam, unbounded as unbounded_crossbeam,
};
use itertools::Itertools;
use kaspa_consensusmanager::{SessionLock, SessionReadGuard};

use kaspa_consensus_core::BlockHash;
use kaspa_core::{info, warn};
use kaspa_database::prelude::StoreResultExt;
use kaspa_muhash::MuHash;
use kaspa_txscript::caches::TxScriptCacheCounters;
use kaspa_utils::arc::ArcExtensions;
use rocksdb::WriteBatch;

use std::{
    cmp,
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet, VecDeque},
    future::Future,
    iter::once,
    ops::Deref,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};
use tokio::sync::oneshot;

use self::{services::ConsensusServices, storage::ConsensusStorage};

use crate::model::stores::selected_chain::SelectedChainStoreReader;

/// Produced only by the ordinary node's archival reconciliation of accepted
/// state. No caller can provide a digest or counts in lieu of reconciliation.
pub(crate) struct T12PqVerifiedMarketClose {
    anchor: kaspa_consensus_core::palw_gc2::capacity_v1::CapacityAnchorV1,
    close: kaspa_consensus_core::config::params::pq_fence::MarketCloseV1,
}

impl T12PqVerifiedMarketClose {
    pub(crate) fn for_parent(
        &self,
        anchor: kaspa_consensus_core::palw_gc2::capacity_v1::CapacityAnchorV1,
    ) -> Option<kaspa_consensus_core::config::params::pq_fence::MarketCloseV1> {
        (self.anchor == anchor).then_some(self.close)
    }
}

pub struct Consensus {
    // DB
    db: Arc<DB>,

    // Channels
    block_sender: CrossbeamSender<BlockProcessingMessage>,

    // Processors
    pub(super) header_processor: Arc<HeaderProcessor>,
    pub(super) body_processor: Arc<BlockBodyProcessor>,
    pub(super) virtual_processor: Arc<VirtualStateProcessor>,
    pub(super) pruning_processor: Arc<PruningProcessor>,

    // Storage
    pub(super) storage: Arc<ConsensusStorage>,

    // Services and managers
    pub(super) services: Arc<ConsensusServices>,

    // Pruning lock
    pruning_lock: SessionLock,

    // Notification management
    notification_root: Arc<ConsensusNotificationRoot>,

    reorg_material: parking_lot::Mutex<material_reorg::ReorgCache>,
    service_drain: kaspa_consensus_core::palw_autonomous_income::ServiceDrainProgressV1,
    material_gate: gc2_material_gate::MaterialGate,

    // Counters
    counters: Arc<ProcessingCounters>,

    // Config
    config: Arc<Config>,

    // Other
    creation_timestamp: u64,

    // Signals
    is_consensus_exiting: Arc<AtomicBool>,
    processors_started: AtomicBool,
    db_has_history: bool,
}

impl Deref for Consensus {
    type Target = ConsensusStorage;

    fn deref(&self) -> &Self::Target {
        &self.storage
    }
}

pub(crate) fn reader_store_io_error(error: kaspa_database::prelude::StoreError) -> std::io::Error {
    use kaspa_database::prelude::StoreError;
    use std::io::{Error, ErrorKind};
    let kind = match &error {
        StoreError::DbError(db) if db.kind() == rocksdb::ErrorKind::Corruption => ErrorKind::InvalidData,
        StoreError::DataInconsistency(_) | StoreError::DeserializationError(_)
        | StoreError::KeyAlreadyExists(_) | StoreError::HashAlreadyExists(_) => ErrorKind::InvalidData,
        StoreError::KeyNotFound(_) | StoreError::LocalResourceUnavailable(_) | StoreError::DbError(_) => ErrorKind::WouldBlock,
    };
    Error::new(kind, error)
}

// Only KeyNotFound can mean a fresh database. An existing active
// generation must already own the configured anchor before any init writes.
fn startup_history_v1(
    stored: kaspa_database::prelude::StoreResult<BlockHash>, expected: BlockHash, require_existing: bool,
) -> std::io::Result<bool> {
    use std::io::{Error, ErrorKind};
    match stored.optional().map_err(reader_store_io_error)? {
        Some(block) if block == expected => Ok(true),
        Some(_) => Err(Error::new(ErrorKind::InvalidData, "consensus DB genesis differs from configured chain")),
        None if require_existing => Err(Error::new(ErrorKind::InvalidData, "active consensus generation lost its genesis anchor")),
        None => Ok(false),
    }
}

#[cfg(test)]
#[test]
fn startup_history_distinguishes_fresh_staging_missing_active_and_store_refusal() {
    use kaspa_database::prelude::{DbKey, StoreError};
    use std::io::ErrorKind;
    let id = BlockHash::from_u64_word(4);
    let missing = || Err(StoreError::KeyNotFound(DbKey::new(&[1], &[2u8][..])));
    assert!(!startup_history_v1(missing(), id, false).unwrap());
    assert!(startup_history_v1(Ok(id), id, true).unwrap());
    assert_eq!(startup_history_v1(missing(), id, true).unwrap_err().kind(), ErrorKind::InvalidData);
    assert_eq!(startup_history_v1(Ok(BlockHash::default()), id, false).unwrap_err().kind(), ErrorKind::InvalidData);
    for required in [true, false] {
        let refused = Err(StoreError::LocalResourceUnavailable("lease".into()));
        assert_eq!(startup_history_v1(refused, id, required).unwrap_err().kind(), ErrorKind::WouldBlock);
        let invalid = Err(StoreError::DataInconsistency("digest".into()));
        assert_eq!(startup_history_v1(invalid, id, required).unwrap_err().kind(), ErrorKind::InvalidData);
    }
}

// The candidate reader provides Blue first. The signed calendar uses
// DAA first. Share the conversion and the legacy exemption with RPC.
fn tb1_binding_candidate(
    blue: Option<u64>,
    daa: u64,
    check: impl FnOnce(Option<(u64, u64)>) -> Result<Option<kaspa_consensus_core::palw_tb1::common_rebootstrap::calendar::Window>, &'static str>,
) -> std::io::Result<()> {
    let window = check(blue.map(|b| (daa, b))).map_err(std::io::Error::other)?;
    if window.is_some() && blue.is_none() {
        return Err(std::io::Error::other("initial binding requires the actual candidate Blue score"));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn tb1_holder_and_rpc_bind_daa_then_blue_and_keep_the_legacy_exemption() {
    use kaspa_consensus_core::palw_tb1::common_rebootstrap::calendar::Window;
    let window = Window {
        from_daa: 50, deadline_exclusive_daa: 71, first_exchange_blue: 18,
        last_candidate_blue: 14, remaining_bindings: 3, spare_blue: 0, last_candidate_daa: 70, spare_daa: 0,
    };
    let check = |point| match point {
        None | Some((70, 14)) => Ok(Some(window)),
        _ => Err("candidate outside the original horizon"),
    };
    tb1_binding_candidate(Some(14), 70, check).unwrap();
    assert!(tb1_binding_candidate(Some(15), 70, check).is_err());
    assert!(tb1_binding_candidate(Some(14), 71, check).is_err());
    assert!(tb1_binding_candidate(None, 70, check).is_err());
    tb1_binding_candidate(None, 70, |_| Ok(None)).unwrap();
}

struct Gc2SyncPhaseV1 {
    phase: &'static str,
    resume: &'static str,
    history: Option<kaspa_consensus_core::errors::consensus::HistoryReadV1>,
    reason: Option<String>,
}

// Publication of the virtual ledger and activation of the protected
// checkpoint have independent lifetimes. An unpublished owner or a new
// stop keeps the observation diagnostic even after a successful clock read.
fn gc2_sync_clock_v1(clock: std::io::Result<()>, held: bool) -> std::io::Result<()> {
    clock?;
    if held {
        return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "bootstrap protection pending"));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn gc2_sync_requires_a_published_unheld_origin_even_after_a_fresh_clock() {
    let status = gc2_sync_phase_v1(gc2_sync_clock_v1(Ok(()), true), false, false, false, false,
        || panic!("held publication"), || panic!("held checkpoint"));
    assert_eq!(status.phase, "checkpointHold");
    assert_eq!(status.resume, "independentlyAdoptFreshCheckpoint");
    assert!(gc2_sync_clock_v1(Ok(()), false).is_ok());
    let error = std::io::ErrorKind::InvalidData;
    assert_eq!(gc2_sync_clock_v1(Err(error.into()), true).unwrap_err().kind(), error);
}

fn gc2_sync_phase_v1(
    clock: std::io::Result<()>, paused: bool, importing: bool, materials_held: bool, unpublished: bool,
    publication: impl FnOnce() -> std::io::Result<Option<BlockHash>>,
    checkpoint: impl FnOnce() -> std::io::Result<()>,
) -> Gc2SyncPhaseV1 {
    use kaspa_consensus_core::errors::consensus::HistoryReadV1 as H;
    let status = |phase, resume, history, reason| Gc2SyncPhaseV1 { phase, resume, history, reason };
    if let Err(error) = clock {
        return status("checkpointHold", "independentlyAdoptFreshCheckpoint", None, Some(error.to_string()));
    }
    if paused {
        return status("storageHold", "restoreStorageHeadroom", Some(H::Storage), Some("storage writer paused".into()));
    }
    if importing {
        return status("importing", "resumeSamePruningPoint", None, None);
    }
    // Both recovery modes validate the captured publication first. Only a
    // valid publication has a selected tip against which to open a pinned
    // checkpoint. The caller rejects any change to the observation below.
    let check = publication().and_then(|tip| {
        if tip.is_some() { checkpoint()?; }
        Ok(tip)
    });
    match check {
        Err(error) => {
            let kind = VirtualStateProcessor::history_read_kind_v1(&error);
            let (phase, resume) = match kind {
                H::Memory => ("memoryHold", "restoreMemoryHeadroom"),
                H::Storage => ("storageHold", "restoreStorageHeadroom"),
                H::InvalidData => ("invalidDataHold", "inspectRejectedSelectedHistory"),
                _ => ("historyHold", "restoreAuthenticatedSelectedHistory"),
            };
            status(phase, resume, Some(kind), Some(error.to_string()))
        }
        Ok(_) if materials_held => status("materialHold", "recheckSelectedCourtSources", None,
            Some("selected Court sources require verification or retrieval".into())),
        Ok(_) if unpublished => status("publicationHold", "awaitVerifiedCreditPublication", None,
            Some("GC2 observations await virtual publication".into())),
        Ok(None) => status("beforePublication", "replayFromAuditedPredecessor", None, None),
        Ok(Some(_)) => status("published", "none", None, None),
    }
}

/// Publication and safety are separate. A retained sidecar can be useful
/// for rollback or repair even if the selected Court has suspended finality.
fn gc2_reportable_heads(
    fault: Option<bool>, secure: BlockHash, confirmed: Option<BlockHash>,
) -> (Option<BlockHash>, Option<BlockHash>) {
    match (fault, confirmed) {
        (Some(false), Some(block)) => (Some(secure), Some(block)),
        _ => (None, None),
    }
}

#[cfg(test)]
#[test]
fn gc2_sync_never_reports_a_faulted_or_unopened_prefix_as_safe() {
    let secure = BlockHash::from_u64_word(2);
    let confirmed = BlockHash::from_u64_word(1);
    for fault in [None, Some(true)] {
        assert_eq!(gc2_reportable_heads(fault, secure, Some(confirmed)), (None, None));
    }
    assert_eq!(gc2_reportable_heads(Some(false), secure, None), (None, None));
    assert_eq!(gc2_reportable_heads(Some(false), secure, Some(confirmed)), (Some(secure), Some(confirmed)));
}

fn gc2_sync_observation_guard_v1(
    version: u64, observed: u64, unchanged: impl FnOnce() -> std::io::Result<bool>,
) -> std::io::Result<()> {
    use kaspa_consensus_core::errors::consensus::HistoryReadV1;
    if version != observed || !unchanged()? {
        return Err(ConsensusError::History(HistoryReadV1::GenerationChanged,
            "GC2 sync generation changed during observation".into()).into_history_io_v1());
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn reopened_tip_does_not_report_safe_heads_before_credit_reconciliation() {
    let tip = BlockHash::from_u64_word(10);
    let confirmed = BlockHash::from_u64_word(7);
    for held in [true, false] {
        let status = gc2_sync_phase_v1(Ok(()), false, false, false, held, || Ok(Some(tip)), || Ok(()));
        assert_eq!(status.phase, if held { "publicationHold" } else { "published" });
        let fault = (status.phase == "published").then_some(false);
        let heads = gc2_reportable_heads(fault, tip, Some(confirmed));
        assert_eq!(heads, if held { (None, None) } else { (Some(tip), Some(confirmed)) });
    }
}

#[cfg(test)]
#[test]
fn gc2_sync_sidecar_obeys_activation_and_import_before_checkpoint_mode() {
    use crate::model::stores::gc2_bootstrap::recovery::checked_publication;
    use kaspa_consensus_core::errors::consensus::HistoryReadV1 as H;
    use std::io::ErrorKind;
    let cut = 40u64;
    let tip = BlockHash::from_u64_word(23);
    for pinned in [false, true] {
        let observe = |daa: u64, importing: bool, sidecar: Option<BlockHash>, on_branch: bool| {
            gc2_sync_phase_v1(Ok(()), false, importing, false, false,
                || checked_publication((daa >= cut).then_some(tip), sidecar, |expected, row| {
                    assert!(!importing);
                    if expected != row { return Err(ErrorKind::InvalidData.into()); }
                    Ok(row)
                }),
                || {
                    // predecessorReplay checks only freshness, pinnedGeneration
                    // also requires a published tip on the adopted branch.
                    if pinned && (sidecar.is_none() || !on_branch) { return Err(ErrorKind::WouldBlock.into()); }
                    Ok(())
                })
        };
        let before = observe(cut - 1, false, None, true);
        assert_eq!((before.phase, before.history), ("beforePublication", None));
        assert_eq!(observe(cut - 1, false, Some(tip), true).phase, "invalidDataHold");
        for daa in [cut, cut + 1] {
            for row in [None, Some(tip)] {
                let loading = observe(daa, true, row, true);
                assert_eq!((loading.phase, loading.history), ("importing", None));
            }
            let absent = observe(daa, false, None, true);
            assert_eq!((absent.phase, absent.resume), ("invalidDataHold", "inspectRejectedSelectedHistory"));
            assert_eq!(absent.history, Some(H::InvalidData));
            assert!(absent.reason.as_deref().unwrap().contains("sidecar"));
            assert_eq!(observe(daa, false, Some(BlockHash::default()), true).history, Some(H::InvalidData));
            let valid = observe(daa, false, Some(tip), true);
            assert_eq!((valid.phase, valid.history, valid.reason), ("published", None, None));
            assert_eq!(observe(daa, false, Some(tip), false).phase, if pinned { "historyHold" } else { "published" });
        }
    }
}

#[cfg(test)]
#[test]
fn gc2_sync_rejects_mixed_publication_and_import_generations_even_at_the_same_tip() {
    use kaspa_consensus_core::errors::consensus::HistoryReadV1 as H;
    assert!(gc2_sync_observation_guard_v1(9, 9, || Ok(true)).is_ok());
    for (observed, unchanged) in [(10, true), (9, false), (10, false)] {
        let err = gc2_sync_observation_guard_v1(9, observed, || { assert_eq!(observed, 9); Ok(unchanged) }).unwrap_err();
        assert_eq!(VirtualStateProcessor::history_read_kind_v1(&err), H::GenerationChanged);
    }
    let held = |clock, paused| gc2_sync_phase_v1(clock, paused, false, false, false,
        || panic!("held view must not be classified as corrupt"), || panic!("unexpected branch lookup"));
    assert_eq!(held(Err(std::io::ErrorKind::WouldBlock.into()), false).phase, "checkpointHold");
    assert_eq!(held(Ok(()), true).phase, "storageHold");
}

impl Consensus {
    /// A legacy receipt predates the outpoint index. Resolve its authenticated body without changing historical state.
    fn historical_moe3_funding(
        &self, claim: BlockHash, receipt: &kaspa_consensus_core::palw_state_v2::moe3_award::AwardReceipt,
    ) -> std::io::Result<Option<serde_json::Value>> {
        use kaspa_consensus_core::{
            palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
            palw_state_v2::moe3_award::funding_script,
        };
        use std::io::{Error, ErrorKind};
        let body = self.block_transactions_store.get(receipt.block).optional().map_err(reader_store_io_error)?;
        let Some(body) = body else { return Ok(None) };
        let header = self.headers_store.get_header(receipt.block).map_err(reader_store_io_error)?;
        if header.hash != receipt.block || header.hash_merkle_root != calc_hash_merkle_root(body.iter()) {
            return Err(Error::new(ErrorKind::InvalidData, "archived award body differs from its committed header"));
        }
        let reference = Moe2AwardReference::from_transactions(body.iter())
            .map_err(|error| Error::new(ErrorKind::InvalidData, error.reason()))?;
        if reference.claim != claim || reference.reservation != receipt.reservation {
            return Err(Error::new(ErrorKind::InvalidData, "archived award names another claim or reservation"));
        }
        let coinbase = body.first().filter(|tx| tx.is_coinbase())
            .ok_or_else(|| Error::new(ErrorKind::InvalidData, "archived award is missing its coinbase"))?;
        let script = funding_script(self.config.params.genesis.hash, reference);
        let mut matches = coinbase.outputs.iter().enumerate().filter(|(_, out)| out.script_public_key == script && out.value >= receipt.coinbase);
        let (index, output) = matches.next().ok_or_else(|| Error::new(ErrorKind::InvalidData, "archived award funding missing"))?;
        if matches.next().is_some() { return Err(Error::new(ErrorKind::InvalidData, "ambiguous archived award funding")); }
        let source = self.headers_store.get_header(receipt.source).optional().map_err(reader_store_io_error)?;
        Ok(Some(serde_json::json!({
            "transactionId": coinbase.id(), "index": u32::try_from(index).map_err(Error::other)?,
            "outputSompi": output.value.to_string(), "sourceDaa": source.map(|h| h.daa_score.to_string()),
            "sourcePolicy": "original-v1", "attempt": faster_hex::hex_string(&reference.attempt),
        })))
    }

    /// Install the common TB1 chain reader on this consensus instance, including staging IBD instances.
    pub fn install_exec_carrier_source(&self, source: Arc<dyn kaspa_consensus_core::palw_state_v2::exec_carrier::CarrierSource>)
        -> Result<(), &'static str> {
        self.virtual_processor.install_exec_carrier_source(source)
    }

    fn qf1_holder_history_pair(&self, tip: BlockHash, claim: BlockHash, preparation: Option<&[u8]>, evidence: &[u8], payer: Option<BlockHash>)
        -> std::io::Result<Option<[Vec<u8>; 2]>> {
        use kaspa_consensus_core::{palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
            palw_state_v2::Qf1CourtOutcome, palw_tb1::qf1_terminal_carrier::Qf1TerminalCarrier};
        use std::io::{Error, ErrorKind};
        self.read_holder_state(tip, |state, _| {
            let Some((block, _)) = state.qf1_original_receipt(claim) else { return Ok(None) };
            let daa = self.get_virtual_daa_score();
            if daa < state.last_point().ok_or(ErrorKind::WouldBlock)?.daa_score
                || !(if payer.is_some() && state.qf1_split_open(claim) { state.qf1_hard_open_at(claim, daa) } else { state.qf1_filing_open_at(claim, daa) })
                || self.config.params.palw_tb1_panel_policy_at(daa).is_none()
                || state.qf1_court_outcome(claim) == Some(Qf1CourtOutcome::Refuted) { return Ok(None); }
            let origin = self.virtual_processor.qf1_source_block_at(state, block).map_err(Error::other)?;
            let reference = Moe2AwardReference::from_transactions(origin.transactions.iter())
                .map_err(|e| Error::new(ErrorKind::InvalidData, e.reason()))?;
            let close = self.virtual_processor.qf1_source_block_at(state, reference.close).map_err(Error::other)?;
            let params = &self.config.params;
            let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                params.net.to_string().as_bytes(), Some(params.genesis.hash));
            let packet = (match preparation {
                None => Qf1TerminalCarrier::checked_evaluation_filing_native_v1(
                    network.as_bytes(), state, claim, &origin, &close, evidence, params, daa,
                ),
                Some([]) => Qf1TerminalCarrier::prepared_history_filing_for_native_v1(
                    network.as_bytes(), state, claim, &origin, &close, evidence, params, daa, payer,
                ),
                Some(preparation) => Qf1TerminalCarrier::next_history_step_native_v1(
                    network.as_bytes(), state, claim, &origin, &close, preparation, evidence, params, daa,
                ),
            })
                .map_err(|error| match error {
                    kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Decode(why) => Error::new(ErrorKind::InvalidData, why),
                    kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Resource(why) => Error::new(ErrorKind::WouldBlock, why.to_string()),
                })?;
            if self.get_virtual_daa_score() != daa { return Err(ErrorKind::WouldBlock.into()); }
            Ok(packet)
        })
    }

    /// A fresh signature is useful only while the real candidate and its selected parent
    /// remain unchanged throughout the read. The generation also catches away-and-back changes.
    fn with_gc2_candidate_clock<T>(&self, tip: BlockHash,
        read: impl FnOnce(u64, u64) -> std::io::Result<T>) -> std::io::Result<T> {
        // The signed state belongs to the ledger tip. Under GC2 this can be
        // a different virtual parent than GHOSTDAG's structural selection.
        // Keep the actual candidate scores and ledger in one publication.
        let (generation, parent, before) = self.checked_sink_generation_v1().map_err(std::io::Error::other)?;
        if parent != tip { return Err(std::io::ErrorKind::WouldBlock.into()); }
        let result = read(before.ghostdag_data.blue_score, before.daa_score);
        if self.lkg_virtual_state.load_versioned().0 != generation { return Err(std::io::ErrorKind::WouldBlock.into()); }
        result
    }

    fn read_holder_state<T>(
        &self, tip: BlockHash, read: impl FnOnce(&kaspa_consensus_core::palw_state_v2::PalwChainStateV2, usize) -> std::io::Result<T>,
    ) -> std::io::Result<T> {
        use kaspa_consensus_core::palw_mode_v2::PalwConsensusMode;
        use std::io::{Error, ErrorKind};
        let PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode else {
            return Err(Error::new(ErrorKind::Unsupported, "TB1 requires PALW ConsensusV2"));
        };
        let pending = || Error::new(ErrorKind::WouldBlock, "TB1 selected ledger unavailable at requested tip");
        let (at, state) = self.virtual_processor.palw_v2_reader_state(&bundle.state).map_err(reader_store_io_error)?.ok_or_else(pending)?;
        if at != tip || self.get_sink() != tip {
            return Err(pending());
        }
        let round = read(&state, self.config.params.max_block_mass as usize);
        if self.get_sink() != tip {
            return Err(pending());
        }
        round
    }

    fn read_model_metadata<T>(
        &self, parent: BlockHash, model: BlockHash, anchor: BlockHash,
        read: impl FnOnce(Option<kaspa_consensus_core::palw_tb1::mad2_admission::metadata::Scope>, u64) -> std::io::Result<T>,
    ) -> std::io::Result<T> {
        use kaspa_consensus_core::palw_tb1::mad2_admission::metadata::Scope;
        use std::io::{Error, ErrorKind};
        let pending = || Error::new(ErrorKind::WouldBlock, "metadata selected state unavailable");
        let epoch = || {
            let (status, stable) = self.pruning_import_status().map_err(Error::other)?;
            if !stable || status.active.is_some() || status.utxos_started || status.utxos_imported
                || !self.is_pruning_point_anticone_fully_synced() {
                return Err(pending());
            }
            Ok(status.epoch)
        };
        let before = epoch()?;
        let result = self.read_holder_state(parent, |state, _| {
            let point = state.last_point().filter(|p| p.block == parent).ok_or_else(pending)?;
            let header = self.get_header(anchor).map_err(Error::other)?;
            let precedes = |a, b| -> std::io::Result<bool> {
                if a == b { return Ok(true); }
                self.is_chain_ancestor_of(a, b).map_err(Error::other)
            };
            if header.hash != anchor || !precedes(anchor, parent)? {
                return Err(Error::new(ErrorKind::InvalidData, "metadata anchor outside selected chain"));
            }
            let selected = Scope::at_anchor(state, &self.config.params, model, anchor, header.daa_score)?;
            if let Some(scope) = &selected {
                for block in [Some(scope.authority), scope.decision_block].into_iter().flatten() {
                    if !precedes(block, anchor)? {
                        return Err(Error::new(ErrorKind::InvalidData, "metadata anchor predates selected assignment"));
                    }
                }
            }
            read(selected, point.daa_score)
        })?;
        if epoch()? != before || self.get_sink() != parent { return Err(pending()); }
        Ok(result)
    }

    fn read_funded_tb1_state<T>(&self, tip: BlockHash, read: impl FnOnce(
        &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        &mut dyn FnMut(&kaspa_consensus_core::tx::TransactionOutpoint) -> Option<u64>,
    ) -> std::io::Result<T>) -> std::io::Result<T> {
        use crate::model::stores::virtual_state::VirtualStateStoreReader;
        use std::io::{Error, ErrorKind};
        let installed = self.config.params.isolated_gc2_profile();
        let generation = installed.map(|_| self.lkg_virtual_state.load_versioned().0);
        let result = self.read_holder_state(tip, |state, _| {
            let stores = self.virtual_stores.read();
            let current = stores.state.get().map_err(reader_store_io_error)?;
            if state.last_point().is_none_or(|point| point.block != tip) {
                return Err(Error::new(ErrorKind::WouldBlock, "selected TB1 native funding view changed"));
            }
            stores.state.checked_funding_parent(&current, installed, tip, || {
                self.virtual_processor.palw_committed_root_v1(state)
            }).map_err(reader_store_io_error)?;
            let mut funding_error = None;
            let result = read(state, &mut |outpoint| match stores.selected_parent_amount(&current, outpoint) {
                Ok(amount) => amount,
                Err(error) => { funding_error = Some(reader_store_io_error(error)); None }
            });
            if let Some(error) = funding_error { return Err(error); }
            result
        });
        if generation.is_some_and(|before| before != self.lkg_virtual_state.load_versioned().0) {
            return Err(Error::new(ErrorKind::WouldBlock, "GC2 funding publication changed during the read"));
        }
        result
    }

    pub fn new(
        db: Arc<DB>,
        config: Arc<Config>,
        pruning_lock: SessionLock,
        notification_root: Arc<ConsensusNotificationRoot>,
        counters: Arc<ProcessingCounters>,
        tx_script_cache_counters: Arc<TxScriptCacheCounters>,
        creation_timestamp: u64,
        mining_rules: Arc<MiningRules>,
    ) -> Result<Self, kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1> {
        Self::new_with_recovery(db, config, pruning_lock, notification_root, counters, tx_script_cache_counters,
            creation_timestamp, mining_rules, None)
    }

    fn new_with_recovery(
        db: Arc<DB>,
        config: Arc<Config>,
        pruning_lock: SessionLock,
        notification_root: Arc<ConsensusNotificationRoot>,
        counters: Arc<ProcessingCounters>,
        tx_script_cache_counters: Arc<TxScriptCacheCounters>,
        creation_timestamp: u64,
        mining_rules: Arc<MiningRules>,
        mut progress: Option<&mut crate::model::stores::gc2_bootstrap::recovery::progress::Recorder<'_>>,
    ) -> Result<Self, kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1> {
        let params = &config.params;
        // Library callers can construct or modify Config without going through
        // ConfigBuilder. Fail before restoring storage or starting processors.
        let invalid_pq = |why: &str| {
            kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>("T12 PQ startup", why)
        };
        let mainnet_falcon = kaspa_consensus_core::config::params::pq_fence::mainnet::checked(params).map_err(invalid_pq)?.is_some();
        if params.t12_pq_rules.is_none()
            && params.evm_pq_launch.is_some_and(|p| p.falcon.is_some())
            && kaspa_consensus_core::pq_accounts::fresh_falcon_profile(params).is_none()
        {
            return Err(invalid_pq("unapproved fresh Falcon profile"));
        }
        let paid_falcon = params.is_paid_devnet() && params.evm_pq_launch.is_some_and(|p| p.falcon.is_some());
        if paid_falcon && !cfg!(feature = "evm") {
            return Err(invalid_pq("paid Falcon requires the selected EVM vacancy view and executor"));
        }
        if mainnet_falcon && !cfg!(feature = "evm") {
            return Err(invalid_pq("Mainnet Falcon requires the EVM executor"));
        }
        if params.native_pq_v1.is_some() && !cfg!(feature = "evm") {
            return Err(invalid_pq("native PQ enrollment requires the selected EVM vacancy view"));
        }
        if kaspa_consensus_core::config::params::pq_fence::checked_t12_fence(params).map_err(invalid_pq)?.is_some()
            || params.native_pq_v1.is_some()
            || mainnet_falcon
            || paid_falcon
        {
            params.validate_palw_v2().map_err(|why| invalid_pq(&why.to_string()))?;
        }
        let perf_params = &config.perf;
        let is_consensus_exiting: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));

        //
        // Storage layer
        //

        let active_reopen = progress.is_some() && !config.process_genesis;
        let pinned = crate::model::stores::gc2_bootstrap::recovery::using_pinned_generation(params);
        let startup_failure = |e: std::io::Error| {
            kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                "consensus generation startup", &e.to_string())
        };
        // Run before ConsensusStorage initializes reachability or relations.
        // Do not let an old owner with a missing pruning row enter genesis init.
        let read_anchor = || -> std::io::Result<bool> {
            use crate::model::stores::{
                gc2_bootstrap::recovery::availability::completed, past_pruning_points::DbPastPruningPointsStore,
                pruning::DbPruningStore, palw_state_v2::DbPalwStateV2Store,
            };
            use kaspa_database::prelude::CachePolicy;
            storage::check_palw_layout_before_open(&db).map_err(completed)?;
            let past = DbPastPruningPointsStore::new(db.clone(), CachePolicy::Empty);
            let history = startup_history_v1(past.get(0), config.genesis.hash, active_reopen)?;
            let point = DbPruningStore::new(db.clone()).pruning_point().optional().map_err(completed)?;
            if history != point.is_some() {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "partial pruning anchor in consensus generation"));
            }
            if history && matches!(config.params.palw_consensus_mode, kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(_))
                && DbPalwStateV2Store::new(db.clone(), CachePolicy::Empty).tip_key().map_err(completed)?.is_none() {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "stored ConsensusV2 history lost its native tip"));
            }
            Ok(history)
        };
        let db_has_history = match progress.as_deref_mut() {
            Some(progress) if pinned => progress.retry(|_| read_anchor()),
            _ => read_anchor(),
        }.map_err(startup_failure)?;

        let storage = ConsensusStorage::new(db.clone(), config.clone());

        //
        // Services and managers
        //

        let services = ConsensusServices::new(
            db.clone(),
            storage.clone(),
            config.clone(),
            tx_script_cache_counters,
            is_consensus_exiting.clone(),
        );

        //
        // Processor channels
        //

        let (sender, receiver): (CrossbeamSender<BlockProcessingMessage>, CrossbeamReceiver<BlockProcessingMessage>) =
            unbounded_crossbeam();
        let (body_sender, body_receiver): (CrossbeamSender<BlockProcessingMessage>, CrossbeamReceiver<BlockProcessingMessage>) =
            unbounded_crossbeam();
        let (virtual_sender, virtual_receiver): (
            CrossbeamSender<VirtualStateProcessingMessage>,
            CrossbeamReceiver<VirtualStateProcessingMessage>,
        ) = unbounded_crossbeam();
        let (pruning_sender, pruning_receiver): (
            CrossbeamSender<PruningProcessingMessage>,
            CrossbeamReceiver<PruningProcessingMessage>,
        ) = bounded_crossbeam(2);

        //
        // Thread-pools
        //

        // Pool for header and body processors
        let mut pool_builder = rayon::ThreadPoolBuilder::new()
            .num_threads(perf_params.block_processors_num_threads)
            .thread_name(|i| format!("block-pool-{i}"));
        if kaspa_utils::shutdown_trace::enabled() {
            // Never capture an Arc here. An exit callback must not keep the DB alive.
            let id = db.shutdown_trace_id();
            pool_builder = pool_builder.exit_handler(move |i| {
                kaspa_utils::shutdown_trace::record(format_args!("event=block_pool_exit_hook db={id} index={i}"));
            });
        }
        let block_processors_pool = Arc::new(pool_builder.build().unwrap());
        // We need a dedicated thread-pool for the virtual processor to avoid possible deadlocks probably caused by the
        // combined usage of `par_iter` (in virtual processor) and `rayon::spawn` (in header/body processors).
        // See for instance https://github.com/rayon-rs/rayon/issues/690
        let virtual_pool = Arc::new(
            rayon::ThreadPoolBuilder::new()
                .num_threads(perf_params.virtual_processor_num_threads)
                .thread_name(|i| format!("virtual-pool-{i}"))
                .build()
                .unwrap(),
        );

        //
        // Pipeline processors
        //

        let header_processor = Arc::new(HeaderProcessor::new(
            receiver,
            body_sender,
            block_processors_pool.clone(),
            params,
            db.clone(),
            &storage,
            &services,
            pruning_lock.clone(),
            counters.clone(),
        ));

        let body_processor = Arc::new(BlockBodyProcessor::new(
            body_receiver,
            virtual_sender.clone(),
            block_processors_pool,
            params,
            db.clone(),
            &storage,
            &services,
            pruning_lock.clone(),
            notification_root.clone(),
            counters.clone(),
        ));

        let virtual_processor = Arc::new(VirtualStateProcessor::new(
            virtual_receiver,
            virtual_sender,
            is_consensus_exiting.clone(),
            pruning_sender,
            pruning_receiver.clone(),
            virtual_pool,
            params,
            config.is_archival,
            db.clone(),
            &storage,
            &services,
            pruning_lock.clone(),
            notification_root.clone(),
            counters.clone(),
            mining_rules,
            config.evm_history_mode,                // §12: gate the archive diff/checkpoint writer
            config.evm_shadow_state_backend,        // C-01 S4: node-local shadow dual-write + differential
            config.evm_flat_authoritative,          // C-01 S9: flat-authoritative executor seed
            config.evm_retire_206,                  // C-01 S9b: stop persisting the per-block 206 snapshot
            config.evm_bridge_finality_effective(), // ADR-0109 Decision 2: Label (default) or Pause
        ));

        let pruning_processor = Arc::new(PruningProcessor::new(
            pruning_receiver,
            db.clone(),
            &storage,
            &services,
            // kaspa-pq ADR-0022: the pruning processor captures the overlay snapshot as-of the
            // advancing pruning point (before deleting below-pp rows) via the SAME compute path
            // the virtual processor validates with, so a served snapshot matches a verifier's c==v.
            virtual_processor.clone(),
            pruning_lock.clone(),
            config.clone(),
            is_consensus_exiting.clone(),
        ));

        // Ensure the relations stores are initialized
        if config.params.palw_tb1_carriage.is_some() {
            header_processor.attach_control_reader(&virtual_processor);
        }
        header_processor.init();
        // Ensure that some pruning point is registered
        virtual_processor.init();

        // Ensure that genesis was processed
        if config.process_genesis {
            header_processor.process_genesis();
            body_processor.process_genesis();
            virtual_processor.process_genesis()?;
        }

        // **A ConsensusV2 node with no PALW state must not run** (launch blockers §1).
        //
        // `PalwChainStateV2` is written only by `process_genesis`. Absent state was read as "no
        // policy", and every PALW authority then failed OPEN: `palw_state_root` unchecked, no
        // transition applied, tips ordered by blue work alone, any pruning point allowed, the
        // deep-reorg comparator skipped, any staged chain accepted at IBD. It does not fork — it is
        // strictly MORE permissive — so nothing warned anyone, and such a node would follow the
        // blue-work-heaviest chain that the frontier-first ordering exists to refuse.
        //
        // Four ways to get there, and only the first is exotic: joining by pruned IBD; starting on
        // a datadir that predates the bundle (bundle-free and bundled testnet-12 share a genesis,
        // so the re-genesis guard above cannot see the difference); a schema-version bump, which
        // the layout preflight now refuses before the old tip can be erased; and the
        // staging consensus, built with `.skip_adding_genesis()`.
        //
        // Refusing is not the whole fix — a node that CANNOT install the state still cannot join,
        // which is what the pruning-point import is for — but it converts a silent consensus
        // divergence into a startup message, and that is the half that must never be missing.
        //
        // **It must cover the node that did NOT process genesis**, because that is exactly where
        // the danger is: the pruned join and the pre-bundle datadir never process genesis, which is
        // WHY they have no state. Gating on `process_genesis` alone would have excluded them.
        //
        // The one legitimate stateless case is a STAGING consensus — built with
        // `.skip_adding_genesis()` on a fresh database, holding nothing until it is promoted. It is
        // told apart by its database, not by a flag: staging has no history, while a node resuming
        // its own chain has `past_pruning_points[0]`. So the guard runs when this consensus either
        // installed genesis itself or is resuming a real history — and `db_has_history` is read
        // above `init`, because `init` would otherwise hand staging the very row that distinguishes
        // it. A staging consensus never survives a restart (`delete_inactive_consensus_entries`
        // drops the entry at startup), so "fresh" and "staging" are the same database twice over.
        if (config.process_genesis || db_has_history)
            && matches!(config.params.palw_consensus_mode, kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(_))
        {
            let read_tip = || -> std::io::Result<()> {
                storage.palw_state_v2_store.read().tip_key().map_err(reader_store_io_error)?
                    .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData,
                        "ConsensusV2 generation has no authenticated PALW tip"))?;
                Ok(())
            };
            match progress.as_deref_mut() {
                Some(progress) if pinned => progress.retry(|_| read_tip()),
                _ => read_tip(),
            }.map_err(startup_failure)?;
        }

        let this = Self {
            db,
            block_sender: sender,
            header_processor,
            body_processor,
            virtual_processor,
            pruning_processor,
            storage,
            services,
            pruning_lock,
            notification_root,
            reorg_material: Default::default(),
            service_drain: Default::default(),
            material_gate: Default::default(),
            counters,
            config,
            creation_timestamp,
            is_consensus_exiting,
            processors_started: AtomicBool::new(false),
            db_has_history,
        };

        // Run database upgrades if any
        match progress.as_deref_mut() {
            Some(recorder) if pinned => recorder.retry(|_| this.upgrade_pruning_metadata()),
            _ => this.upgrade_pruning_metadata(),
        }.map_err(startup_failure)?;
        this.run_database_upgrades();
        if db_has_history {
            let check = || this.virtual_processor.validate_maturity_cold_start_v1();
            let result = match progress {
                Some(progress) if pinned =>
                    progress.retry(|_| check()),
                _ => check(),
            };
            result.map_err(|e| kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                "maturity cold restore", &e.to_string()))?;
        }
        // Epoch zero is a real import epoch. Check even a newly installed
        // genesis. Empty staging must instead wait for a stable import.
        if db_has_history || this.config.process_genesis {
            this.check_cold_materials();
        }

        Ok(this)
    }

    /// A procedure for calling database upgrades which are self-contained (i.e., do not require knowing the DB version)
    fn run_database_upgrades(&self) {
        // C-01 S9b-prune: one-shot bulk reclamation of the legacy 206 snapshot store (opt-in, gated).
        self.evm_legacy_206_bulk_prune();
        // F2c (t10 recovery): one-shot backfill of the pruning-point EVM anchor (opt-in, verified).
        self.evm_materialize_pp_anchor_one_shot();
    }

    /// F2c (t10 recovery): ONE-SHOT backfill of the pruning point's EVM state anchor, run at startup
    /// when `--evm-materialize-pp-anchor` is set. For a retired-206 node whose datadir predates the
    /// pruning processor's pp-anchor step: its sub-pp §12 rows are pruned, its flat head is far past
    /// the pp, so `pruning_point_evm_state` has no serve path and every peer's pruned IBD dies at the
    /// EVM snapshot stage (the testnet-10 wedge). The §12 diffs for the whole retained window
    /// (pp..head) are still present on a `recent` node and carry `before` views, so the pp state is
    /// recomputed by REVERSE-replaying them from the (root-verified) flat head down to the pp. The
    /// result is verified against the pp's COMMITTED `state_root` before anything is persisted — a
    /// mismatch aborts with nothing written, so a rehearsal on a datadir copy and the production run
    /// enforce the same gate. Idempotent: an existing anchor short-circuits.
    fn evm_materialize_pp_anchor_one_shot(&self) {
        if !self.config.evm_materialize_pp_anchor {
            return;
        }
        #[cfg(not(feature = "evm"))]
        {
            warn!(
                "[F2c] --evm-materialize-pp-anchor requires a kaspad built with --features evm; skipping (no EVM state on this build)."
            );
        }
        #[cfg(feature = "evm")]
        {
            use crate::model::stores::evm::{
                EvmCodeStoreReader, EvmHeaderStoreReader, EvmStateCheckpointStoreReader, EvmStateDiffStoreReader, EvmStateStoreReader,
            };

            let pp = match self.pruning_point_store.read().pruning_point() {
                Ok(pp) => pp,
                Err(e) => {
                    warn!("[F2c] cannot read the pruning point ({e}); skipping the anchor backfill this startup.");
                    return;
                }
            };
            let pp_header = match self.storage.evm_header_store.get(pp) {
                Ok(h) => h,
                Err(_) => {
                    info!("[F2c] pruning point {pp} has no committed EVM header (pre-activation chain segment); nothing to anchor.");
                    return;
                }
            };
            if self.storage.evm_state_checkpoint_store.get(pp).ok().flatten().is_some() || self.storage.evm_state_store.get(pp).is_ok()
            {
                info!("[F2c] pruning point {pp} already has a state anchor (checkpoint or 206 row); nothing to do.");
                return;
            }
            // The start of the reverse replay is the flat head — verify it is FAITHFUL
            // (its on-disk rows keccak-MPT-hash to the committed head root) before
            // trusting a single reverse step, mirroring the S9b-prune gold standard.
            let flat_ptr = match self.storage.evm_latest_state_ptr_store.read().get() {
                Ok(Some(p)) => p,
                Ok(None) => {
                    warn!(
                        "[F2c] the flat state pointer is absent — no start state to reverse-replay from. Aborting (nothing written)."
                    );
                    return;
                }
                Err(e) => {
                    warn!("[F2c] flat state pointer read failed ({e}); aborting (nothing written).");
                    return;
                }
            };
            let start_snapshot = match crate::processes::evm::materialize_snapshot(
                &self.storage.evm_flat_account_store,
                &self.storage.evm_code_store,
            ) {
                Ok(s) => s,
                Err(e) => {
                    warn!("[F2c] flat materialization failed ({e}); aborting (nothing written).");
                    return;
                }
            };
            let head_committed_root = match self.storage.evm_header_store.get(flat_ptr.canonical_head) {
                Ok(h) => h.state_root,
                Err(e) => {
                    warn!(
                        "[F2c] cannot read the committed EVM header of the flat head {} ({e}); aborting (nothing written).",
                        flat_ptr.canonical_head
                    );
                    return;
                }
            };
            let root_of = |snap: &kaspa_consensus_core::evm::EvmStateSnapshot| {
                kaspa_evm::snapshot::seed_cachedb(snap)
                    .map_err(|e| e.to_string())
                    .map(|cdb| kaspa_hashes::EvmH256::from_bytes(kaspa_evm::state::state_root(&cdb).0))
            };
            match root_of(&start_snapshot) {
                Ok(r) if r == head_committed_root => {}
                Ok(r) => {
                    warn!(
                        "[F2c] the flat head {} is NOT faithful (rows hash to {r:?}, committed {head_committed_root:?}); \
                         refusing to reverse-replay from a wrong start. Aborting (nothing written).",
                        flat_ptr.canonical_head
                    );
                    return;
                }
                Err(e) => {
                    warn!("[F2c] could not hash the flat head state ({e}); aborting (nothing written).");
                    return;
                }
            }
            info!(
                "[F2c] reverse-replaying §12 diffs from the flat head {} down to the pruning point {pp} — this walks the whole retained window once and may take a while...",
                flat_ptr.canonical_head
            );
            let snapshot = if flat_ptr.canonical_head == pp {
                start_snapshot
            } else {
                match crate::processes::evm::reverse_replay_to_block(
                    start_snapshot,
                    flat_ptr.canonical_head,
                    pp,
                    |b| self.storage.evm_state_diff_store.get(b),
                    |h| self.storage.evm_code_store.get(*h).ok().flatten(),
                    |steps| {
                        if steps % 100_000 == 0 {
                            info!("[F2c] reverse replay progress: {steps} diffs applied");
                        }
                    },
                ) {
                    Ok(s) => s,
                    Err(e) => {
                        warn!("[F2c] reverse replay failed: {e}. Aborting (nothing written).");
                        return;
                    }
                }
            };
            // The gate the whole feature hangs on: the recomputed pp state MUST hash
            // to the pp's committed state_root, or nothing is persisted.
            match root_of(&snapshot) {
                Ok(r) if r == pp_header.state_root => {}
                Ok(r) => {
                    warn!(
                        "[F2c] the reverse-replayed pruning-point state hashes to {r:?} but the committed state_root is {:?}; \
                         REFUSING to persist an unverified anchor. Aborting (nothing written).",
                        pp_header.state_root
                    );
                    return;
                }
                Err(e) => {
                    warn!("[F2c] could not hash the reverse-replayed state ({e}); aborting (nothing written).");
                    return;
                }
            }
            let checkpoint =
                kaspa_consensus_core::evm::EvmStateCheckpointV1::build(pp, pp_header.evm_number, pp_header.state_root, &snapshot);
            let mut batch = rocksdb::WriteBatch::default();
            self.storage.evm_state_checkpoint_store.insert_batch(&mut batch, pp, checkpoint).unwrap();
            self.db.write(batch).unwrap();
            info!(
                "[F2c] pruning-point EVM anchor materialized and VERIFIED for {pp} (evm number {}); pruned-IBD serving is restored. \
                 Drop --evm-materialize-pp-anchor on the next restart (a present anchor makes it a no-op).",
                pp_header.evm_number
            );
        }
    }

    /// C-01 (slice S9b-prune): a ONE-SHOT, IRREVERSIBLE bulk reclamation of the legacy per-block 206
    /// EVM state-snapshot store, run at startup when `--evm-prune-legacy-206` is set. The per-block
    /// pruner (`pruning_processor`) already reclaims 206 for blocks as they fall below the pruning
    /// point; this brings forward the reclamation of the rows still above it (and, on archival nodes
    /// that never prune, all of them) rather than waiting for the pruning point to slide.
    ///
    /// SAFETY GATE: refused (warn + no-op) unless `--evm-retire-206` is EFFECTIVE — i.e. paired with
    /// `--evm-flat-authoritative` + `--evm-shadow-state-backend` (the exact condition under which the
    /// virtual processor does not demote retire-206). Under that gate the executor seeds from the
    /// validated flat/reconstruct parent (`validated_flat_parent_seed`) and a present 206 is only a
    /// redundant byte-compare oracle, so deleting every 206 row leaves the seed itself unchanged; the
    /// read paths (`get_evm_state_snapshot_of`, the IBD pruning-point export) already fall back
    /// 206 → flat-materialize → §12-reconstruct. Deleting 206 WITHOUT that gate would remove the
    /// executor's only seed source and HALT the node — hence the refusal. Node-local, consensus-neutral.
    /// After the one run the store is empty, so subsequent startups are a fast no-op.
    fn evm_legacy_206_bulk_prune(&self) {
        if !self.config.evm_prune_legacy_206 {
            return;
        }
        // Same prerequisite chain the virtual processor uses to keep `evm_retire_206` effective.
        let retire_effective =
            self.config.evm_retire_206 && self.config.evm_flat_authoritative && self.config.evm_shadow_state_backend;
        if !retire_effective {
            warn!(
                "[C-01 S9b-prune] --evm-prune-legacy-206 is set but --evm-retire-206 is not effective \
                 (it also needs --evm-flat-authoritative + --evm-shadow-state-backend). The 206 store may \
                 still be the executor seed source, so refusing the IRREVERSIBLE bulk delete. No data was touched."
            );
            return;
        }
        #[cfg(not(feature = "evm"))]
        {
            warn!(
                "[C-01 S9b-prune] --evm-prune-legacy-206 requires a kaspad built with --features evm; skipping (no EVM state on this build)."
            );
        }
        #[cfg(feature = "evm")]
        {
            use crate::model::stores::evm::{EvmCanonicalHeadsStoreReader, EvmHeaderStoreReader};

            let store = &self.storage.evm_state_store;
            // Nothing to do if the store is already empty (the steady state after the one-shot run, or a
            // node that only ever ran retired). Probe before any destructive action.
            match store.has_any() {
                Ok(false) => {
                    info!("[C-01 S9b-prune] no legacy 206 snapshot rows present; nothing to reclaim.");
                    return;
                }
                Ok(true) => {}
                Err(e) => {
                    warn!("[C-01 S9b-prune] could not probe the legacy 206 store ({e}); skipping the bulk reclamation this startup.");
                    return;
                }
            }

            // History-mode refusal: `head` keeps no §12 state history (no diff/checkpoint), so a node
            // there cannot reconstruct a non-head parent. Under effective retire-206 such a reorg already
            // HALTs (no 206 fallback), and keeping the legacy 206 rows is the ONLY way to roll retire-206
            // back to a working 206 seed. Deleting them on a `head` node removes that last recovery — refuse.
            if !self.config.evm_history_mode.writes_state_history() {
                warn!(
                    "[C-01 S9b-prune] --evm-history-mode=head keeps no §12 state history, so the legacy 206 rows are the only \
                     remaining way to recover the executor seed if retire-206 must be rolled back. Refusing the IRREVERSIBLE \
                     bulk delete on a head-mode node; switch to --evm-history-mode=recent/archive to prune 206. 206 left in place."
                );
                return;
            }

            // CRITICAL pre-flight: removing 206 removes the recovery net. Under EFFECTIVE retire-206 an
            // unavailable flat parent seed HALTs the node (it does NOT fall back to 206), so deleting 206
            // before the flat backend is genuinely current + faithful would brick the node IRREVERSIBLY.
            // Verify, from reliably-persisted stores only (NOT the lkg virtual-state cache, which is
            // `default()` until the worker runs), that the flat store materializes the canonical EVM head
            // and — the gold-standard check before an irreversible delete — that the on-disk flat ACCOUNT
            // ROWS actually keccak-MPT-hash to that head's committed `state_root` (not merely that the
            // stored pointer claims so). This fails (⇒ refuse) when the flat store was never warmed up
            // (pointer absent), is stale (head mismatch), or is corrupt/incomplete (recomputed root
            // mismatch) — exactly the cases where 206 must be kept as the seed source.
            let flat_ptr = match self.storage.evm_latest_state_ptr_store.read().get() {
                Ok(Some(p)) => p,
                Ok(None) => {
                    warn!(
                        "[C-01 S9b-prune] the flat state pointer is absent — the flat backend was never initialized on this node. Refusing the IRREVERSIBLE 206 delete; 206 stays as the executor seed. Warm up --evm-shadow-state-backend + --evm-flat-authoritative first."
                    );
                    return;
                }
                Err(e) => {
                    warn!(
                        "[C-01 S9b-prune] flat state pointer read failed ({e}); refusing the bulk delete (cannot prove the flat backend is current). 206 left in place."
                    );
                    return;
                }
            };
            let evm_head = match self.storage.evm_heads_store.read().get() {
                Ok(h) => h.latest,
                Err(e) => {
                    warn!(
                        "[C-01 S9b-prune] canonical EVM head read failed ({e}) while 206 rows exist; refusing the bulk delete. 206 left in place."
                    );
                    return;
                }
            };
            if flat_ptr.canonical_head != evm_head {
                warn!(
                    "[C-01 S9b-prune] the flat backend is stale — it materializes block {} but the canonical EVM head is {}. \
                     Refusing the IRREVERSIBLE 206 delete so the seed source is preserved. Run with --evm-shadow-state-backend \
                     + --evm-flat-authoritative until the flat store converges to the head, then restart with --evm-prune-legacy-206.",
                    flat_ptr.canonical_head, evm_head
                );
                return;
            }
            let committed_root = match self.storage.evm_header_store.get(evm_head) {
                Ok(h) => h.state_root,
                Err(e) => {
                    warn!(
                        "[C-01 S9b-prune] could not read the committed EVM header for the canonical head {evm_head} ({e}); refusing the bulk delete (cannot verify the flat backend). 206 left in place."
                    );
                    return;
                }
            };
            // Re-derive the flat state root from the actual on-disk account rows (materialize 234 + code,
            // then keccak-MPT) and require it to equal the committed head root. Catches silent flat-store
            // corruption that a trusted pointer field would miss. O(state) — one-shot, on the startup path.
            let recomputed_root = match crate::processes::evm::materialize_snapshot(
                &self.storage.evm_flat_account_store,
                &self.storage.evm_code_store,
            )
            .map_err(|e| e.to_string())
            .and_then(|snap| kaspa_evm::snapshot::seed_cachedb(&snap).map_err(|e| e.to_string()))
            .map(|cdb| kaspa_hashes::EvmH256::from_bytes(kaspa_evm::state::state_root(&cdb).0))
            {
                Ok(r) => r,
                Err(e) => {
                    warn!(
                        "[C-01 S9b-prune] could not recompute the flat state root ({e}); refusing the bulk delete (cannot verify the flat backend is faithful). 206 left in place."
                    );
                    return;
                }
            };
            if recomputed_root != committed_root {
                warn!(
                    "[C-01 S9b-prune] the flat backend is NOT faithful at the EVM head {evm_head}: its account rows hash to {recomputed_root:?} \
                     but the committed state_root is {committed_root:?}. Refusing the IRREVERSIBLE 206 delete (206 is the last faithful copy). \
                     Restore/re-shadow the flat backend before pruning. 206 left in place."
                );
                return;
            }

            // Verified: the flat store is the authoritative, current, faithful post-state at the EVM head, so
            // every 206 row is now pure redundancy (its only remaining use was a byte-compare oracle).
            warn!(
                "[C-01 S9b-prune] --evm-prune-legacy-206: flat backend verified current at EVM head {evm_head}; IRREVERSIBLY \
                 bulk-deleting the legacy per-block 206 EVM state-snapshot store and compacting the reclaimed range. This may \
                 take a while on a large store; the flat backend remains the authoritative post-state (seed + reads unaffected)."
            );
            match store.bulk_delete_all_and_compact() {
                Ok(()) => info!("[C-01 S9b-prune] legacy 206 snapshot store reclaimed; space returned to the OS after compaction."),
                // A failure here leaves 206 present (delete_range is a single direct write); the node keeps
                // running on the flat seed regardless. Surface it loudly; do not abort startup.
                Err(e) => warn!(
                    "[C-01 S9b-prune] bulk reclamation of the legacy 206 store FAILED: {e}; 206 left in place (harmless — flat backend is authoritative). Retry later."
                ),
            }
        }
    }

    fn upgrade_pruning_metadata(&self) -> std::io::Result<()> {
        use crate::model::stores::{gc2_bootstrap::recovery::availability, pruning_meta::PruningMetaStores};
        // No workers yet. Build each attempt from disk so a refused write
        // cannot leave a speculative retention root or sync flag in service.
        let mut store = self.pruning_point_store.read().clone_with_new_cache();
        let meta = PruningMetaStores::new(self.db.clone(), kaspa_database::prelude::CachePolicy::Empty);
        let mut batch = rocksdb::WriteBatch::default();
        if store.retention_period_root().optional().map_err(availability::completed)?.is_none() {
            let root = if self.config.is_archival { store.retention_checkpoint() } else { store.pruning_point() }
                .map_err(availability::completed)?;
            store.set_retention_period_root(&mut batch, root).map_err(availability::completed)?;
        }
        meta.stage_legacy_defaults(&mut batch).map_err(availability::completed)?;
        if !batch.is_empty() {
            let mut options = rocksdb::WriteOptions::default();
            options.set_sync(true);
            self.db.write_opt(batch, &options).map_err(availability::database)?;
        }
        // Also reconcile a prior ambiguous synchronous write that is now
        // visible and therefore yielded an empty upgrade batch.
        self.db.flush_wal(true).map_err(availability::database)
    }

    pub fn run_processors(&self) -> Vec<JoinHandle<()>> {
        let startup_at = std::time::Instant::now();
        info!("Consensus startup: recovering interrupted pruning before starting block processors; local participation is held");
        // Spawn the asynchronous processors.
        let header_processor = self.header_processor.clone();
        let body_processor = self.body_processor.clone();
        let virtual_processor = self.virtual_processor.clone();
        let pruning_processor = self.pruning_processor.clone();

        // QR startup hardening: complete any interrupted prune BEFORE the virtual processor resolves.
        // Pruning recovery was previously gated behind the pruning worker's first Process message, whose
        // sole producer is resolve_virtual -- but a half-pruned DB (reachability rows deleted while still
        // referenced by finality_point/body_tips/sink) makes resolve_virtual panic first, so recovery could
        // never run (bootstrap deadlock -> crash-loop). Running it here synchronously, before the virtual
        // processor starts, lets the node self-heal. Idempotent (the worker's own check is then a no-op)
        // and consensus-neutral (only changes WHEN the existing recovery runs).
        if !pruning_processor.recover_pruning_workflows_if_needed() {
            info!(
                "Startup pruning recovery deferred (consensus transitional or catching up); the pruning worker will retry on its first message"
            );
        }

        let resume_history = self.db_has_history;
        let handles = vec![
            thread::Builder::new().name("header-processor".to_string()).spawn(move || header_processor.worker()).unwrap(),
            thread::Builder::new().name("body-processor".to_string()).spawn(move || body_processor.worker()).unwrap(),
            thread::Builder::new().name("virtual-processor".to_string()).spawn(move || {
                if resume_history {
                    virtual_processor.resume_stored_bodies();
                }
                virtual_processor.worker();
            }).unwrap(),
            thread::Builder::new().name("pruning-processor".to_string()).spawn(move || pruning_processor.worker()).unwrap(),
        ];
        if kaspa_utils::shutdown_trace::enabled() {
            for handle in &handles {
                kaspa_utils::shutdown_trace::record(format_args!(
                    "event=worker_assigned db={} worker={:?} role={}",
                    self.db.shutdown_trace_id(),
                    handle.thread().id(),
                    handle.thread().name().unwrap_or("unknown")
                ));
            }
        }
        self.processors_started.store(true, Ordering::Release);
        info!("Consensus startup: block processors started after {} s", startup_at.elapsed().as_secs());
        handles
    }

    /// Acquires a consensus session, blocking data-pruning from occurring until released
    pub fn acquire_session(&self) -> SessionReadGuard<'_> {
        self.pruning_lock.blocking_read()
    }

    fn validate_and_insert_block_impl(
        &self,
        task: BlockTask,
    ) -> (
        impl Future<Output = BlockProcessResult<BlockStatus>> + 'static,
        impl Future<Output = BlockProcessResult<BlockStatus>> + 'static,
    ) {
        let (btx, brx): (BlockResultSender, _) = oneshot::channel();
        let (vtx, vrx): (BlockResultSender, _) = oneshot::channel();
        self.block_sender.send(BlockProcessingMessage::Process(task, btx, vtx)).unwrap();
        self.counters.blocks_submitted.fetch_add(1, Ordering::Relaxed);
        (async { brx.await.unwrap() }, async { vrx.await.unwrap() })
    }

    pub fn body_tips(&self) -> BlockHashSet {
        self.body_tips_store.read().get().unwrap().read().clone()
    }

    pub fn block_status(&self, hash: BlockHash) -> BlockStatus {
        self.statuses_store.read().get(hash).unwrap()
    }

    pub fn session_lock(&self) -> SessionLock {
        self.pruning_lock.clone()
    }

    pub fn notification_root(&self) -> Arc<ConsensusNotificationRoot> {
        self.notification_root.clone()
    }

    pub fn processing_counters(&self) -> &Arc<ProcessingCounters> {
        &self.counters
    }

    pub fn signal_exit(&self) {
        crate::model::stores::gc2_bootstrap::VerifiedBootstrapV1::on_processor_exit(&self.virtual_processor, || {
            self.processors_started.store(false, Ordering::Release);
            self.is_consensus_exiting.store(true, Ordering::Release);
        });
        kaspa_utils::shutdown_trace::record(format_args!(
            "event=exit_requested db={} shared_submitted={} queued={}",
            self.db.shutdown_trace_id(),
            self.counters.blocks_submitted.load(Ordering::Relaxed),
            self.block_sender.len()
        ));
        self.block_sender.send(BlockProcessingMessage::Exit).unwrap();
    }

    pub fn shutdown(&self, wait_handles: Vec<JoinHandle<()>>) {
        self.signal_exit();
        // Wait for async consensus processors to exit
        for handle in wait_handles {
            kaspa_utils::shutdown_trace::join(handle, "consensus_shutdown").unwrap();
        }
    }

    /// Validates that a valid block *header* exists for `hash`
    fn validate_block_exists(&self, hash: BlockHash) -> Result<(), ConsensusError> {
        if match self
            .statuses_store
            .read()
            .get(hash)
            .optional()
            .map_err(reader_store_io_error).map_err(VirtualStateProcessor::history_read_error_v1)?
        {
            Some(status) => status.is_valid(),
            None => false,
        } {
            Ok(())
        } else {
            Err(ConsensusError::HeaderNotFound(hash))
        }
    }

    fn estimate_network_hashes_per_second_impl(&self, ghostdag_data: &GhostdagData, window_size: usize) -> ConsensusResult<u64> {
        let window = match self.services.window_manager.block_window(ghostdag_data, WindowType::VaryingWindow(window_size)) {
            Ok(w) => w,
            Err(RuleError::InsufficientDaaWindowSize(s)) => return Err(DifficultyError::InsufficientWindowData(s).into()),
            Err(e) => panic!("unexpected error: {e}"),
        };
        Ok(self.services.window_manager.estimate_network_hashes_per_second(window)?)
    }

    fn pruning_point_compact_headers(&self) -> Vec<(BlockHash, CompactHeaderData)> {
        // PRUNE SAFETY: index is monotonic and past pruning point headers are expected permanently
        let (pruning_point, pruning_index) = self.pruning_point_store.read().pruning_point_and_index().unwrap();
        (0..pruning_index)
            .map(|index| self.past_pruning_points_store.get(index).unwrap())
            .chain(once(pruning_point))
            .map(|hash| (hash, self.headers_store.get_compact_header_data(hash).unwrap()))
            .collect_vec()
    }

    /// See: intrusive_pruning_point_update implementation below for details
    pub fn intrusive_pruning_point_store_writes(
        &self,
        new_pruning_point: BlockHash,
        syncer_sink: BlockHash,
        pruning_points_to_add: VecDeque<BlockHash>,
    ) -> ConsensusResult<()> {
        let previous = self
            .pruning_point_store
            .read()
            .pruning_point()
            .map_err(|e| ConsensusError::GeneralOwned(format!("reading current pruning point: {e}")))?;
        self.commit_intrusive_pruning_point(previous, new_pruning_point, syncer_sink, pruning_points_to_add)
    }

    pub(crate) fn commit_intrusive_pruning_point(
        &self,
        expected_previous: BlockHash,
        new_pruning_point: BlockHash,
        syncer_sink: BlockHash,
        pruning_points_to_add: VecDeque<BlockHash>,
    ) -> ConsensusResult<()> {
        // Resetting virtual, including at the SAME point, invalidates a prior
        // stream's completion. Serialize it with begin and every import mutation.
        let _import_mutation = self.virtual_processor.pruning_import_session_lock.lock();
        // Use the negotiated, stored target under the import mutation guard. A
        // peer's earlier relay header is not authority to reset native state.
        self.virtual_processor.gc2_check_intrusive_import_v1(new_pruning_point)
            .map_err(|error| ConsensusError::GeneralOwned(error.to_string()))?;
        // All fallible traversal/session reads precede writers that stage caches.
        let mut anticone = self.services.dag_traversal_manager.anticone(new_pruning_point, [syncer_sink].into_iter(), None)?;
        anticone.push(new_pruning_point);
        let mut import = self
            .pruning_meta_stores
            .read()
            .import_session()
            .map_err(|e| ConsensusError::GeneralOwned(format!("reading pruning import authority: {e}")))?;
        if import.epoch > 0 {
            import.epoch = import.epoch.checked_add(1).ok_or(ConsensusError::General("pruning import epoch exhausted"))?;
        }
        import.active = None;
        import.utxos_started = false;
        import.utxos_imported = false;
        let mut batch = WriteBatch::default();
        let mut pruning_point_write = self.pruning_point_store.write();
        let (previous, old_pp_index) = pruning_point_write
            .pruning_point_and_index()
            .map_err(|e| ConsensusError::GeneralOwned(format!("reading current pruning point and index: {e}")))?;
        if previous != expected_previous {
            return Err(ConsensusError::UnexpectedPruningPoint);
        }
        let retention_period_root = pruning_point_write
            .retention_period_root()
            .map_err(|e| ConsensusError::GeneralOwned(format!("reading retention period root: {e}")))?;
        let new_pp_index = old_pp_index
            .checked_add(pruning_points_to_add.len() as u64)
            .ok_or(ConsensusError::General("past pruning point index exhausted"))?;
        pruning_point_write.set_batch(&mut batch, new_pruning_point, new_pp_index).unwrap();
        for (i, &past_pp) in pruning_points_to_add.iter().rev().enumerate() {
            self.past_pruning_points_store.insert_batch(&mut batch, old_pp_index + i as u64 + 1, past_pp).unwrap();
        }

        // For archival nodes, keep the retention root in place
        if !self.config.is_archival {
            let adjusted_retention_period_root =
                self.pruning_processor.advance_retention_period_root(retention_period_root, new_pruning_point);
            pruning_point_write.set_retention_period_root(&mut batch, adjusted_retention_period_root).unwrap();
        }

        // Update virtual state based to the new pruning point
        // Updating of the utxoset is done separately as it requires downloading the new utxoset in its entirety.
        let virtual_parents = vec![new_pruning_point];
        let virtual_state = Arc::new(VirtualState {
            parents: virtual_parents.clone(),
            ghostdag_data: self.services.ghostdag_manager.ghostdag(&virtual_parents),
            ..VirtualState::default()
        });
        self.virtual_stores.write().state.set_batch(&mut batch, virtual_state).unwrap();
        // Remove old body tips and insert pruning point as the current tip
        self.body_tips_store.write().delete_all_tips(&mut batch).unwrap();
        self.body_tips_store.write().init_batch(&mut batch, &virtual_parents).unwrap();
        // Update selected_chain
        self.selected_chain_store.write().init_with_pruning_point(&mut batch, new_pruning_point).unwrap();
        // It is important to set this flag to false together with writing the batch, in case the node crashes suddenly before syncing of new utxo starts
        {
            let mut meta = self.pruning_meta_stores.write();
            meta.set_pruning_utxoset_stable_flag(&mut batch, false).unwrap();
            meta.set_import_session(&mut batch, &import).unwrap();
            // Store the currently bodyless anticone for trusted validation.
            meta.set_body_missing_anticone(&mut batch, anticone).unwrap();
        }
        self.virtual_processor.write_pruning_import_barrier(batch);
        drop(pruning_point_write);
        Ok(())
    }

    /// Verify that the new pruning point can be safely imported
    /// and return all new pruning point on path to it that needs to be updated in consensus
    fn get_and_verify_path_to_new_pruning_point(
        &self,
        new_pruning_point: BlockHash,
        syncer_sink: BlockHash,
    ) -> ConsensusResult<(BlockHash, VecDeque<BlockHash>)> {
        // Let B.sp denote the selected parent of a block B, let f be the finality depth, and let p be the pruning depth.
        // The new pruning point P can be "finalized" into consensus if:
        // 1) P satisfies P.blue_score>Nf and selected_parent(P).blue_score<=NF
        // where N is some integer (i.e. it is a valid pruning point based on score)
        let Ok(candidate_ghostdag_data) = self.get_ghostdag_data(new_pruning_point) else {
            return Err(ConsensusError::General(
                "Catchup cannot be continued since the syncer pruning point could not be confirmed to be a valid pruning point",
            ));
        };
        let Ok(selected_parent_ghostdag_data) = self.get_ghostdag_data(candidate_ghostdag_data.selected_parent) else {
            return Err(ConsensusError::General(
                "Catchup cannot be continued since the syncer pruning point could not be confirmed to be a valid pruning point",
            ));
        };
        self.services
            .pruning_point_manager
            .is_pruning_sample(
                candidate_ghostdag_data.blue_score,
                selected_parent_ghostdag_data.blue_score,
                self.config.params.finality_depth(),
            )
            .then_some(())
            .ok_or(ConsensusError::General("the alleged pruning point is not a valid pruning point, aborting catchup attempt"))?;

        // 2) There are sufficient headers built on top of it, specifically,
        // a header is validated whose blue_score is greater than P.B+p:
        let syncer_pp_bscore = self.get_header(new_pruning_point)?.blue_score;
        let syncer_virtual_bscore = self.get_header(syncer_sink)?.blue_score;
        if syncer_virtual_bscore.checked_sub(syncer_pp_bscore).is_none_or(|depth| depth < self.config.pruning_depth()) {
            return Err(ConsensusError::General("declared pruning point is not of sufficient depth"));
        }
        // 3) The syncer pruning point is on the selected chain from that header.
        if !self
            .services
            .reachability_service
            .try_is_chain_ancestor_of(new_pruning_point, syncer_sink)
            .map_err(|e| ConsensusError::GeneralOwned(format!("catchup reachability {new_pruning_point} to {syncer_sink}: {e}")))?
        {
            return Err(ConsensusError::General("new pruning point is not in the past of syncer sink"));
        }
        info!("Setting {new_pruning_point} as the pruning point");
        // 4) The pruning points declared on headers on that path must be consistent with those already known by the node:
        let pruning_point_read = self.pruning_point_store.read();
        let old_pruning_point = pruning_point_read
            .pruning_point()
            .map_err(|e| ConsensusError::GeneralOwned(format!("read current pruning point for catchup: {e}")))?;
        if !self.services.reachability_service.try_is_chain_ancestor_of(old_pruning_point, new_pruning_point).map_err(|e| {
            ConsensusError::GeneralOwned(format!("catchup reachability {old_pruning_point} to {new_pruning_point}: {e}"))
        })? {
            return Err(ConsensusError::General("new pruning point does not extend the current pruning point"));
        }

        // Note that the function below also updates the pruning samples,
        // and implicitly confirms any pruning point pointed at en route to virtual is a pruning sample.
        // it is emphasized that updating pruning samples for individual blocks is not harmful
        // even if the verification ultimately does not succeed.
        let mut pruning_points_to_add =
            self.services.pruning_point_manager.pruning_points_on_path_to_syncer_sink(old_pruning_point, syncer_sink).map_err(
                |e: PruningImportError| {
                    ConsensusError::GeneralOwned(format!("pruning points en route to syncer sink do not form a valid chain: {}", e))
                },
            )?;
        // next we filter the returned list so it contains only the pruning point that must be introduced to consensus

        // Remove the excess pruning points before the old pruning point
        while let Some(past_pp) = pruning_points_to_add.pop_back() {
            if past_pp == old_pruning_point {
                break;
            }
        }
        if pruning_points_to_add.is_empty() {
            return Err(ConsensusError::General("old pruning points is inconsistent with synced headers"));
        }
        // Remove the excess pruning points beyond the new pruning_point
        while let Some(&future_pp) = pruning_points_to_add.front() {
            if future_pp == new_pruning_point {
                break;
            }
            // Here we only pop_front after checking as we want the new pruning_point to stay in the list
            pruning_points_to_add.pop_front();
        }
        if pruning_points_to_add.is_empty() {
            return Err(ConsensusError::General("new pruning point is inconsistent with synced headers"));
        }
        Ok((old_pruning_point, pruning_points_to_add))
    }

    /// kaspa-pq Phase 11 (ADR-0010): the active validator set at `pov_daa_score`,
    /// assembled from the stake-bond store (bonds active per `is_bond_active_at`).
    /// Shared by `get_active_validator_set` and `get_validator_attestation_target`
    /// so both observe an identical active set. `flatten()` drops unreadable entries
    /// defensively — a single corrupt bond must not blank out the set.
    fn dns_active_validator_records(&self, pov_daa_score: u64) -> Vec<ValidatorRecord> {
        let store = self.storage.stake_bonds_store.read();
        store
            .iterator()
            .flatten()
            .filter(|(_, record)| is_bond_active_at(record, pov_daa_score))
            .map(|(_, record)| ValidatorRecord {
                validator_id: record.validator_pubkey_hash,
                stake_amount: record.amount,
                activation_daa_score: record.activation_daa_score,
            })
            .collect()
    }

    /// kaspa-pq DNS v3: assemble the signed `ValidatorAttestationTarget` for a canonical
    /// lagged anchor — the exact `(net_id, epoch, target_hash, target_daa_score, vsc,
    /// bond)` digest the v3 verifier reconstructs (`collect_stake_contributions_v2`). The
    /// service only signs `message`. Shared by the singular + batch signers.
    ///
    /// The VSC is the audit-#4 fixed zero (P-1D: ADR-0017 retired the committee; kept for domain
    /// separation), the only value the acceptance gate admits.
    #[cfg(test)]
    fn build_attestation_target(
        &self,
        anchor: &CanonicalLaggedEpochAnchor,
        bond_outpoint: TransactionOutpoint,
    ) -> ValidatorAttestationTarget {
        let vsc = kaspa_hashes::Hash64::default();
        // ADR-0009 Addendum A.3: network discriminator := the per-network genesis hash.
        let message = stake_attestation_message(
            self.config.params.genesis.hash.as_byte_slice(),
            anchor.epoch,
            anchor.anchor_hash,
            anchor.anchor_daa_score,
            vsc,
            bond_outpoint,
        );
        ValidatorAttestationTarget {
            epoch: anchor.epoch,
            target_hash: anchor.anchor_hash,
            target_daa_score: anchor.anchor_daa_score,
            validator_set_commitment: vsc,
            message,
        }
    }

    /// Offline archival preflight only. Do not hold a store lock across API
    /// calls, take the virtual writer's cached tip, or run from block validation.
    /// The caller must recompute if the selected anchor changes before adoption.
    pub fn t12_pq_market_close_at_tip_v1(
        &self,
        anchor: kaspa_consensus_core::palw_gc2::capacity_v1::CapacityAnchorV1,
    ) -> Result<kaspa_consensus_core::config::params::pq_fence::MarketCloseV1, String> {
        self.t12_pq_market_close_with_progress_v1(anchor, |_, _, _| {})
    }

    /// Offline diagnostic callback. Do not reenter consensus from the callback.
    pub fn t12_pq_market_close_with_progress_v1(
        &self,
        anchor: kaspa_consensus_core::palw_gc2::capacity_v1::CapacityAnchorV1,
        report: fn(u64, kaspa_consensus_core::Hash64, u64),
    ) -> Result<kaspa_consensus_core::config::params::pq_fence::MarketCloseV1, String> {
        let close = self.virtual_processor.gc2_checked_history_read_v1(|| {
            self.t12_pq_market_close_in_view_v1(anchor, report).map_err(std::io::Error::other)
        }).map_err(|e| e.to_string())?;
        self.virtual_processor.retain_t12_pq_market_close(T12PqVerifiedMarketClose { anchor, close });
        Ok(close)
    }

    fn t12_pq_market_close_in_view_v1(
        &self,
        anchor: kaspa_consensus_core::palw_gc2::capacity_v1::CapacityAnchorV1,
        report: fn(u64, kaspa_consensus_core::Hash64, u64),
    ) -> Result<kaspa_consensus_core::config::params::pq_fence::MarketCloseV1, String> {
        use kaspa_consensus_core::{
            config::params::pq_fence::{checked_t12_fence, market::reconcile_market_close_with_progress_v1},
            palw_mode_v2::PalwConsensusMode,
        };
        let configured = &self.config.params;
        let prior;
        let params = if let Some(fence) = checked_t12_fence(configured)? {
            if fence.requires_adoption(anchor.daa_score) {
                return Err("T12 market settlement audit requires a pre-cut parent".into());
            }
            prior = {
                let mut params = configured.clone();
                params.evm_pq_launch = None;
                params.t12_pq_rules = None;
                params
            };
            &prior
        } else {
            configured
        };
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            return Err("missing native T12 state".into());
        };
        let store = &self.storage.palw_state_v2_store;
        let verify_tip = || -> Result<(), String> {
            if self.get_checked_sink_v1().map_err(|e| e.to_string())? != anchor.block
                || store.read().tip_key().map_err(|e| e.to_string())? != Some((anchor.block, anchor.palw_state))
            {
                return Err("selected tip changed during T12 market audit".into());
            }
            Ok(())
        };
        verify_tip()?;
        let (block, state) = store.read().load_tip_retained_v1(&bundle.state).map_err(|e| e.to_string())?
            .ok_or("missing retained T12 market state")?;
        if block != anchor.block {
            return Err("mixed retained T12 market state".into());
        }
        let close = reconcile_market_close_with_progress_v1(self, params, &bundle.state, anchor, state, |hash| {
            let status = self.statuses_store.read().get(hash).map_err(|e| format!("T12 archive status {hash}: {e}"))?;
            let (root, delta) = store.read().delta_of_retained_v1(hash).map_err(|e| e.to_string())?;
            Ok((status, root, delta))
        }, report)?;
        verify_tip()?;
        Ok(close)
    }

    /// The PALW V2 state at the tip, through the shared materialization (audit M-7) — the one
    /// snapshot every `palw_model_*` reader answers from. `None` off ConsensusV2 or before the
    /// first state was written.
    pub(crate) fn palw_state_v2_tip(&self) -> Option<Arc<kaspa_consensus_core::palw_native_resource_v1::NativeChainStateV1>> {
        let state_params = match &self.config.params.palw_consensus_mode {
            kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) => &bundle.state,
            _ => return None,
        };
        let (_chain_point, state) = self.virtual_processor.palw_v2_reader_state(state_params).ok().flatten()?;
        Some(state)
    }

    /// ADR-0088 Decision 12: one line's row for a reader — written or synthesised — with the
    /// payout payloads of the bonds its roles name, each read from the bond registry at the same
    /// tip. A role naming a bond the registry no longer holds reads as no payload, never as an
    /// error: the row is the chain's, the lookup is the reader's convenience.
    fn palw_model_line_row_read_v1(
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        line_id: kaspa_hashes::Hash64,
    ) -> Option<kaspa_consensus_core::api::PalwModelLineRowReadV1> {
        let line = state.model_line_or_founding(&line_id)?;
        let payload = |bond: Option<kaspa_consensus_core::palw_state_v2::PalwBondKeyV2>| {
            bond.and_then(|b| state.bond(&b)).map(|record| record.payout_payload)
        };
        Some(kaspa_consensus_core::api::PalwModelLineRowReadV1 {
            line_id,
            has_row: state.model_line(&line_id).is_some(),
            owner_payout_payload: payload(line.owner),
            developer_payout_payload: payload(line.developer),
            maintainer_payout_payload: payload(line.maintainer),
            line,
        })
    }

    fn checked_sink_snapshot_v1(&self) -> ConsensusResult<(BlockHash, Arc<crate::model::stores::virtual_state::VirtualState>)> {
        self.checked_sink_generation_v1().map(|(_, parent, state)| (parent, state))
    }

    // Caller owns the pruning read lock. TransactionQueryResult is published
    // only once every required source body has been checked.
    fn accepted_transactions_read_v1(
        &self,
        blocks: &[BlockHash],
        group: Option<&MergesetBlockAcceptanceData>,
        tx_ids: Option<Vec<TransactionId>>,
    ) -> ConsensusResult<TransactionQueryResult> {
        let filter = tx_ids.map(|ids| ids.into_iter().collect::<HashSet<_>>());
        let mut result = Vec::new();
        let mut seen = HashSet::new();
        for &block in blocks {
            self.virtual_processor.visit_accepted_read_v1(block, group, |tx| {
                if filter.as_ref().is_none_or(|ids| ids.contains(&tx.id())) {
                    if blocks.len() > 1 && !seen.insert(tx.id()) {
                        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "repeated transaction at accepting score"));
                    }
                    result.push(tx.clone());
                }
                Ok(())
            }).map_err(VirtualStateProcessor::history_read_error_v1)?;
        }
        Ok(TransactionQueryResult::Transaction(Arc::new(result)))
    }

    // Status RPCs need the typed DB error, not the formatted import error.
    fn gc2_import_observation_v1(&self) -> std::io::Result<(PruningImportSessionStateV1, bool, bool)> {
        let meta = self.pruning_meta_stores.read();
        Ok((
            meta.import_session().map_err(reader_store_io_error)?,
            meta.try_pruning_utxoset_stable_flag().map_err(reader_store_io_error)?,
            meta.try_is_anticone_fully_synced().map_err(reader_store_io_error)?,
        ))
    }

    fn checked_sink_generation_v1(&self) -> ConsensusResult<(u64, BlockHash, Arc<crate::model::stores::virtual_state::VirtualState>)> {
        self.checked_sink_io_v1().map_err(VirtualStateProcessor::history_read_error_v1)
    }

    // Recovery and local availability consumers must retain the cause of
    // a failed virtual-binding reservation until after retry classification.
    fn checked_sink_io_v1(&self) -> std::io::Result<(u64, BlockHash, Arc<crate::model::stores::virtual_state::VirtualState>)> {
        let (generation, state, sidecar) = self.lkg_virtual_state.load_gc2_versioned();
        let parent = self.checked_publication_at_v1(&state, sidecar.as_ref())?.unwrap_or(state.ghostdag_data.selected_parent);
        Ok((generation, parent, state))
    }

    fn checked_publication_at_v1(
        &self,
        state: &crate::model::stores::virtual_state::VirtualState,
        sidecar: Option<&crate::model::stores::gc2_ledger::Gc2VirtualPublication>,
    ) -> std::io::Result<Option<BlockHash>> {
        crate::model::stores::gc2_bootstrap::recovery::checked_publication(
            self.config.params.isolated_gc2_profile_at(state.daa_score), sidecar, |profile, row| {
                row.check_view(profile, state).map_err(reader_store_io_error)?;
                Ok(row.ledger_tip)
            },
        )
    }

    // A selected action is distinct from fetching the historical originals
    // needed to complete restart. Keep those raw readers available while the
    // virtual worker replays, but do not prepare new work on the saved prefix.
    fn gc2_selected_action_v1<T>(
        &self,
        tip: BlockHash,
        read: impl FnOnce(
            Option<(kaspa_consensus_core::palw_gc2::profile::Gc2Profile, BlockHash)>,
            &dyn Fn() -> std::io::Result<()>,
        ) -> std::io::Result<T>,
    ) -> std::io::Result<T> {
        let (generation, state, sidecar) = self.lkg_virtual_state.load_gc2_versioned();
        let selected = if let Some(profile) = self.config.params.isolated_gc2_profile_at(state.daa_score) {
            let row = sidecar.ok_or(std::io::ErrorKind::WouldBlock)?;
            if row.ledger_tip != tip || row.confirmed_head().is_none() {
                return Err(std::io::ErrorKind::WouldBlock.into());
            }
            row.check_view(profile, &state).map_err(reader_store_io_error)?;
            Some((profile, row.parent_palw_commitment))
        } else {
            None
        };
        gc2_material_gate::selected_worker(
            || {
                if let Some((profile, _)) = selected {
                    self.virtual_processor.gc2_clean_generation_v1(profile, generation)?;
                } else if self.lkg_virtual_state.load_versioned().0 != generation {
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                self.require_gc2_writer()
            },
            |confirm| self.virtual_processor.gc2_checked_history_read_v1(|| read(selected, confirm)),
        )
    }

    // Re-reading the same block hash does not detect A -> B -> A, or a
    // pruning import that replaced the material under a retained tip.
    fn pq_publication(&self) -> std::io::Result<(u64, u64, BlockHash, u64)> {
        let (generation, tip, state) = self.checked_sink_io_v1()?;
        let (import, stable) = self.virtual_processor.pruning_import_status()
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        if !stable || import.active.is_some() || self.is_consensus_in_transitional_ibd_state()
            || self.lkg_virtual_state.load_versioned().0 != generation
        {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        Ok((generation, import.epoch, tip, state.daa_score))
    }

    fn flat_account_at_head(
        &self,
        address: kaspa_consensus_core::evm::EvmAddress,
        expected: Option<kaspa_consensus_core::evm::EvmLatestStatePtr>,
    ) -> ConsensusResult<kaspa_consensus_core::evm::FlatHeadAccount> {
        use crate::model::stores::evm::EvmCodeStoreReader;
        use kaspa_consensus_core::evm::{EVM_EMPTY_CODE_HASH, FlatHeadAccount};
        // Trust the flat rows ONLY when the latest pointer (231) is the current sink:
        // the shadow dual-write advances the flat rows + pointer atomically per commit
        // (S4) and re-bases both together on reorg (S5), so `ptr.canonical_head == sink`
        // ⇔ the flat rows materialize the head. An absent pointer (shadow backend never
        // wrote it), a stale pointer (shadow disabled, or a re-base mid-flight), or any
        // flat-store read hiccup ⇒ `Stale` ⇒ the caller falls back to the authoritative
        // full-snapshot path. The flat fast path is never authoritative on its own.
        let Ok(Some(ptr)) = self.storage.evm_latest_state_ptr_store.read().get() else {
            return Ok(FlatHeadAccount::Stale);
        };
        if expected.is_some_and(|pin| ptr != pin) || ptr.canonical_head != self.get_sink() {
            return Ok(FlatHeadAccount::Stale);
        }
        let row = self.storage.evm_flat_account_store.get(address);
        // The pointer and account are different reads. A rebase between
        // them invalidates both the presence and the absence fast paths.
        if self.storage.evm_latest_state_ptr_store.read().get().ok().flatten().as_ref() != Some(&ptr)
            || ptr.canonical_head != self.get_sink()
        {
            return Ok(FlatHeadAccount::Stale);
        }
        let flat = match row {
            Ok(Some(flat)) => flat,
            // Flat store is at the head and has no row for this address ⇒ the account
            // does not exist at head (authoritative for this query).
            Ok(None) => return Ok(FlatHeadAccount::AtHead(None)),
            Err(_) => return Ok(FlatHeadAccount::Stale),
        };
        // Resolve code via the content-addressed code store (222); an EOA's
        // `KECCAK_EMPTY` needs no lookup. A referenced-but-missing code row ⇒ fall back
        // (the authoritative snapshot inlines code) rather than report empty code.
        let code = if flat.core.code_hash == EVM_EMPTY_CODE_HASH {
            Vec::new()
        } else {
            match self.storage.evm_code_store.get(flat.core.code_hash) {
                Ok(Some(code)) => code,
                Ok(None) | Err(_) => return Ok(FlatHeadAccount::Stale),
            }
        };
        Ok(FlatHeadAccount::AtHead(Some(flat.to_snapshot(address, code))))
    }

    fn read_selected_pq_account(&self, tip: BlockHash, owner: BlockHash, reader: kaspa_consensus_core::pq_accounts::wallet::Reader)
        -> std::io::Result<kaspa_consensus_core::pq_accounts::wallet::Snapshot>
    {
        use crate::model::stores::virtual_state::VirtualStateStoreReader;
        use kaspa_consensus_core::{
            evm::{EvmAddress, EvmLatestStatePtr, FlatHeadAccount},
            pq_accounts::{internal_address, wallet::{Authority, Snapshot}},
        };
        use std::io::Error;
        let params = &self.config.params;
        let rules = reader.launch(params).ok_or_else(|| Error::other("missing approved wallet profile"))?;
        let publication = self.pq_publication()?;
        if publication.2 != tip {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        let result = self.read_holder_state(tip, |state, _| {
            let daa = state.last_point().filter(|p| p.block == tip && p.daa_score >= rules.activation_daa)
                .ok_or_else(|| Error::other("missing active PQ point"))?.daa_score;
            let registry = state.kernel_route().ok_or_else(|| Error::other("missing PQ registry"))?;
            let network = BlockHash::from_bytes(registry.header.policy.network_domain);
            let address = EvmAddress::from_bytes(internal_address(network, owner));
            let account = Authority::read_for(registry, owner, rules.falcon)?;
            let execution = self.virtual_processor.pq_occupancy_source(tip, daa)?;
            let pin = EvmLatestStatePtr { canonical_head: tip, state_root: execution.state_root };
            let evm = match self.flat_account_at_head(address, Some(pin)).map_err(|e| Error::other(e.to_string()))? {
                FlatHeadAccount::AtHead(row) => row,
                #[cfg(feature = "evm")]
                FlatHeadAccount::Stale if params.is_paid_devnet() => {
                    let snapshot = self.get_evm_state_snapshot_of(tip).map_err(|e| Error::other(e.to_string()))?
                        .ok_or_else(|| Error::new(std::io::ErrorKind::WouldBlock, "missing selected EVM snapshot"))?;
                    // No full-state materialization for public queries. The paid
                    // fallback must open the same root, even for an empty slot.
                    kaspa_evm::pq_assets::SelectedAccounts::read(execution.commitment_root(), &execution, &snapshot)
                        .map_err(|why| Error::new(std::io::ErrorKind::InvalidData, why))?;
                    snapshot.accounts.into_iter().find(|a| a.address == address)
                }
                FlatHeadAccount::Stale => return Err(Error::new(std::io::ErrorKind::WouldBlock, "selected EVM index unavailable")),
            };
            let deposit_locked = {
                let stores = self.virtual_stores.read();
                let current = stores.state.get().map_err(reader_store_io_error)?;
                stores.state.checked_funding_parent(&current, params.isolated_gc2_profile(), tip, || {
                    self.virtual_processor.palw_committed_root_v1(state)
                }).map_err(reader_store_io_error)?;
                self.virtual_processor.paid_pq_deposit_locked(&stores, &current, address.as_bytes(), params.is_paid_devnet())?
            };
            let view = Snapshot {
                selected: tip, daa, network, owner, address, account, deposit_locked,
                normal_active: kaspa_consensus_core::pq_accounts::wallet::Freeze::normal_active(registry, &rules, daa)?,
                position_or_settlement: state.pq_position_or_settlement(address),
                evm_exists: evm.is_some(), balance: evm.as_ref().map(|a| a.balance).unwrap_or_default(),
                nonce: evm.map_or(0, |a| a.nonce),
            };
            view.check(tip, daa, network, owner, &rules).map_err(Error::other)?;
            Ok(view)
        });
        if publication != self.pq_publication()? {
            return Err(Error::other("virtual publication changed during account read"));
        }
        result
    }
}

fn gc2_cold_review_quiescent(
    history: bool, started: bool, exiting: bool, (session, stable, anticone): (PruningImportSessionStateV1, bool, bool),
) -> bool {
    history && !started && !exiting && stable && anticone
        && session.active.is_none() && !session.utxos_started && !session.utxos_imported
}

#[test]
fn cold_review_requires_saved_history_before_workers_and_a_finished_import() {
    let clear = PruningImportSessionStateV1::default();
    assert!(gc2_cold_review_quiescent(true, false, false, (clear.clone(), true, true)));
    for (history, started, exiting, stable, synced) in [
        (false, false, false, true, true), (true, true, false, true, true), (true, false, true, true, true),
        (true, false, false, false, true), (true, false, false, true, false),
    ] {
        assert!(!gc2_cold_review_quiescent(history, started, exiting, (clear.clone(), stable, synced)));
    }
    for session in [
        PruningImportSessionStateV1 { utxos_started: true, ..Default::default() },
        PruningImportSessionStateV1 { utxos_imported: true, ..Default::default() },
        PruningImportSessionStateV1 {
            active: Some(kaspa_consensus_core::pruning::PruningImportSessionV1 { point: BlockHash::default(), epoch: 1 }),
            ..Default::default()
        },
    ] {
        assert!(!gc2_cold_review_quiescent(true, false, false, (session, true, true)));
    }
}

// Only a physically reopened, pinned isolated owner can be inspected
// before workers start. This is never a readiness signal for live APIs.
impl Consensus {
    pub(crate) fn gc2_cold_review_ready(&self, generation: u64) -> std::io::Result<()> {
        use crate::model::stores::gc2_bootstrap::{recovery, trust};
        let params = &self.config.params;
        let profile = params.isolated_gc2_profile().ok_or(std::io::ErrorKind::Unsupported)?;
        if profile.public_activation_id().is_some() || recovery::configured(profile).is_none() || !trust::recovering(params)?
            || !gc2_cold_review_quiescent(
                self.db_has_history, self.processors_started.load(Ordering::Acquire),
                self.is_consensus_exiting.load(Ordering::Acquire), self.gc2_import_observation_v1()?,
            )
        {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        self.virtual_processor.gc2_clean_generation_v1(profile, generation)?;
        Ok(())
    }

    pub(crate) fn gc2_check_reopened_materials(&self, generation: u64) -> std::io::Result<()> {
        self.gc2_cold_review_ready(generation)?;
        self.require_recovery_materials(generation)
    }

    pub(crate) fn gc2_review_reopened_generation(
        &self, tip: BlockHash, generation: u64, certified_index: BlockHash,
        effective_order: BlockHash, secure: BlockHash, confirmed: BlockHash,
    ) -> std::io::Result<()> {
        self.gc2_check_reopened_materials(generation)?;
        self.gc2_review_generation_contents(tip, generation, certified_index, effective_order, secure, confirmed)?;
        self.gc2_cold_review_ready(generation)
    }

    fn gc2_review_generation_contents(
        &self, tip: BlockHash, generation: u64, certified_index: BlockHash,
        effective_order: BlockHash, secure: BlockHash, confirmed: BlockHash,
    ) -> std::io::Result<()> {
        use std::io::ErrorKind;
        let (version, state, row) = self.lkg_virtual_state.load_gc2_versioned();
        let profile = self.config.params.isolated_gc2_profile().ok_or(ErrorKind::Unsupported)?;
        let row = row.ok_or(ErrorKind::WouldBlock)?;
        if version != generation || row.ledger_tip != tip {
            return Err(ErrorKind::WouldBlock.into());
        }
        row.check_view(profile, &state).map_err(reader_store_io_error)?;
        // The approved generation describes a complete published set.
        // A pending archive or a later observation cannot complete it.
        self.require_materials(version)?;
        self.virtual_processor.gc2_clean_generation_v1(profile, version)?;
        if (row.certified_index, row.effective_order, row.secure_head, row.confirmed_head())
            != (certified_index, effective_order, secure, Some(confirmed))
        {
            return Err(ErrorKind::InvalidData.into());
        }
        self.virtual_processor.gc2_review_installed_payments_v3(tip, version)
    }
}

impl ConsensusApi for Consensus {
    fn gc2_court_native_fees_v3(
        &self, tip: Hash64, parent: Hash64, claim: Hash64,
    ) -> std::io::Result<kaspa_consensus_core::api::CourtNativeFeesV3> {
        self.virtual_processor.gc2_court_native_fees_v3(tip, parent, claim)
    }

    fn gc2_court_material_fees_v3(
        &self, tip: kaspa_consensus_core::Hash64, parent: kaspa_consensus_core::Hash64, claim: kaspa_consensus_core::Hash64,
    ) -> std::io::Result<(kaspa_consensus_core::Hash64, u64, kaspa_consensus_core::palw_gc2::court_v3::MaterialFees)> {
        self.virtual_processor.gc2_court_material_fees_v3(tip, parent, claim)
    }

    fn gc2_court_service_ledger_v3(
        &self, tip: Hash64, parent: Hash64, claim: Hash64,
    ) -> std::io::Result<kaspa_consensus_core::api::CourtServiceLedgerV3> {
        self.virtual_processor.gc2_court_service_ledger_v3(tip, parent, claim)
    }

    fn gc2_court_service_payments_v3(
        &self, tip: Hash64, parent: Hash64, claim: Hash64,
    ) -> std::io::Result<kaspa_consensus_core::api::CourtServicePaymentsV3> {
        self.gc2_court_service_ledger_v3(tip, parent, claim).map(|ledger| ledger.totals)
    }

    /// Read one first-response claim and its actual debit at one selected
    /// publication. This does not acquire or extend the responder duty.
    fn palw_positive_source_payment_v2(
        &self,
        request: misaka_palw_positive_contract::identity::RequestId,
        result: misaka_palw_positive_contract::identity::ResultId,
        unit: u64,
    ) -> Result<
        (kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceViewIdV2, kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourcePaymentV2),
        kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceReadErrorV2,
    > {
        self.virtual_processor.positive_source_payment_v2(request, result, unit)
    }

    /// Resolve an ordinary secondary input at the same selected publication as the invoice.
    /// None excludes a coin. Missing authoritative state is an error.
    fn palw_positive_source_fee_coin_v2(
        &self,
        parent: kaspa_consensus_core::Hash64,
        request: misaka_palw_positive_contract::identity::RequestId,
        result: misaka_palw_positive_contract::identity::ResultId,
        unit: u64,
        point: kaspa_consensus_core::tx::TransactionOutpoint,
    ) -> Result<
        (
            kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceViewIdV2,
            kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourcePaymentV2,
            Option<kaspa_consensus_core::tx::UtxoEntry>,
        ),
        kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceReadErrorV2,
    > {
        self.virtual_processor.positive_source_fee_coin_v2(parent, request, result, unit, point)
    }

    fn palw_assignment_open_page_v2(
        &self,
        parent: kaspa_consensus_core::Hash64,
        generation: u64,
        epoch: u64,
        assignment: kaspa_consensus_core::Hash64,
        frame: kaspa_consensus_core::Hash64,
        offset: usize,
    ) -> Result<
        (u64, kaspa_consensus_core::palw_positive_source_read_v2::CaseRelayPageV2),
        kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceReadErrorV2,
    > {
        self.virtual_processor.positive_assignment_open_page_v2(parent, generation, epoch, assignment, frame, offset)
    }

    /// One page of existing originals for an unpaid Case. Operator read only.
    fn palw_positive_source_relay_page_v2(
        &self,
        parent: kaspa_consensus_core::Hash64,
        request: misaka_palw_positive_contract::identity::RequestId,
        result: misaka_palw_positive_contract::identity::ResultId,
        unit: u64,
        pending: Option<kaspa_consensus_core::tx::TransactionOutpoint>,
        offset: usize,
    ) -> Result<
        (
            kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceViewIdV2,
            kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourcePaymentV2,
            kaspa_consensus_core::palw_positive_source_read_v2::CaseRelayPageV2,
        ),
        kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceReadErrorV2,
    > {
        self.virtual_processor.positive_source_relay_page_v2(parent, request, result, unit, pending, offset)
    }

    /// Find the oldest unpaid first response under the selected Result at one
    /// publication. This does not acquire or extend the responder duty.
    fn palw_positive_next_source_payment_v2(
        &self,
        parent: kaspa_consensus_core::Hash64,
        result: misaka_palw_positive_contract::identity::ResultId,
    ) -> Result<
        Option<(kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceViewIdV2, kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourcePaymentV2)>,
        kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceReadErrorV2,
    > {
        self.virtual_processor.positive_next_source_payment_v2(parent,result)
    }

    fn palw_positive_source_duty_v2(
        &self,
        request: misaka_palw_positive_contract::identity::RequestId,
        result: misaka_palw_positive_contract::identity::ResultId,
    ) -> Result<
        Box<dyn kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceReadV2>,
        kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceReadErrorV2,
    > {
        self.virtual_processor.positive_source_duty_v2(request, result)
    }

    fn build_block_template(
        &self,
        miner_data: MinerData,
        tx_selector: Box<dyn TemplateTransactionSelector>,
        build_mode: TemplateBuildMode,
    ) -> Result<BlockTemplate, RuleError> {
        self.virtual_processor.build_block_template(miner_data, tx_selector, build_mode, Default::default())
    }

    fn build_block_template_with_evm(
        &self,
        miner_data: MinerData,
        tx_selector: Box<dyn TemplateTransactionSelector>,
        build_mode: TemplateBuildMode,
        evm_template_data: kaspa_consensus_core::evm::EvmTemplateData,
    ) -> Result<BlockTemplate, RuleError> {
        self.virtual_processor.build_block_template(miner_data, tx_selector, build_mode, evm_template_data)
    }

    fn finalize_palw_receipt_template_v3(
        &self,
        template: BlockTemplate,
        sign: &mut dyn FnMut(&mut kaspa_consensus_core::header::Header),
    ) -> Result<BlockTemplate, RuleError> {
        self.virtual_processor.finalize_palw_receipt_template_v3(template, sign)
    }

    fn palw_tb1_selected_control(&self, tip: BlockHash, child: BlockHash) -> std::io::Result<Option<serde_json::Value>> {
        let scope = self.material_scope(tip)?;
        let result = self.virtual_processor.selected_tb1_control(tip, child);
        if scope != self.material_scope(tip)? {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        result
    }

    fn project_tb1_carriage_v1(
        &self, template: BlockTemplate, budget: &mut kaspa_consensus_core::block::PalwTemplateProjectionBudgetV1,
    ) -> Result<(BlockTemplate, kaspa_consensus_core::palw_tb1::carriage_block::Candidate), RuleError> {
        self.virtual_processor.project_tb1_carriage_v1(template, budget)
    }

    fn project_palw_signed_template_v1(
        &self,
        template: BlockTemplate,
        budget: &mut kaspa_consensus_core::block::PalwTemplateProjectionBudgetV1,
    ) -> Result<kaspa_consensus_core::block::PalwTemplateProjectionResultV1, RuleError> {
        self.virtual_processor.project_palw_signed_template_v1(template, budget)
    }

    fn heartbeat_adapt_block_template(&self, template: BlockTemplate) -> Result<(BlockTemplate, u64), RuleError> {
        self.virtual_processor.heartbeat_adapt_block_template(template)
    }

    fn heartbeat_yield_hint(&self) -> kaspa_consensus_core::palw_heartbeat_v1::HeartbeatYieldHintV1 {
        self.virtual_processor.heartbeat_yield_hint()
    }

    fn palw_round_view_v1(&self, round: u64) -> Option<kaspa_consensus_core::palw_execution_lane_v1::PalwExecRoundViewV1> {
        self.virtual_processor.palw_round_view_v1(round)
    }

    fn palw_round_view_for_candidate_v1(
        &self, parent: BlockHash, daa: u64, round: u64,
    ) -> Option<kaspa_consensus_core::palw_execution_lane_v1::PalwExecRoundViewV1> {
        self.virtual_processor.palw_round_lane_at_v1(round, Some((parent, daa))).map(|status| status.view)
    }

    fn palw_round_lane_status_v1(&self, round: u64) -> Option<kaspa_consensus_core::palw_execution_lane_v1::PalwExecLaneStatusV1> {
        self.virtual_processor.palw_round_lane_status_v1(round)
    }

    fn palw_recent_executions_v1(
        &self,
        limit: usize,
    ) -> Option<(Vec<kaspa_consensus_core::palw_exec_view_v1::PalwExecutionRowV1>, usize)> {
        self.virtual_processor.palw_recent_executions_v1(limit)
    }

    fn palw_block_lane_v1(&self, hash: BlockHash) -> Option<kaspa_consensus_core::palw_exec_view_v1::PalwBlockLaneV1> {
        use kaspa_consensus_core::palw_exec_view_v1::{
            PalwBlockClassV1, PalwBlockLaneV1, palw_round_block_class_v1, palw_round_lane_telemetry_v1,
        };
        let header = self.headers_store.get_header(hash).ok()?;
        if header.pow_algo_id == kaspa_consensus_core::pow_layer0::POW_ALGO_ID_PALW_ROUND_V1
            && self.config.params.palw_execution_lane_fence().is_some()
        {
            let envelope = kaspa_consensus_core::palw_execution_lane_v1::PalwExecEnvelopeV1::decode(&header.palw_commitment)
                .ok()
                .map(|e| (e.round, e.permit_index, e.bond));
            let record = palw_round_lane_telemetry_v1().lookup(&hash);
            return Some(PalwBlockLaneV1 { class: palw_round_block_class_v1(record.as_ref()), envelope, record });
        }
        let class = if self.is_chain_block(hash).unwrap_or(false) {
            PalwBlockClassV1::Blue
        } else {
            match self.get_current_block_color(hash) {
                Some(true) => PalwBlockClassV1::Blue,
                Some(false) => PalwBlockClassV1::Red,
                None => PalwBlockClassV1::Unmerged,
            }
        };
        Some(PalwBlockLaneV1 { class, envelope: None, record: None })
    }

    /// ADR-0127 Decision 3, on the node: the tip state every `palw_*` read takes, the rules it was
    /// folded under, and the DAA score of the frontier's carrying header — which the read dates the
    /// frontier by only once the frontier's claim has retired from that state.
    fn palw_settlement_v1(&self, daa_score: u64) -> Option<kaspa_consensus_core::palw_settlement_v1::PalwSettlementV1> {
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return None;
        };
        let state = self.palw_state_v2_tip()?;
        let (_, frontier) = state.safe_frontier();
        let frontier_header_daa = self.headers_store.get_daa_score(frontier).ok();
        kaspa_consensus_core::palw_settlement_v1::palw_settlement_v1(&state, &bundle.state, frontier_header_daa, daa_score)
    }

    fn round_adapt_block_template(
        &self,
        template: BlockTemplate,
        round: u64,
        payout: kaspa_consensus_core::tx::ScriptPublicKey,
    ) -> Result<BlockTemplate, RuleError> {
        self.virtual_processor.round_adapt_block_template(template, round, payout)
    }

    fn exec_v2_slice_adapt_block_template(
        &self,
        template: BlockTemplate,
        payout: kaspa_consensus_core::tx::ScriptPublicKey,
    ) -> Result<BlockTemplate, RuleError> {
        self.virtual_processor.exec_v2_slice_adapt_block_template(template, payout)
    }

    fn build_block_template_with_selector_factory(
        &self,
        miner_data: MinerData,
        tx_selector_factory: &dyn TemplateTransactionSelectorFactory,
        build_mode: TemplateBuildMode,
    ) -> Result<BlockTemplate, RuleError> {
        self.virtual_processor.build_block_template_with_selector_factory(
            miner_data,
            tx_selector_factory,
            build_mode,
            Default::default(),
        )
    }

    fn build_block_template_with_evm_selector_factory(
        &self,
        miner_data: MinerData,
        tx_selector_factory: &dyn TemplateTransactionSelectorFactory,
        build_mode: TemplateBuildMode,
        evm_template_data: kaspa_consensus_core::evm::EvmTemplateData,
    ) -> Result<BlockTemplate, RuleError> {
        self.virtual_processor.build_block_template_with_selector_factory(
            miner_data,
            tx_selector_factory,
            build_mode,
            evm_template_data,
        )
    }

    fn validate_and_insert_block(&self, block: Block) -> BlockValidationFutures {
        let (block_task, virtual_state_task) = self.validate_and_insert_block_impl(BlockTask::Ordinary { block });
        BlockValidationFutures { block_task: Box::pin(block_task), virtual_state_task: Box::pin(virtual_state_task) }
    }

    fn validate_and_insert_trusted_block(&self, tb: TrustedBlock) -> BlockValidationFutures {
        let (block_task, virtual_state_task) = self.validate_and_insert_block_impl(BlockTask::Trusted { block: tb.block });
        BlockValidationFutures { block_task: Box::pin(block_task), virtual_state_task: Box::pin(virtual_state_task) }
    }

    fn validate_mempool_transaction(&self, transaction: &mut MutableTransaction, args: &TransactionValidationArgs) -> TxResult<()> {
        self.virtual_processor.validate_mempool_transaction(transaction, args)?;
        Ok(())
    }

    fn validate_mempool_transactions_in_parallel(
        &self,
        transactions: &mut [MutableTransaction],
        args: &TransactionValidationBatchArgs,
    ) -> Vec<TxResult<()>> {
        self.virtual_processor.validate_mempool_transactions_in_parallel(transactions, args)
    }

    fn populate_mempool_transaction(&self, transaction: &mut MutableTransaction) -> TxResult<()> {
        self.virtual_processor.populate_mempool_transaction(transaction)?;
        Ok(())
    }

    fn populate_mempool_transactions_in_parallel(&self, transactions: &mut [MutableTransaction]) -> Vec<TxResult<()>> {
        self.virtual_processor.populate_mempool_transactions_in_parallel(transactions)
    }

    fn calculate_transaction_non_contextual_masses(&self, transaction: &Transaction) -> NonContextualMasses {
        self.services.mass_calculator.calc_non_contextual_masses(transaction)
    }

    fn calculate_transaction_contextual_masses(&self, transaction: &MutableTransaction) -> Option<ContextualMasses> {
        self.services.mass_calculator.calc_contextual_masses(&transaction.as_verifiable())
    }

    fn get_stats(&self) -> ConsensusStats {
        // This method is designed to return stats asap and not depend on locks which
        // might take time to acquire
        ConsensusStats {
            block_counts: self.estimate_block_count(),
            // This call acquires the tips store read lock which is expected to be fast. If this
            // turns out to be not fast enough then we should maintain an atomic integer holding this value
            num_tips: self.get_tips_len() as u64,
            virtual_stats: self.lkg_virtual_state.load().as_ref().into(),
        }
    }

    fn native_pq_witness_relay_active(&self) -> bool {
        self.config.params.native_pq_launch().is_some_and(|rules| self.get_virtual_daa_score() >= rules.activation_daa)
    }

    fn get_virtual_daa_score(&self) -> u64 {
        self.lkg_virtual_state.load().daa_score
    }

    fn tokenizer_registration_local_charge_v1(
        &self,
        transaction: &Transaction,
    ) -> Option<kaspa_consensus_core::palw_tokenizer_registration_carriage_v1::TokenizerRegistrationLocalChargeV1> {
        let fence = self.config.params.palw_tokenizer_registration_v1_fence()?;
        if !fence.active_at(self.get_virtual_daa_score()) {
            return None;
        }
        kaspa_consensus_core::palw_tokenizer_registration_carriage_v1::tokenizer_registration_local_charge_v1(
            transaction,
            &fence.policy,
        )
    }

    fn batch_plain_output_local_charge_v2(
        &self,
        transaction: &Transaction,
    ) -> Option<kaspa_consensus_core::palw_batch_court_v1::plain_output_local_work::BatchPlainOutputLocalChargeV2> {
        self.config.params.palw_lifecycle_kind_fences_v1().batch_plain_output_v2_at(self.get_virtual_daa_score())?;
        kaspa_consensus_core::palw_batch_court_v1::plain_output_local_work::plain_output_local_charge_v2(transaction)
    }

    fn palw_producer_read_generation_v1(&self) -> Option<u64> {
        Some(self.lkg_virtual_state.load_versioned().0)
    }

    fn palw_producer_facts_v2(
        &self,
        class_id: kaspa_hashes::Hash64,
        bond: Option<kaspa_consensus_core::tx::TransactionOutpoint>,
    ) -> Option<kaspa_consensus_core::palw_producer_v2::PalwProducerFactsV2> {
        self.virtual_processor.palw_producer_facts_v2_impl(class_id, bond)
    }

    fn palw_tb1_recovery_anchor(&self, tip: BlockHash, anchor: BlockHash) -> std::io::Result<(BlockHash, bool)> {
        let _guard = self.pruning_lock.blocking_read();
        if self.get_sink() != tip {
            return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "recovery review tip changed"));
        }
        self.virtual_processor.tb1_recovery_anchor_at_parent(tip, anchor)
    }

    fn palw_tb1_batch_parent_stable(&self, tip: BlockHash, parent: BlockHash, close: BlockHash,
        purpose: kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose) -> std::io::Result<bool> {
        use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose;
        let _guard = self.pruning_lock.blocking_read();
        self.read_holder_state(tip, |state, _| {
            match purpose {
                RecoveryPurpose::Role => self.virtual_processor.tb1_recovery_anchor_at_parent(parent, close).map(|(_, stable)| stable),
                RecoveryPurpose::Exec | RecoveryPurpose::Panel => self.virtual_processor.tb1_mining_batch_parent_stable(state, parent, close),
            }
        })
    }

    fn palw_tb1_common_candidates(&self, tip: BlockHash, exposure: u64, limit: u32)
        -> std::io::Result<(u64, Vec<kaspa_consensus_core::palw_tb1::common_role::CommonRoleSeat>)>
    {
        self.read_funded_tb1_state(tip, |state, unspent| {
            let daa = state.last_point().ok_or_else(|| std::io::Error::other("missing selected point"))?.daa_score;
            let rows = kaspa_consensus_core::palw_tb1::common_role::funded_common_candidates(
                &self.config.params, state, exposure, limit, unspent,
            ).map_err(|why| std::io::Error::new(std::io::ErrorKind::InvalidData, why))?;
            Ok((daa, rows))
        })
    }

    fn palw_schedule_plan_blue_at(&self, parent: BlockHash, anchor: BlockHash) -> std::io::Result<Option<u64>> {
        if self.get_sink() != parent { return Ok(None); }
        self.read_holder_state(parent, |state, _| state.schedule_plan_blue_at(parent, anchor))
    }

    fn palw_schedule_plan_acceptance(&self, anchor: BlockHash)
        -> std::io::Result<Option<kaspa_consensus_core::palw_state_v2::exec_carrier::history::ScheduleAcceptance>> {
        self.read_holder_state(self.get_sink(), |state, _| state.retained_schedule_plans(anchor))
    }

    fn palw_schedule_acceptance(&self, block: BlockHash)
        -> std::io::Result<Option<kaspa_consensus_core::palw_state_v2::exec_carrier::history::ScheduleAcceptance>> {
        if self.config.params.palw_winner_schedule_policy().is_none() { return Ok(None); }
        self.read_holder_state(self.get_sink(), |state, _| state.retained_schedule_acceptance(block))
    }

    fn palw_tb1_conflict_status(&self, tip: BlockHash, assignment: BlockHash, seat: u8)
        -> std::io::Result<(u64, Option<kaspa_consensus_core::palw_tb1::release_batch_carrier::common_conflict::ConflictStatus>)> {
        self.read_holder_state(tip, |state, _| {
            let point = state.last_point().filter(|p| p.block == tip).ok_or_else(|| std::io::Error::other("missing selected state"))?;
            Ok((point.daa_score, state.tb1_conflict_status(assignment, seat)?))
        })
    }

    fn paid_pq_account_v1(&self, tip: BlockHash, owner: BlockHash)
        -> std::io::Result<kaspa_consensus_core::pq_accounts::wallet::Snapshot>
    {
        self.read_selected_pq_account(tip, owner, kaspa_consensus_core::pq_accounts::wallet::Reader::Falcon)
    }

    fn paid_native_pq_account_v1(&self, tip: BlockHash, owner: BlockHash)
        -> std::io::Result<kaspa_consensus_core::pq_accounts::wallet::Snapshot>
    {
        self.read_selected_pq_account(tip, owner, kaspa_consensus_core::pq_accounts::wallet::Reader::Native)
    }

    fn pq_evm_simulation_state(&self, block: BlockHash, execution_daa: u64)
        -> std::io::Result<Option<kaspa_consensus_core::pq_accounts::SimulationState>>
    {
        let Some(rules) = self.config.params.evm_pq_launch else { return Ok(None) };
        let header = self.headers_store.get_header(block).map_err(std::io::Error::other)?;
        if execution_daa < rules.activation_daa {
            return Ok(None);
        }
        let state = self.virtual_processor.palw_evm_post_state_owned_v2(block).map_err(std::io::Error::other)?
            .ok_or_else(|| std::io::Error::other("missing PQ simulation state"))?;
        if header.daa_score > execution_daa || state.last_point().map_or(block != self.config.params.genesis.hash, |p| p.block != block || p.daa_score != header.daa_score) {
            return Err(std::io::Error::other("PQ simulation state differs from requested block"));
        }
        Ok(Some(kaspa_consensus_core::pq_accounts::SimulationState { state, rules, genesis: self.config.params.genesis.hash }))
    }

    fn pq_evm_spend_context(
        &self, tip: BlockHash, daa: u64, owner: BlockHash, sender: [u8; 20],
    ) -> std::io::Result<Option<kaspa_consensus_core::pq_accounts::SpendContext>> {
        let Some(mut view) = self.pq_evm_pool_view(&[(owner, sender)])? else {
            return Err(std::io::ErrorKind::Unsupported.into());
        };
        if (view.tip, view.daa) != (tip, daa) {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        Ok(view.contexts.pop().flatten())
    }

    fn pq_evm_pool_view(&self, owners: &[(BlockHash, [u8; 20])])
        -> std::io::Result<Option<kaspa_consensus_core::pq_accounts::pool::View>>
    {
        use kaspa_consensus_core::pq_accounts::{SpendContext, pool::View};
        use std::io::Error;
        let Some(rules) = self.config.params.evm_pq_launch else { return Ok(None) };
        let before = self.pq_publication()?;
        let (generation, import_epoch, tip, daa) = before;
        if daa < rules.activation_daa { return Ok(None) }
        let genesis = self.config.params.genesis.hash;
        let falcon = rules.falcon;
        if falcon.is_some_and(|s| s.genesis != genesis || !s.valid(rules.activation_daa)) {
            return Err(Error::other("invalid selected Falcon schedule"));
        }
        let contexts = self.read_holder_state(tip, |state, _| {
            state.last_point().filter(|p| p.block == tip && p.daa_score <= daa)
                .ok_or_else(|| Error::other("missing PQ state at selected parent"))?;
            let registry = state.kernel_route().ok_or_else(|| Error::other("missing PQ registry"))?;
            let normal_active = kaspa_consensus_core::pq_accounts::wallet::Freeze::normal_active(registry, &rules, daa)?;
            owners.iter().map(|&(owner, sender)| {
                Ok(registry.evm_binding(owner, sender, falcon)?.map(|(policy, falcon_key)| SpendContext {
                    falcon, falcon_key, genesis,
                    chain_id: kaspa_consensus_core::evm::EVM_CHAIN_ID, daa, sender, policy, normal_active,
                }))
            }).collect::<std::io::Result<Vec<_>>>()
        })?;
        if self.pq_publication()? != before { return Err(std::io::ErrorKind::WouldBlock.into()) }
        Ok(Some(View { generation, import_epoch, tip, daa, contexts }))
    }

    fn pq_evm_pool_current(&self, view: &kaspa_consensus_core::pq_accounts::pool::View) -> bool {
        self.pq_publication().ok() == Some((view.generation, view.import_epoch, view.tip, view.daa))
    }

    fn palw_exec_tx_live_claims(&self, tip: BlockHash) -> std::io::Result<(u64, BlockHash, Vec<BlockHash>)> {
        self.read_holder_state(tip, |state, _| {
            let point = state.last_point().filter(|p| p.block == tip).ok_or_else(|| std::io::Error::other("missing selected state"))?;
            let profile = self.config.params.palw_tx_profile_at(point.daa_score)
                .ok_or_else(|| std::io::Error::other("inactive isolated TX profile"))?;
            Ok((point.daa_score, profile.id(), state.exec_tx_budget_claims_bounded(256)?))
        })
    }

    fn palw_exec_tx_budget(&self, tip: BlockHash, claim: BlockHash)
        -> std::io::Result<(u64, Option<kaspa_consensus_core::palw_state_v2::exec_carrier::tx_budget::BudgetView>)> {
        self.read_holder_state(tip, |state, _| {
            let point = state.last_point().filter(|p| p.block == tip).ok_or_else(|| std::io::Error::other("missing selected state"))?;
            let Some(policy) = self.config.params.palw_winner_schedule_policy().filter(|p| point.daa_score >= p.activation_daa)
                else {return Ok((point.daa_score,None))};
            Ok((point.daa_score,state.exec_tx_budget(claim, &policy)?))
        })
    }

    fn palw_exec_credit_state(&self, tip: BlockHash, work: BlockHash)
        -> std::io::Result<(u64, Option<kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::ExecCreditLifecycleStateV1>)> {
        self.read_holder_state(tip, |state, _| {
            let point = state.last_point().filter(|p| p.block == tip).ok_or_else(|| std::io::Error::other("missing selected state"))?;
            Ok((point.daa_score, state.exec_credit_state(work, point.daa_score)))
        })
    }

    fn palw_tb1_check_exec_draft(
        &self, tip: BlockHash, source_parent: BlockHash, candidate_daa: u64, payload: &[u8],
    ) -> std::io::Result<(u64, BlockHash, BlockHash, u8)> {
        use kaspa_consensus_core::palw_tb1::{
            exec_close_carrier::ExecCloseCarrier, exec_registration::ExecRegistrationProfile,
            moe2_exec_close::{check_quote_window, check_registered_quote}, panel_policy::public_panel_policy,
        };
        use kaspa_consensus_core::{palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2,
            palw_state_proof_v1::state_root_of_pinned_header_v1};
        use std::io::Error;
        let params = &self.config.params;
        let close = ExecCloseCarrier::decode(payload, 1, params.max_block_mass as usize)
            .map_err(|e| Error::other(format!("invalid singleton EXEC draft: {e:?}")))?;
        let actual_parent = self.get_ghostdag_data(tip).map_err(Error::other)?.selected_parent;
        let header = self.get_header(tip).map_err(Error::other)?;
        if actual_parent != source_parent || header.daa_score >= close.closure.round.release_from_daa
            || candidate_daa < header.daa_score || !close.closure.round.accepts_exec_close_at(close.closure.round.close_blue_score, candidate_daa)
        {
            return Err(Error::other("EXEC draft is outside the selected parent or close window"));
        }
        let policy = public_panel_policy(params, candidate_daa)?;
        if policy.max_originals < 2 || policy.seats != 1 {
            return Err(Error::other("selected PANEL profile does not allow shared EXEC"));
        }
        self.read_holder_state(tip, |state, _| {
            let epoch = state.tb1_common_prepared_epoch(close.preparation)?.ok_or_else(|| Error::other("missing selected common PREPARED"))?;
            let rounds = state.tb1_prepared_mining_pair(close.preparation, tip)?.ok_or_else(|| Error::other("missing qualified EXEC round"))?;
            if close.qualified_rounds.as_bytes() != rounds.commitment()
                || close.closure.round.id() != rounds.exec().id()
                || close.closure.qual_root != rounds.exec_qual()
                || close.closure.policy_root != epoch.plan.rounds[0].freeze_policy.as_bytes()
                || !self.is_chain_ancestor_of(close.preparation, tip).map_err(Error::other)?
            {
                return Err(Error::other("EXEC draft differs from the selected qualification"));
            }
            if epoch.has_selected_joint() {
                self.with_gc2_candidate_clock(tip, |blue, daa| {
                    if daa != candidate_daa {return Err(std::io::ErrorKind::WouldBlock.into());}
                    let due = kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::paid_close::review(
                        params, state, self, &epoch, close.preparation, tip, blue, daa, None)?;
                    if !due {return Err(std::io::ErrorKind::WouldBlock.into());}
                    Ok(())
                })?;
            } else {
                if !close.closure.round.registration_open_at(header.blue_score,header.daa_score) {
                    return Err(Error::other("EXEC draft outside original registration window"));
                }
                kaspa_consensus_core::palw_tb1::common_role::handover::generation::receipt::check_paid(
                    params, state, &epoch, rounds.exec().close_blue_score, candidate_daa,
                )?;
            }
            let prep_parent = self.get_ghostdag_data(close.preparation).map_err(Error::other)?.selected_parent;
            let prep_header = self.get_header(close.preparation).map_err(Error::other)?;
            let (_, prepared) = self.virtual_processor.palw_v2_state_at(prep_parent)
                .ok_or_else(|| Error::other("missing selected prepared funding ledger"))?;
            let opening = PalwCommittedOpeningV2::of(&prepared, params).ok_or_else(|| Error::other("missing prepared state opening"))?;
            if opening.committed_root() != state_root_of_pinned_header_v1(&prep_header, close.preparation).map_err(Error::other)? {
                return Err(Error::other("prepared funding ledger disagrees with the committed state"));
            }
            let rows = close.verify_records(tip, close.closure.commitment(tip), |quote| {
                prepared.bond(&quote.funding_bond).map(|row| row.pubkey.as_slice())
            }).map_err(|e| Error::other(format!("invalid EXEC draft signatures: {e:?}")))?;
            let (slot, row) = rows.into_iter().next().ok_or_else(|| Error::other("missing signed EXEC row"))?;
            let ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. } = row.profile else {
                return Err(Error::other("shared EXEC requires paid HEX64 registration"));
            };
            if !row.ticket_qualified_panel || row.deferred_award.is_none() {
                return Err(Error::other("shared EXEC requires a signed deadline calendar"));
            }
            let quote = row.quote.ok_or_else(|| Error::other("missing signed EXEC funding quote"))?;
            let class = prepared.class(&row.class_id).ok_or_else(|| Error::other("missing prepared model registration"))?;
            check_quote_window(&quote, prep_parent, prep_header.daa_score)?;
            check_registered_quote(&quote, class.artifact_root, class.registered_daa)?;
            Ok((slot, Hash64::from_bytes(row.key), descriptor, policy.max_originals))
        })
    }

    fn palw_tb1_key_binding_preview(&self, tip: BlockHash, daa: u64, blue: Option<u64>, payload: &[u8]) -> std::io::Result<(u64, BlockHash)> {
        use kaspa_consensus_core::{palw_attempt_v2::palw_network_domain_v2_for,
            palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2};
        use std::io::{Error, ErrorKind};
        self.read_funded_tb1_state(tip, |state, unspent| {
            let point = state.last_point().filter(|p| p.block == tip && p.daa_score <= daa)
                .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "key registration review differs from selected tip"))?;
            let params = &self.config.params;
            if !params.palw_tb1_common_roles_active_at(daa) {
                return Err(Error::new(ErrorKind::InvalidInput, "inactive common TB1 roles"));
            }
            let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
            use kaspa_consensus_core::palw_tb1::{common_keys::{EVENT_TAG, SCHEDULE_TAG, SPLIT_TAG}, split_contract};
            if (payload.starts_with(SPLIT_TAG) || payload.starts_with(EVENT_TAG) || payload.starts_with(SCHEDULE_TAG))
                && (!split_contract::active(params, daa) || !split_contract::on_held_history(params, self, tip)?) {
                return Err(Error::new(ErrorKind::InvalidInput, "TB1 split window outside its adopted history"));
            }
            let verified = self.virtual_processor.tb1_verify_key_binding_at(payload, state, network, daa)?;
            let binding = verified.binding();
            tb1_binding_candidate(blue, daa, |candidate| {
                kaspa_consensus_core::palw_tb1::common_rebootstrap::calendar::binding_window(
                    params, state, binding.assignment, binding.seat, candidate,
                )
            })?;
            if !state.tb1_mining_duty_backed(binding.assignment, usize::from(binding.seat), daa, unspent).map_err(Error::other)? {
                return Err(Error::new(ErrorKind::InvalidInput, "selected duty has no funded service lot"));
            }
            let opening = PalwCommittedOpeningV2::of(state, params)
                .ok_or_else(|| Error::new(ErrorKind::InvalidData, "missing TB1 key registration parent opening"))?;
            Ok((point.daa_score, opening.committed_root()))
        })
    }

    fn palw_tb1_successor_schedule_review(
        &self, tip: BlockHash, assignment: BlockHash, proposal: &[u8],
    ) -> std::io::Result<(u64, BlockHash, Vec<u8>, serde_json::Value)> {
        use kaspa_consensus_core::palw_tb1::split_contract::{self, default_schedule::{self, DefaultScheduleProposal, PROPOSAL_BYTES}};
        use std::io::{Error, ErrorKind};
        if !proposal.is_empty() && proposal.len() != PROPOSAL_BYTES {
            return Err(Error::new(ErrorKind::InvalidInput, "successor proposal has a different wire extent"));
        }
        let requested: Option<DefaultScheduleProposal> = if proposal.is_empty() { None } else { Some(borsh::from_slice(proposal)?) };
        self.virtual_processor.gc2_checked_history_read_v1(|| {
            if self.get_sink() != tip {
                return Err(Error::new(ErrorKind::WouldBlock, "successor proposal review requires the current selected tip"));
            }
            if !split_contract::on_held_history(&self.config.params, self, tip)? {
                return Err(Error::new(ErrorKind::InvalidInput, "successor proposal is outside its adopted isolated history"));
            }
            let parent = self.get_selected_parent_hash(tip).map_err(ConsensusError::into_history_io_v1)?;
            let mut result = None;
            self.palw_gc2_read_parent_state_v1(tip, tip, &mut |state| {
                let point = state.last_point().filter(|point| point.block == parent)
                    .ok_or_else(|| Error::new(ErrorKind::InvalidData, "committed successor proposal state has a different parent"))?;
                if result.is_some() {
                    return Err(Error::new(ErrorKind::InvalidData, "duplicate committed successor proposal state"));
                }
                let enrolled = state.tb1_successor_proposal(assignment)?;
                let selected = match requested.as_ref().or(enrolled.as_ref()) {
                    Some(proposal) => proposal.clone(),
                    None => default_schedule::derive(&self.config.params, state, assignment, point.daa_score)?,
                };
                if !self.palw_gc2_checked_ancestor_v1(selected.source_parent, parent)? {
                    return Err(Error::new(ErrorKind::InvalidInput, "successor proposal source is no longer a selected ancestor"));
                }
                let source = if enrolled.is_none() && selected.source_parent != point.block {
                    Some(self.virtual_processor.palw_historical_state_checked_v1(selected.source_parent)?)
                } else { None };
                let details = split_contract::proposal_signing_terms_details(
                    &self.config.params, state, assignment, point.daa_score, &selected,
                    source.as_ref().map(|owner| &**owner.state()),
                );
                if let Some(owner) = &source { self.virtual_processor.check_palw_historical_state_v1(owner)?; }
                result = Some((point.daa_score, parent, borsh::to_vec(&selected)?, details?));
                Ok(())
            })?;
            if self.get_sink() != tip {
                return Err(Error::new(ErrorKind::WouldBlock, "selected tip changed during successor proposal review"));
            }
            result.ok_or_else(|| Error::new(ErrorKind::WouldBlock, "committed successor proposal state unavailable"))
        })
    }

    fn palw_gc2_capacity_adoption_review_v1(
        &self, tip: BlockHash, descriptor: &[u8],
    ) -> std::io::Result<(u64, serde_json::Value)> {
        use crate::model::stores::virtual_state::VirtualStateStoreReader;
        use kaspa_consensus_core::{
            palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2,
            palw_gc2::capacity_v1::{self, IsolatedCapacityV1, MAX_BYTES},
        };
        use std::io::{Error, ErrorKind};
        if descriptor.len() > MAX_BYTES {
            return Err(Error::new(ErrorKind::InvalidInput, "capacity review descriptor exceeds its native bound"));
        }
        let candidate = if descriptor.is_empty() { None } else { Some(IsolatedCapacityV1::from_bytes(descriptor)?) };
        let params = &self.config.params;
        let installed = params.isolated_gc2_profile()
            .filter(|profile| params.is_paid_devnet() && profile.manifest().version == 2 && profile.public_activation().is_none())
            .ok_or_else(|| Error::new(ErrorKind::Unsupported, "capacity review requires isolated paid P2"))?;
        // Validate the same installation path on a disposable configuration.
        // install_gc2_capacity retains and validates the exact predecessor;
        // an already installed, different descriptor cannot be replaced.
        let mut prospective = params.clone();
        if let Some(capacity) = candidate {
            prospective.install_gc2_capacity(capacity).map_err(Error::other)?;
        }
        let publication_before = self.lkg_virtual_state.load_versioned().0;
        let result = self.virtual_processor.gc2_checked_history_read_v1(|| self.read_holder_state(tip, |state, _| {
            if state.last_point().is_none_or(|point| point.block != tip) {
                return Err(Error::new(ErrorKind::WouldBlock, "capacity review source is not the actual selected parent"));
            }
            let opening = PalwCommittedOpeningV2::of(state, params)
                .ok_or_else(|| Error::new(ErrorKind::InvalidData, "capacity review committed opening unavailable"))?;
            let committed = opening.committed_root();
            let captured = {
                let stores = self.virtual_stores.read();
                let current = stores.state.get().map_err(reader_store_io_error)?;
                stores.state.checked_funding_parent(&current, Some(installed), tip, || committed)
                    .map_err(reader_store_io_error)?;
                current
            };
            let next_daa = captured.daa_score;
            let next_blue = captured.ghostdag_data.blue_score;
            // Reuse the strict native template/bootstrap/import check. No
            // synthetic child or proof-only block is created by this read.
            let import_epoch = self.virtual_processor.palw_producer_context_v1(tip, next_daa, committed)
                .map_err(Error::other)?;
            let details = capacity_v1::review_adoption_parent_v1(state, tip, next_daa, candidate.as_ref())?;
            let actual_resource_usage = kaspa_consensus_core::palw_state_v2::fast_cycle::native_capacity_review_v1(
                params, self, state, next_daa,
            )?;
            let view = serde_json::json!({
                "schema": "misaka.gc2.capacity-adoption-review.v1",
                "point": tip, "sourceCommittedRoot": committed,
                "genesis": params.genesis.hash,
                "currentParamsId": params.consensus_params_id(),
                "currentScheduleId": params.consensus_schedule_id(),
                "prospectiveParamsId": prospective.consensus_params_id(),
                "prospectiveScheduleId": prospective.consensus_schedule_id(),
                "installedCapacityId": installed.capacity().map(|capacity| capacity.id()).transpose()?,
                "nextTemplateContext": {"selectedParent": tip, "daaScore": next_daa, "blueScore": next_blue},
                "nativeImportEpoch": import_epoch,
                "details": details, "actualResourceUsage": actual_resource_usage, "readOnly": true, "activated": false,
                "qualification": "Current native preparation only; the first active child must still pass the ordinary fold."
            });
            let stores = self.virtual_stores.read();
            let after = stores.state.get().map_err(reader_store_io_error)?;
            if !Arc::ptr_eq(&captured, &after) {
                return Err(Error::new(ErrorKind::WouldBlock, "capacity review virtual context changed"));
            }
            stores.state.checked_funding_parent(&after, Some(installed), tip, || committed)
                .map_err(reader_store_io_error)?;
            Ok((next_daa, view))
        }));
        if publication_before != self.lkg_virtual_state.load_versioned().0 {
            return Err(Error::new(ErrorKind::WouldBlock, "capacity review selected publication changed"));
        }
        result
    }

    fn palw_gc2_work_proposal(
        &self, selected_header: BlockHash, state_point: BlockHash, close: BlockHash, slot: u64, reservation: BlockHash,
    ) -> std::io::Result<kaspa_consensus_core::palw_gc2::runtime::WorkProposalV1> {
        self.with_gc2_candidate_clock(selected_header, |_, _| {
            self.virtual_processor.gc2_work_proposal_v1(selected_header, state_point, close, slot, reservation)
        })
    }

    fn palw_gc2_selected_calendar_quote(&self, tip: BlockHash, anchor: BlockHash, accepted_daa: u64, version: u16, request: &[u8])
        -> std::io::Result<(u64, Hash64, bool, kaspa_consensus_core::palw_gc2::selected_calendar::SelectedAllocation, Option<(u64, u64, bool)>)> {
        use kaspa_consensus_core::palw_state_v2::{
            gc2_dealer_funding::{FundingPolicy, StageWindow}, gc2_dealer_reader::DealerGrant, gc2_dealer_lifecycle::selected_history,
        };
        use std::io::{Error, ErrorKind};
        // Each decoded field has fixed extent. Fee inputs, consent signatures and keys for signing are absent.
        if request.len() > 24 * 1024 { return Err(ErrorKind::InvalidInput.into()); }
        let (grant, policy, windows): (DealerGrant, FundingPolicy, [StageWindow; 7]) = borsh::from_slice(request)?;
        let review = |clock: Option<(u64, u64)>| self.virtual_processor.gc2_checked_history_read_v1(|| self.read_holder_state(tip, |state, _| {
            let point = state.last_point().filter(|p| p.block == tip)
                .ok_or_else(|| Error::new(ErrorKind::WouldBlock, "selected GC2 quote state unavailable"))?;
            let profile = self.config.params.isolated_gc2_profile_at(point.daa_score)
                .ok_or_else(|| Error::new(ErrorKind::Unsupported, "isolated GC2 profile unavailable"))?;
            let (assignment, source, _) = selected_history::quote(&self.config.params, self, state, anchor,
                accepted_daa, &grant, &policy, &windows, None, version)?;
            let adopted = if version == kaspa_consensus_core::palw_state_v2::gc2_dealer_lifecycle::plan2::EVENT_VERSION {
                // quote() verified the original and accepting cohort and their selected ancestry.
                selected_history::event_selected(&self.config.params, state, accepted_daa)?
            } else {
                selected_history::adopted_at_source(profile, self, source, accepted_daa, version)?
            };
            let candidate = clock.map(|(blue, daa)| (blue, daa, adopted && anchor == tip && daa == accepted_daa
                && blue > point.blue_score && blue < grant.exchange_from_blue && daa >= point.daa_score && daa < grant.round.release_from_daa));
            Ok((point.daa_score, profile.id(), adopted, assignment, candidate))
        }));
        if version == kaspa_consensus_core::palw_state_v2::gc2_dealer_lifecycle::plan2::EVENT_VERSION {
            self.with_gc2_candidate_clock(tip, |blue, daa| review(Some((blue, daa))))
        } else { review(None) }
    }

    fn palw_gc2_claim_service(&self, tip: BlockHash, key: BlockHash, g14: bool)
        -> std::io::Result<(u64, u64, u64, Option<(BlockHash, bool, bool)>)> {
        self.with_gc2_candidate_clock(tip, |blue, daa| self.read_holder_state(tip, |state, _| {
            let at = state.last_point().filter(|p| p.block == tip).ok_or(std::io::ErrorKind::WouldBlock)?;
            let owner = if g14 { state.gc2_conditional_g14_id(key)? } else { state.gc2_conditional_original_id(key)? };
            let result = if let Some(id) = owner {
                let open = state.gc2_selected_service_status(id)?.ok_or(std::io::ErrorKind::InvalidData)?;
                let available = open && state.gc2_conditional_service_at(id, blue, daa, if g14 { 8 } else { 7 })?;
                Some((id, open, available))
            } else { None };
            Ok((at.daa_score, blue, daa, result))
        }))
    }

    fn palw_gc2_dag_selection_v1(&self, tip: BlockHash) -> std::io::Result<(u64, String)> {
        use std::io::{Error, ErrorKind};
        let (generation, state, sidecar) = self.lkg_virtual_state.load_gc2_versioned();
        let profile = self.config.params.isolated_gc2_profile_at(state.daa_score).ok_or(ErrorKind::Unsupported)?;
        let row = sidecar.ok_or(ErrorKind::WouldBlock)?;
        if row.ledger_tip != tip { return Err(ErrorKind::WouldBlock.into()); }
        // This RPC exposes secure and confirmed heads, so a clean credit
        // index alone is insufficient during a local protection hold.
        self.read_external_publication(generation, || {
            row.check_view(profile, &state).map_err(reader_store_io_error)?;
            let header = self.get_header(tip).map_err(Error::other)?;
            let accepted = self.virtual_processor.gc2_accepted_link_checked_v1(tip)?;
            if header.gc2_extension.contract_id != profile.id() || accepted.profile() != profile.id()
                || accepted.block() != tip || accepted.effective_order() != header.gc2_extension.ordered_acceptance_root
            {
                return Err(Error::new(ErrorKind::InvalidData, "tip has no matching GC2 history"));
            }
            let stopped = self.read_holder_state(tip, |selected, _| {
                Ok(selected.gc2_consensus_fault_receipt(profile.id())?.is_some())
            })?;
            let (Some(secure), Some(confirmed)) = gc2_reportable_heads(Some(stopped), row.secure_head, row.confirmed_head()) else {
                return Err(Error::new(ErrorKind::WouldBlock, "GC2 confirmation missing or suspended by selected Court"));
            };
            // The header commits the accepted past. The virtual sidecar's order
            // belongs to the next template and may differ between peers.
            let view = serde_json::json!({
                "version": 1, "readOnly": true, "genesis": row.genesis, "profile": profile.id(),
                "tip": tip, "daa": header.daa_score, "effectiveOrderRoot": header.gc2_extension.ordered_acceptance_root,
                "certifiedIndexRoot": row.certified_index, "secureHead": secure,
                "confirmedHead": confirmed, "publication": row.generation.to_string(),
            });
            Ok((header.daa_score, view.to_string()))
        })
    }

    fn palw_gc2_conditional_status(&self, tip: BlockHash, reservation: BlockHash, blue: u64, daa: u64)
        -> std::io::Result<(u64, Option<String>)> {
        self.read_holder_state(tip, |state, _| {
            let v = kaspa_consensus_core::palw_state_v2::gc2_dealer_lifecycle::selected_history::
                conditional_status(state, tip, reservation, blue, daa)?;
            let at = state.last_point().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::WouldBlock, "no GC2 status point"))?;
            Ok((at.daa_score, v.map(|row| row.to_string())))
        })
    }

    fn palw_gc2_event_funding_review(&self, tip: BlockHash, reservation: BlockHash, expected_candidate_daa: Option<u64>)
        -> std::io::Result<(u64, u64, u64, BlockHash, BlockHash, BlockHash)> {
        self.with_gc2_candidate_clock(tip, |blue, daa| self.virtual_processor.gc2_checked_history_read_v1(|| self.read_holder_state(tip, |state, _| {
            let point = state.last_point().filter(|p| p.block == tip)
                .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::WouldBlock, "selected funding state unavailable"))?;
            if expected_candidate_daa.is_some_and(|expected| expected != daa) || blue <= point.blue_score || daa < point.daa_score {
                return Err(std::io::ErrorKind::WouldBlock.into());
            }
            let (profile, original, commitment) = kaspa_consensus_core::palw_state_v2::gc2_dealer_lifecycle::selected_history::
                review_event_funding(&self.config.params, self, state, tip, reservation, blue, daa)?;
            Ok((point.daa_score, blue, daa, profile, original, commitment))
        })))
    }

    fn palw_gc2_original_review(&self, tip: BlockHash, blue: u64, daa: u64, packet: &[u8])
        -> std::io::Result<(u64, Hash64, Hash64, [Hash64; 4])> {
        self.virtual_processor.gc2_original_review_v1(tip, blue, daa, packet)
    }

    fn palw_tb1_common_panel_intake(&self, tip: BlockHash, close: BlockHash, daa: u64, packet: &[u8])
        -> std::io::Result<kaspa_consensus_core::palw_tb1::panel_policy::SelectedPanelIntake> {
        use kaspa_consensus_core::palw_tb1::panel_policy::{SelectedPanelIntake, common_panel_intake, review_common_panel_close};
        use std::io::{Error, ErrorKind};
        self.read_holder_state(tip, |state, _| {
            let point = state.last_point().filter(|p| p.block == tip && p.daa_score <= daa)
                .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "PANEL review differs from selected tip"))?;
            let params = &self.config.params;
            let policy = params.palw_tb1_panel_policy_at(daa).ok_or_else(|| Error::new(ErrorKind::InvalidInput, "inactive PANEL policy"))?;
            let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                params.net.to_string().as_bytes(), Some(params.genesis.hash),
            ).as_bytes();
            let policy = kaspa_consensus_core::palw_tb1::panel_policy::panel_policy_for_accepted_exec(state, close, policy);
            let preimage = kaspa_consensus_core::palw_tb1::panel_policy::public_panel_policy_by_id(params, policy)?;
            let (_, target_blue, rows) = common_panel_intake(state, tip, chain, close, preimage, point.blue_score, daa)?;
            let assignments = if packet.is_empty() {
                None
            } else {
                let (signed_close, _, materials) = review_common_panel_close(state, tip, chain, policy, packet, point.blue_score, daa)?;
                if signed_close != close {
                    return Err(Error::new(ErrorKind::InvalidInput, "signed PANEL packet names a different EXEC close"));
                }
                Some(materials)
            };
            let committed_root = kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2::of(state, params)
                .ok_or_else(|| Error::new(ErrorKind::InvalidData, "missing selected PANEL state opening"))?.committed_root();
            let prep = state.tb1_exec_close_receipt(close).and_then(|r| r.preparation_for(close))
                .ok_or_else(|| Error::new(ErrorKind::InvalidData,"missing original EXEC"))?;
            let edge = if let Some(epoch) = state.tb1_common_prepared_epoch(prep)?.filter(|e| e.has_selected_joint()) {
                use kaspa_consensus_core::palw_tb1::{common_role::handover::generation::edge_contract::anchor::paid_close, panel_policy::PanelEdge};
                Some(self.with_gc2_candidate_clock(tip, |blue, next_daa| {
                    if daa != point.daa_score && daa != next_daa {return Err(ErrorKind::WouldBlock.into());}
                    let due = paid_close::review(params, state, self, &epoch, prep, tip, blue, next_daa, Some(close))?;
                    Ok(PanelEdge { floor: target_blue, blue, daa: next_daa, due })
                })?)
            } else { None };
            let target_blue = edge.filter(|e| e.due).map_or(target_blue, |e| e.blue);
            Ok(SelectedPanelIntake { tip, committed_root, tip_daa: point.daa_score, review_daa: daa, close, policy, target_blue, edge, rows, assignments })
        })
    }

    fn palw_tb1_common_recovery_preview(&self, tip: BlockHash, packet: &[u8], candidate_clock: Option<(u64, u64)>,
        funding: Option<kaspa_consensus_core::palw_state_v2::recovery_funding::Sources>)
        -> std::io::Result<(u64, BlockHash, BlockHash, Option<kaspa_consensus_core::palw_tb1::common_rebootstrap::calendar::Window>)> {
        use kaspa_consensus_core::palw_tb1::common_rebootstrap::preview_request;
        use std::io::{Error, ErrorKind};
        self.read_funded_tb1_state(tip, |state, unspent| {
            let point = state.last_point().ok_or_else(|| Error::other("missing common recovery point"))?;
            let params = &self.config.params;
            if let Some(sources) = funding {
                if !params.uses_genesis_contract() && !params.is_paid_devnet() {
                    return Err(Error::other("recovery inventory requires a new Genesis profile"));
                }
                kaspa_consensus_core::palw_state_v2::recovery_funding::check(state, &sources, &mut *unspent)?;
            }
            let (terms, approved) = preview_request(packet, params, state, candidate_clock, unspent)
                .map_err(|why| Error::new(ErrorKind::InvalidData, why))?;
            if !self.virtual_processor.tb1_recovery_anchor_at_parent(tip, terms.stable_anchor)?.1 {
                return Err(Error::new(ErrorKind::InvalidData, "common recovery anchor is not stable"));
            }
            let opening = kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2::of(state, params)
                .ok_or_else(|| Error::new(ErrorKind::InvalidData, "missing recovery parent opening"))?;
            let window = if params.palw_tb1_stage_capacity_policy().is_some_and(|p| p.authenticated_handover) {
                candidate_clock.map(|(d, b)| terms.preview_window(d, b)).transpose().map_err(Error::other)?
            } else { None };
            Ok((point.daa_score, approved, opening.committed_root(), window))
        })
    }

    fn palw_tb1_role_lease_page(&self, tip: BlockHash, from: u64, until: u64, after: Option<BlockHash>)
        -> std::io::Result<(Vec<BlockHash>, Option<BlockHash>)>
    {
        use crate::model::stores::virtual_state::VirtualStateStoreReader;
        self.read_holder_state(tip, |state, _| {
            let stores = self.virtual_stores.read();
            let current = stores.state.get().map_err(std::io::Error::other)?;
            if current.ghostdag_data.selected_parent != tip {
                return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "selected ROLE funding view changed"));
            }
            let mut funded = Vec::new();
            let next = state.visit_tb1_role_lease_page(from, until, after, |id, lease, collateral| {
                let amount = stores.selected_parent_amount(&current, &lease.funding.0).map_err(std::io::Error::other)?;
                if amount.is_some_and(|value| value >= collateral) { funded.push(id); }
                Ok(())
            })?;
            Ok((funded, next))
        })
    }

    fn palw_tb1_holder_lease(&self, tip: BlockHash, id: BlockHash)
        -> std::io::Result<Option<(kaspa_consensus_core::palw_tb1::rebootstrap::HolderLease, bool)>>
    {
        use crate::model::stores::virtual_state::VirtualStateStoreReader;
        self.read_holder_state(tip, |state, _| {
            let Some(lease) = state.tb1_holder_lease(id)? else { return Ok(None) };
            let stores = self.virtual_stores.read();
            let current = stores.state.get().map_err(std::io::Error::other)?;
            if current.ghostdag_data.selected_parent != tip {
                return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "selected funding view changed"));
            }
            let amount = stores.selected_parent_amount(&current, &lease.funding.0).map_err(std::io::Error::other)?;
            let backed = state.tb1_holder_lease_collateral(id, &lease)
                .is_some_and(|collateral| amount.is_some_and(|value| value >= collateral));
            Ok(Some((lease, backed)))
        })
    }

    fn palw_tb1_funded_reservations(&self, tip: BlockHash) -> std::io::Result<Option<Vec<[BlockHash;3]>>> {
        use crate::model::stores::virtual_state::VirtualStateStoreReader;
        self.read_holder_state(tip, |state,_| {
            let Some(receipt)=state.tb1_initial_recovery()? else {return Ok(None)};
            let daa=self.get_header(tip).map_err(std::io::Error::other)?.daa_score;
            let Some(leases)=state.tb1_recovery_lease_backing(&receipt.holders,&receipt.plan,daa)? else {return Ok(None)};
            let stores=self.virtual_stores.read();
            let current=stores.state.get().map_err(std::io::Error::other)?;
            if current.ghostdag_data.selected_parent!=tip {
                return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock,"selected funding view changed"));
            }
            let mut reservations=Vec::with_capacity(leases.len());
            for (lease,collateral) in leases {
                let amount = stores.selected_parent_amount(&current, &lease.funding.0).map_err(std::io::Error::other)?;
                if amount.is_none_or(|value| value < collateral) {return Ok(None);}
                reservations.push(lease.control_reservations);
            }
            Ok(Some(reservations))
        })
    }

    fn palw_schedule_publication(
        &self, parent: Hash64, anchor: Hash64, freeze: Hash64, certificate: Hash64, generation: u64, round: u64,
    ) -> std::io::Result<kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::PublishedSchedule> {
        self.virtual_processor.read_schedule_publication(parent, anchor, freeze, certificate, generation, round)
    }

    fn palw_preflight_common_carrier(&self, tip: BlockHash, body: &Block) -> std::io::Result<()> {
        let Some(policy) = self.virtual_processor.exec_schedule_policy_at(self.get_virtual_daa_score()) else {return Ok(())};
        if self.get_sink() != tip {return Err(std::io::ErrorKind::WouldBlock.into());}
        let anchor = {
            let _stable = self.pruning_lock.blocking_read();
            let parents = body.header.direct_parents();
            if parents.is_empty() || parents.iter().any(|p| self.ghostdag_store.get_blue_work(*p).is_err()) {
                return Err(std::io::ErrorKind::NotFound.into());
            }
            self.services.ghostdag_manager.find_selected_parent(parents.iter().copied())
        };
        self.virtual_processor.preflight_common_carrier(tip,anchor,body,&policy)
    }

    fn palw_prepare_schedule_attempt_v1(&self, template: &mut BlockTemplate) {
        let Ok((generation, parent, state)) = self.checked_sink_generation_v1() else { return };
        if template.selected_parent_hash != parent || template.block.header.daa_score != state.daa_score
            || self.is_consensus_in_transitional_ibd_state() { return; }
        self.virtual_processor.prepare_schedule_attempt_v1(template, &state, || {
            self.checked_sink_generation_v1().is_ok_and(|(now, tip, _)| now == generation && tip == parent)
                && !self.is_consensus_in_transitional_ibd_state()
        });
    }

    fn palw_schedule_signing_rounds(&self, tip: BlockHash) -> std::io::Result<Option<Vec<u64>>> {
        let Some(policy) = self.virtual_processor.exec_schedule_policy_at(self.get_virtual_daa_score()) else { return Ok(None) };
        let anchor = self.storage.ghostdag_store.get_selected_parent(tip).map_err(std::io::Error::other)?;
        let clock = |hash| self.virtual_processor.exec_rate_clock_ms(hash,&policy)
            .map_err(|error| std::io::Error::other(format!("reading SCHEDULE signing clock: {error:?}")));
        let physical = clock(anchor)?;
        let accepting = clock(tip)?;
        self.read_holder_state(tip, |state,_| {
            state.check_control_checkpoint(&self.config.params)?;
            Ok(Some(state.tb1_effective_schedule(&policy)?.signing_rounds(self.config.params.genesis.timestamp,
                physical,accepting,state.exec_slot_cursor()).unwrap_or_default()))
        })
    }

    fn palw_schedule_rate_clock_ms(&self, parent: BlockHash, daa: u64)
        -> Result<Option<u64>, kaspa_consensus_core::palw_state_v2::exec_carrier::LookupError>
    {
        self.virtual_processor.exec_schedule_policy_at(daa)
            .map(|policy| self.virtual_processor.exec_rate_clock_ms(parent, &policy)).transpose()
    }

    fn palw_tb1_short_freeze(&self, tip: BlockHash, round: BlockHash) -> std::io::Result<Option<[BlockHash; 3]>> {
        self.read_holder_state(tip, |state, _| state.tb1_short_freeze(round))
    }

    fn palw_tb1_open_role_freeze(&self, tip: BlockHash, round: BlockHash)
        -> std::io::Result<Option<(kaspa_consensus_core::palw_tb1::common_role::CommonRoleFreeze, usize)>> {
        self.read_holder_state(tip, |state, limit| {
            if state.tb1_common_role_assignment(round)?.is_some() { return Ok(None); }
            Ok(state.tb1_common_role_freeze(round)?.map(|freeze| (freeze, limit)))
        })
    }

    fn palw_schedule_reservation_preview(&self, tip: BlockHash, packet: &[u8]) -> std::io::Result<Option<(BlockHash, BlockHash)>> {
        use kaspa_consensus_core::palw_state_v2::exec_carrier::control::{ReserveOpening, eligible_slots};
        use kaspa_consensus_core::pq_accounts::auth_limits::with_schedule_opening_preview;
        // Quote the mandatory holder input together with the exact roster
        // reads. Admission checks the original paid control and mergeset.
        let params = &self.config.params;
        let Some(policy) = params.palw_winner_schedule_policy() else { return Ok(None) };
        if params.palw_tx_profile.is_some() {
            // A merge can advance blue by more than one and expire the credit
            // at its actual child DAA. Never price a hypothetical parent + 1.
            return self.with_gc2_candidate_clock(tip, |blue, daa| {
                if params.palw_active_exec_schedule_at(daa) != Some(policy)
                    || params.palw_tx_profile_at(daa).is_none_or(|p| !p.matches_schedule(&policy))
                {
                    return Ok(None);
                }
                self.read_holder_state(tip, |state, _| {
                    let p = state.last_point().filter(|p| p.block == tip).ok_or(std::io::ErrorKind::WouldBlock)?;
                    if blue <= p.blue_score || daa < p.daa_score { return Err(std::io::ErrorKind::WouldBlock.into()); }
                    if p.daa_score < policy.activation_daa || !state.has_schedule_anchor(policy.plan_anchor) { return Ok(None); }
                    let opening = ReserveOpening::decode(packet, &policy)?;
                    if !state.can_reserve_schedule(&opening, &policy, daa, params.palw_current_protocol_cut()) { return Ok(None); }
                    let elapsed = self.virtual_processor.exec_rate_clock_ms(tip, &policy)
                        .map_err(|e| std::io::Error::other(format!("reading reservation clock: {e:?}")))?;
                    let meter = self.services.transaction_validator.source_auth_meter(daa);
                    let Ok(quote) = with_schedule_opening_preview(meter, packet, || {
                        opening.preview_tx_at(self, tip, (blue, daa), state, &policy, elapsed)
                    }) else { return Ok(None) };
                    let Some(assignment) = quote? else { return Ok(None) };
                    if !self.palw_schedule_service_backed(tip, assignment)?
                        || eligible_slots(self, tip, state, &opening.freeze, &policy)?.len() < opening.credits.len()
                    {
                        return Ok(None);
                    }
                    Ok(Some((assignment, opening.commitment()?)))
                })
            });
        }
        // A V1 opening also pays the native fee even if an expired
        // permit creates no reservation. Price it at the actual child.
        self.with_gc2_candidate_clock(tip, |blue, daa| self.read_holder_state(tip, |state, _| {
            let p = state.last_point().filter(|p| p.block == tip).ok_or(std::io::ErrorKind::WouldBlock)?;
            if blue <= p.blue_score || daa < p.daa_score { return Err(std::io::ErrorKind::WouldBlock.into()); }
            let opening = ReserveOpening::decode(packet, &policy)?;
            let meter = self.services.transaction_validator.source_auth_meter(daa);
            let Ok(quote) = with_schedule_opening_preview(meter, packet, || opening.preview_reservation(self, tip, blue, state, &policy))
                else { return Ok(None) };
            let Some(assignment) = quote? else { return Ok(None) };
            if !self.palw_schedule_service_backed(tip, assignment)?
                || eligible_slots(self, tip, state, &opening.freeze, &policy)?.len() < opening.credits.len()
                || !state.can_reserve_schedule(&opening, &policy, daa, params.palw_current_protocol_cut()) {
                return Ok(None);
            }
            Ok(Some((assignment, opening.commitment()?)))
        }))
    }

    fn palw_retained_schedule_slot(&self, tip: BlockHash, generation: u64, round: u64, slot: u64)
        -> std::io::Result<(u64, Option<kaspa_consensus_core::palw_state_v2::exec_carrier::ScheduleSlotView>)> {
        self.read_holder_state(tip, |state, _| {
            let daa = state.last_point().filter(|p| p.block == tip).ok_or_else(|| std::io::Error::other("missing selected state"))?.daa_score;
            let Some(policy) = self.config.params.palw_winner_schedule_policy().filter(|p| daa >= p.activation_daa)
                else { return Ok((daa, None)) };
            Ok((daa, state.observed_schedule_slot(generation, round, slot, &policy)?))
        })
    }

    fn palw_tb1_check_conflict_packet(&self, tip: BlockHash, packet: &[u8]) -> std::io::Result<Option<(BlockHash, u8)>> {
        let daa = self.get_virtual_daa_score();
        self.read_holder_state(tip, |state, _| {
            self.virtual_processor.check_tb1_conflict_at(state, tip, daa, packet)
        })
    }

    fn palw_tb1_conflict_funding_preview(&self, tip: BlockHash, packet: &[u8]) -> std::io::Result<Option<(BlockHash, u8)>> {
        if !kaspa_consensus_core::palw_tb1::release_batch_carrier::common_conflict::is_schedule_evidence(packet) {
            return self.palw_tb1_check_conflict_packet(tip, packet);
        }
        self.with_gc2_candidate_clock(tip, |blue, daa| self.read_holder_state(tip, |state, _| {
            let p = state.last_point().filter(|p| p.block == tip).ok_or(std::io::ErrorKind::WouldBlock)?;
            if blue <= p.blue_score || daa < p.daa_score { return Err(std::io::ErrorKind::WouldBlock.into()); }
            if let Some(mut meter) = self.services.transaction_validator.source_auth_meter(daa)
                && !meter.preview_conflict_fee_v1(state, packet)?
            {
                return Ok(None);
            }
            self.virtual_processor.check_tb1_conflict_at(state, tip, daa, packet)
        }))
    }

    fn palw_tb1_check_duty_key_packet(&self, tip: BlockHash, assignment: BlockHash, seat: u8, packet: &[u8]) -> std::io::Result<bool> {
        let params = &self.config.params;
        let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        // A merge can change either candidate score without replacing the
        // selected parent. Recheck the same window as the CLI before funding.
        self.with_gc2_candidate_clock(tip, |blue, daa| self.read_funded_tb1_state(tip, |state, unspent| {
            if seat >= 4 || !params.palw_tb1_common_roles_active_at(daa)
                || state.tb1_common_duty_keys(assignment,seat)?.is_some()
                || !state.tb1_mining_duty_backed(assignment,usize::from(seat),daa,unspent).map_err(std::io::Error::other)? {
                return Ok(false);
            }
            use kaspa_consensus_core::palw_tb1::{common_keys::{EVENT_TAG, SCHEDULE_TAG, SPLIT_TAG}, split_contract};
            if (packet.starts_with(SPLIT_TAG) || packet.starts_with(EVENT_TAG) || packet.starts_with(SCHEDULE_TAG))
                && (!split_contract::active(params, daa) || !split_contract::on_held_history(params, self, tip)?) { return Ok(false); }
            let keys = self.virtual_processor.tb1_verify_key_binding_at(packet, state, network, daa)?;
            if keys.binding().assignment != assignment || keys.binding().seat != seat {
                return Ok(false);
            }
            tb1_binding_candidate(Some(blue), daa, |candidate| {
                kaspa_consensus_core::palw_tb1::common_rebootstrap::calendar::binding_window(
                    params, state, assignment, seat, candidate,
                )
            })?;
            Ok(true)
        }))
    }

    fn palw_tb1_selected_exec_clock(&self, tip: BlockHash, preparation: BlockHash)
        -> std::io::Result<kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::paid_close::ExecEdge> {
        use kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::paid_close;
        let missing = || std::io::Error::new(std::io::ErrorKind::InvalidData, "missing selected EXEC preparation");
        self.with_gc2_candidate_clock(tip, |blue, daa| self.read_holder_state(tip, |state, _| {
            let point = state.last_point().filter(|p| p.block == tip).ok_or_else(missing)?;
            let epoch = state.tb1_common_prepared_epoch(preparation)?.filter(|e| e.has_selected_joint()).ok_or_else(missing)?;
            let pair = state.tb1_prepared_mining_pair(preparation, tip)?.ok_or_else(missing)?;
            let source = self.get_selected_parent_hash(tip).map_err(ConsensusError::into_history_io_v1)?;
            let due = paid_close::review(&self.config.params, state, self, &epoch, preparation, tip, blue, daa, None)?;
            Ok(paid_close::ExecEdge {
                tip, source, preparation, assignment: epoch.assignment, qualification: Hash64::from_bytes(pair.commitment()),
                tip_daa: point.daa_score, blue, daa, due,
            })
        }))
    }

    fn palw_tb1_original_clock(&self, tip: BlockHash, close: BlockHash, slot: u64)
        -> std::io::Result<kaspa_consensus_core::palw_tb1::qf1_original_carrier::clock::Review> {
        use kaspa_consensus_core::palw_tb1::qf1_original_carrier::clock;
        self.with_gc2_candidate_clock(tip, |blue, daa| self.read_holder_state(tip, |state, _| {
            if state.last_point().is_none_or(|p| p.block != tip) || state.tb1_exec_certificate(close).is_none() {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            let body = match state.qf1_retained_source_body(close)? {
                Some(body) => body,
                None => self.get_block(close).map_err(std::io::Error::other)?,
            };
            if body.hash() != close { return Err(std::io::ErrorKind::InvalidData.into()); }
            clock::review(&self.config.params, state, self, &body, slot, blue, daa)
        }))
    }

    fn palw_tb1_follow_clock(&self, tip: BlockHash, close: BlockHash, slot: u64, claim: BlockHash, final_stage: bool)
        -> std::io::Result<kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::paid_close::FollowClock> {
        use kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::{
            anchor::paid_close::{self, Timing}, follow::Stage,
        };
        let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "no selected paid follow-up");
        self.with_gc2_candidate_clock(tip, |blue, daa| self.read_holder_state(tip, |state, _| {
            let point = state.last_point().filter(|p| p.block == tip).ok_or_else(bad)?;
            let draw = state.qf1_panel_draw(claim).ok_or_else(bad)?;
            if !state.qf1_panel_intake_slot_matches(close, slot, claim, draw.original_block) { return Err(bad()); }
            let body = match state.qf1_retained_source_body(close)? {
                Some(body) => body,
                None => self.get_block(close).map_err(std::io::Error::other)?,
            };
            if body.hash() != close { return Err(bad()); }
            let stage = if final_stage { Stage::Final } else { Stage::G14 };
            let edge = match paid_close::scheduled(&self.config.params, state, self, &body, claim, slot, blue, daa, stage)? {
                Timing::Due(edge) => Some(edge),
                Timing::BeforeSlot => None,
                Timing::Legacy => return Err(bad()),
            };
            Ok(paid_close::FollowClock {
                tip, source: self.get_selected_parent_hash(tip).map_err(ConsensusError::into_history_io_v1)?,
                tip_daa: point.daa_score, blue, daa, close, slot, claim, original: draw.original_block,
                panel: draw.certificate, approval: state.qf1_panel_approval_block(claim), edge,
            })
        }))
    }

    fn palw_tb1_candidate_clock(&self, tip: BlockHash) -> std::io::Result<(u64, u64)> {
        self.with_gc2_candidate_clock(tip, |blue, daa| Ok((blue, daa)))
    }

    fn palw_tb1_role_freeze_payload(&self, tip: BlockHash, assignment: BlockHash,
        initial_terms: Option<&kaspa_consensus_core::palw_tb1::common_role::CommonRoleTerms>) -> std::io::Result<Option<Vec<u8>>> {
        use kaspa_consensus_core::palw_tb1::{common_role::{CommonRoleFreeze, RoleSource}, vss_public::successor_ready::selected_role_ready_cut};
        let Some(RoleSource::Common(epoch)) = self.palw_tb1_role_source(tip)? else { return Ok(None) };
        if epoch.assignment != assignment { return Ok(None); }
        let source = RoleSource::Common(epoch);
        let schedule = source.schedule();
        let blue = self.get_header_blue_score(tip).map_err(std::io::Error::other)?;
        use kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::role_lock;
        let edge = self.palw_tb1_edge_projection(tip, assignment)?;
        self.with_gc2_candidate_clock(tip, |candidate_blue, daa| {
            let (preview,legacy) = if let Some(view) = &edge {
                if view.next_role_clock(self)? != Some((candidate_blue,daa,
                    kaspa_consensus_core::palw_tb1::common_role::handover::generation::selected_edges::Status::TimingOnly)) {
                    return Ok(None);
                }
                (Some(role_lock::Preview::read(view,self,&source,candidate_blue,daa)?),None)
            } else {
                if !schedule.accepts_role_freeze_at(candidate_blue, daa) { return Ok(None); }
                let Some(ready) = selected_role_ready_cut(self, tip, blue.saturating_sub(schedule.vss_and_freeze_blue[0]))? else {return Ok(None)};
                (None,Some(ready))
            };
            self.read_funded_tb1_state(tip, |state,unspent| {
                let round = source.round();
                if state.tb1_common_role_freeze(round)?.is_some() || state.tb1_common_role_assignment(round)?.is_some() {
                    return Ok(None);
                }
                let terms = if let Some(handover) = state.tb1_common_handover(round)? {
                    let predecessor = state.tb1_common_role_freeze(handover.source_round)?.ok_or_else(|| std::io::Error::other("missing predecessor ROLE freeze"))?;
                    if handover.assignment != assignment || handover.round() != round || predecessor.id() != handover.assignment {
                        return Err(std::io::Error::other("ROLE predecessor differs from the selected handover"));
                    }
                    handover.opening.following_terms(state, handover.assignment, &predecessor.terms)?.ok_or_else(|| std::io::Error::other("invalid successor terms"))?
                } else {
                    let Some(terms) = initial_terms else {return Ok(None)};
                    terms.clone()
                };
                if let Some(candidate) = preview {
                    return candidate.payload(&self.config.params,state,&source,terms,candidate_blue,daa,unspent).map(Some);
                }
                let Some(ready) = legacy else {return Ok(None)};
                let frozen = CommonRoleFreeze::from_parent(&self.config.params, state, &source, &ready, terms,
                    BlockHash::default(), candidate_blue, daa, unspent).map_err(std::io::Error::other)?;
                let mut bytes = b"TB1CRF01".to_vec();
                bytes.extend_from_slice(ready.cut.as_byte_slice());
                borsh::to_writer(&mut bytes, &frozen.terms)?;
                Ok(Some(bytes))
            })
        })
    }

    fn palw_tb1_epoch_start_payload(&self, tip: BlockHash, assignment: BlockHash) -> std::io::Result<Option<Vec<u8>>> {
        use kaspa_consensus_core::palw_tb1::{common_role::handover::{Handover, TAG, authorization::Statement, restart}, stage_capacity::Allocation};
        self.with_gc2_candidate_clock(tip, |blue, daa| {
            self.read_funded_tb1_state(tip, |state, unspent| {
                if state.last_point().is_none_or(|point| point.block != tip) { return Ok(None); }
                let Some(parent_authority) = state.tb1_cohort_authority(assignment)? else {return Ok(None)};
                let Some([successor,authority,_]) = state.tb1_cohort_successor(parent_authority)? else {return Ok(None)};
                let (statement,opening) = Statement::certified_opening(&self.config.params,state,authority)?;
                if statement.parent_assignment != assignment || statement.freeze != successor {return Ok(None);}
                let mut bytes = TAG.to_vec();
                bytes.extend_from_slice(statement.role_round.as_byte_slice());
                borsh::to_writer(&mut bytes,&opening)?;
                let Some(receipt) = Handover::open(state,BlockHash::default(),tip,blue,daa,&bytes)? else {return Ok(None)};
                let Some(duty) = state.tb1_common_service_duty(successor).map_err(std::io::Error::other)? else {return Ok(None)};
                // A retained certificate authenticates the original plan. After an
                // outage any of the four service lots may no longer be backed.
                // Check them against the same selected parent as the receipt.
                let Some(permit) = restart::ledger::admission(&self.config.params, state, &statement, daa)? else { return Ok(None) };
                if receipt.assignment != successor || receipt.epoch_number != statement.generation
                    || !restart::all_seats_backed(|seat| {
                        state.tb1_mining_duty_backed(successor, seat, daa, &mut *unspent).map_err(std::io::Error::other)
                    })? {
                    return Ok(None);
                }
                let Some(allocation) = Allocation::check(
                    &self.config.params, state, successor, &receipt.plan, blue, daa, duty.evidence_until_exclusive,
                )? else { return Ok(None) };
                if !allocation.start_fits(&self.config.params, state, &permit)? { return Ok(None); }
                Ok(Some(bytes))
            })
        })
    }

    fn palw_tb1_verify_common_share(&self, tip: BlockHash, assignment: BlockHash, purpose: kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose,
        close: BlockHash, seat: usize, packet: &[u8]) -> std::io::Result<()> {
        self.read_holder_state(tip, |state, _| kaspa_consensus_core::palw_tb1::release_batch_carrier::verify_common_share(
            &self.config.params, state, assignment, purpose, close, seat, packet))
    }

    fn palw_tb1_service_permits(&self, tip: BlockHash, assignment: BlockHash, purpose: kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose,
        service: kaspa_consensus_core::palw_tb1::split_windows::Service, daa: u64) -> std::io::Result<bool> {
        use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose;
        self.read_holder_state(tip, |state, _| {
            let parent = state.last_point().filter(|p| p.block == tip).ok_or(std::io::ErrorKind::WouldBlock)?;
            use kaspa_consensus_core::palw_tb1::common_role::handover::generation::receipt;
            let permits = |blue, daa| -> std::io::Result<bool> {
                Ok(receipt::permits(&self.config.params, state, assignment, purpose, service, blue, daa)?
                    && state.tb1_service_permits_at(assignment, purpose, service, blue, daa)?)
            };
            let event = purpose != RecoveryPurpose::Role && state.tb1_event_service(assignment)?;
            if !event && !receipt::active(&self.config.params, state, assignment)? {
                let blue = parent.blue_score.checked_add(1).ok_or(std::io::ErrorKind::InvalidData)?;
                return permits(blue, daa);
            }
            let before = self.lkg_virtual_state.load();
            // Fixed-contract funding queries both signing and carriage.
            // Preserve both subwindows when the candidate skips DAA values.
            if before.ghostdag_data.selected_parent != tip || (daa != before.daa_score && (event || daa != parent.daa_score)) {
                return Ok(false);
            }
            let allowed = (event || state.tb1_service_permits_at(assignment, purpose, service, before.ghostdag_data.blue_score, parent.daa_score)?)
                && permits(before.ghostdag_data.blue_score, before.daa_score)?;
            let after = self.lkg_virtual_state.load();
            Ok(allowed && before.parents == after.parents && before.daa_score == after.daa_score
                && before.ghostdag_data.blue_score == after.ghostdag_data.blue_score)
        })
    }

    fn palw_tb1_assemble_release_batch(&self, tip: BlockHash, purpose: kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose,
        close: BlockHash, packets: &[Vec<u8>]) -> std::io::Result<Vec<u8>> {
        use kaspa_consensus_core::palw_tb1::{release_batch_carrier::{assemble_successor_batch_at_point, worker_service_point}, split_windows::Service};
        self.read_holder_state(tip, |state, _| {
            let before = self.lkg_virtual_state.load();
            let (blue, daa) = worker_service_point(
                &self.config.params, state, purpose, close, before.ghostdag_data.selected_parent, before.ghostdag_data.blue_score, before.daa_score,
            )?;
            let packet = assemble_successor_batch_at_point(&self.config.params, state, purpose, close, packets, Service::Release, blue, daa)?;
            let after = self.lkg_virtual_state.load();
            if before.parents != after.parents || before.daa_score != after.daa_score
                || before.ghostdag_data.blue_score != after.ghostdag_data.blue_score { return Err(std::io::ErrorKind::WouldBlock.into()); }
            Ok(packet)
        })
    }


    fn palw_tb1_event_freeze_packet(&self, tip: BlockHash, purpose: kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose,
        close: BlockHash, packets: &[Vec<u8>]) -> std::io::Result<Vec<u8>> {
        self.read_holder_state(tip, |state, _| {
            let before = self.lkg_virtual_state.load();
            if before.ghostdag_data.selected_parent != tip { return Err(std::io::ErrorKind::WouldBlock.into()); }
            let packet = kaspa_consensus_core::palw_tb1::short_freeze::ShortFreeze::prepare_event_certificate(
                &self.config.params, self, state, purpose, close, before.ghostdag_data.blue_score, before.daa_score, packets)?;
            let after = self.lkg_virtual_state.load();
            if before.parents != after.parents || before.daa_score != after.daa_score
                || before.ghostdag_data.blue_score != after.ghostdag_data.blue_score { return Err(std::io::ErrorKind::WouldBlock.into()); }
            Ok(packet)
        })
    }

    fn palw_tb1_reopen_release_batch(&self, tip: BlockHash, purpose: kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose,
        close: BlockHash, packets: &[Vec<u8>], source_block: BlockHash) -> std::io::Result<Vec<u8>> {
        use kaspa_consensus_core::palw_tb1::{release_batch_carrier::{assemble_successor_batch_at_point, worker_service_point}, split_windows::Service};
        self.read_holder_state(tip, |state, _| {
            let before = self.lkg_virtual_state.load();
            let (blue, daa) = worker_service_point(
                &self.config.params, state, purpose, close, before.ghostdag_data.selected_parent, before.ghostdag_data.blue_score, before.daa_score,
            )?;
            let header = self.get_header(source_block).map_err(|e| std::io::Error::new(std::io::ErrorKind::WouldBlock, e.to_string()))?;
            if header.hash != source_block || kaspa_consensus_core::hashing::header::hash(&header) != source_block
                || !self.is_chain_ancestor_of(source_block, tip).map_err(std::io::Error::other)?
                || !kaspa_consensus_core::palw_tb1::release_batch_carrier::release_source_permits(
                    self, state, purpose, close, &header)? {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "batch outside its signed release window"));
            }
            let packet = assemble_successor_batch_at_point(&self.config.params, state, purpose, close, packets, Service::Certificate, blue, daa)?;
            let after = self.lkg_virtual_state.load();
            if before.parents != after.parents || before.daa_score != after.daa_score
                || before.ghostdag_data.blue_score != after.ghostdag_data.blue_score { return Err(std::io::ErrorKind::WouldBlock.into()); }
            Ok(packet)
        })
    }

    fn palw_schedule_tb1_capacity(&self) -> Option<&kaspa_consensus_core::palw_tb1::stage_capacity::Policy> {
        self.config.params.palw_tb1_stage_capacity_policy()
    }

    fn palw_schedule_mass_parameters(&self) -> std::io::Result<kaspa_consensus_core::palw_native_carriage_v22::NativeCarriageMassParamsV22> {
        Ok(kaspa_consensus_core::palw_native_carriage_v22::NativeCarriageMassParamsV22::from_consensus_params(&self.config.params))
    }

    fn palw_schedule_service_backed(&self, tip: BlockHash, assignment: BlockHash) -> std::io::Result<bool> {
        self.read_funded_tb1_state(tip, |state, unspent| {
            let point = state.last_point().ok_or_else(|| std::io::Error::other("missing selected SCHEDULE duty point"))?;
            for seat in 0..4 {
                if !state.tb1_mining_duty_backed(assignment, seat, point.daa_score, &mut *unspent).map_err(std::io::Error::other)? {
                    return Ok(false);
                }
            }
            Ok(true)
        })
    }

    fn palw_tb1_prepared_mining_epoch(&self, tip: BlockHash, assignment: BlockHash)
        -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch>> {
        self.read_holder_state(tip, |state, _| {
            let Some(ready) = state.tb1_common_joint_ready(assignment)? else { return Ok(None) };
            Ok(state.tb1_common_prepared_epoch(ready.block)?
                .filter(|epoch| epoch.assignment == assignment && ready.matches_common(epoch)))
        })
    }

    fn palw_tb1_funded_mining_duty(&self, tip: BlockHash, assignment: BlockHash, seat: usize, close: BlockHash,
        purpose: kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose)
        -> std::io::Result<Option<(kaspa_consensus_core::palw_tb1::vss_public::successor_ready::CommonVssEpoch,
            kaspa_consensus_core::palw_tb1::vss_public::successor_ready::JointReadyReceipt)>> {
        use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose;
        self.read_funded_tb1_state(tip, |state, unspent| {
            let Some(point) = state.last_point() else { return Ok(None) };
            if !state.tb1_mining_duty_backed(assignment, seat, point.daa_score, unspent).map_err(std::io::Error::other)? {
                return Ok(None);
            }
            let exec = match purpose {
                RecoveryPurpose::Exec if state.tb1_exec_certificate(close).is_none() => Some(close),
                RecoveryPurpose::Panel if state.tb1_panel_certificate(close).is_none() =>
                    state.tb1_panel_close(close).and_then(|row| row.exec_close_for(close)),
                _ => None,
            };
            let Some(prep) = exec.and_then(|id| state.tb1_exec_close_receipt(id).and_then(|row| row.preparation_for(id)))
                else { return Ok(None) };
            let Some(epoch) = state.tb1_common_prepared_epoch(prep)?.filter(|e| e.assignment == assignment) else { return Ok(None) };
            Ok(state.tb1_common_joint_ready(assignment)?.filter(|joint| joint.block == prep && joint.matches_common(&epoch))
                .map(|joint| (epoch, joint)))
        })
    }

    fn palw_tb1_joint_ready(&self, tip: BlockHash) -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::vss_public::successor_ready::JointReadyReceipt>> {
        self.read_holder_state(tip, |state, _| {
            use kaspa_consensus_core::palw_tb1::common_role::RoleSource;
            match RoleSource::selected(state)? {
                Some(RoleSource::Common(e)) => state.tb1_common_joint_ready(e.assignment),
                Some(RoleSource::Legacy(_)) => state.tb1_successor_joint_ready(),
                None => Ok(None),
            }
        })
    }

    fn palw_tb1_handover_preview(&self, tip: BlockHash, certificate: &[u8]) -> std::io::Result<Option<BlockHash>> {
        use kaspa_consensus_core::palw_tb1::common_role::handover::authorization::Verified;
        self.with_gc2_candidate_clock(tip, |blue, daa| {
            self.read_funded_tb1_state(tip, |state, unspent| {
                // The carriage block is unknown until inclusion. Only the authorized successor ID leaves this preview.
                let verified = Verified::at_parent(&self.config.params, state, BlockHash::default(), tip,
                    blue, daa, certificate, unspent)?;
                Ok(verified.map(|receipt| receipt.successor_authority()))
            })
        })
    }

    fn palw_tb1_handover_ballot(
        &self, tip: BlockHash, assignment: BlockHash, seat: usize, initial_opening: Option<&[u8]>,
    ) -> std::io::Result<Option<(kaspa_consensus_core::palw_tb1::common_role::handover::authorization::Statement, kaspa_consensus_core::palw_tb1::common_role::handover::ScheduleOpening)>> {
        use kaspa_consensus_core::palw_tb1::{
            common_role::handover::{ScheduleOpening, authorization::Statement},
            rebootstrap::RecoveryPurpose::Role, split_windows::Service::Handover,
        };
        use std::io::{Error, ErrorKind};
        self.with_gc2_candidate_clock(tip, |blue, daa| {
            self.read_funded_tb1_state(tip, |state, unspent| {
                let Some(point) = state.last_point() else { return Ok(None) };
                let role = kaspa_consensus_core::palw_tb1::vss_public::successor_ready::common_round_ref(
                    assignment, Role);
                let Some(elected) = state.tb1_common_role_assignment(role)? else { return Ok(None) };
                let decision = state.tb1_generation_decision(elected.freeze)?;
                if let Some(rules) = self.config.params.palw_tb1_generation.filter(|r| r.candidate_intent && point.daa_score >= r.activation_daa) {
                    use kaspa_consensus_core::palw_tb1::common_role::{intent, handover::generation::key_intake};
                    let (required, _) = intent::selected_status(&self.config.params, state, role)?;
                    if required.ok_or(ErrorKind::WouldBlock)? {
                        intent::verify_elected_lock(state, &elected)?;
                        if !decision.as_ref().is_some_and(|d| d.authorizes_successor(&rules, assignment, elected.block)) {
                            return Ok(None);
                        }
                        for seat in 0..4 {
                            if key_intake::selected_binding(state, elected.freeze, seat)?.is_none() {
                                return Ok(None);
                            }
                        }
                    }
                }
                let opening = if let Some(decision) = decision {
                    if initial_opening.is_some() { return Err(Error::other("fixed schedule conflicts with generation rule")); }
                    decision.opening()?.clone()
                } else if let Some(round) = state.tb1_current_common_handover()? {
                    let receipt = state.tb1_common_handover(round)?.ok_or_else(|| Error::other("missing selected handover"))?;
                    let Some(selected) = state.tb1_common_role_assignment(receipt.round())? else { return Ok(None) };
                    match state.tb1_successor_schedule(selected.freeze)? {
                        Some(opening) => opening,
                        None => receipt.opening.next().ok_or_else(|| Error::other("TB1 schedule exhausted"))?,
                    }
                } else {
                    let Some(encoded) = initial_opening else { return Ok(None) };
                    borsh::from_slice::<ScheduleOpening>(encoded)?
                };
                let (statement, source) = match Statement::selected(&self.config.params, state, &opening) {
                    Ok(selected) => selected,
                    Err(e) if e.kind() == ErrorKind::InvalidData => return Ok(None),
                    Err(e) => return Err(e),
                };
                // The parent authenticates the selected ROLE result and the opening.
                // A merge can exhaust the successor's first Blue cut or its fee
                // reservation even while the selected parent and its DAA stay put.
                if blue <= point.blue_score || daa < point.daa_score || !self.config.params.palw_tb1_common_roles_active_at(daa)
                    || source.assignment != assignment || state.tb1_cohort_successor(statement.parent_authority)?.is_some()
                    || !(source.plan.rounds[2].release_from_daa..statement.deadline_exclusive_daa).contains(&point.daa_score)
                    || daa >= statement.deadline_exclusive_daa || state.tb1_cohort_authority(statement.freeze)?.is_some()
                { return Ok(None); }
                for at in std::iter::once(point.daa_score).chain((daa != point.daa_score).then_some(daa)) {
                    if !state.tb1_split_permits(assignment, Role, Handover, at)?
                        || !state.tb1_mining_duty_backed(assignment, seat, at, &mut *unspent).map_err(Error::other)?
                    { return Ok(None); }
                }
                if let Some(reason) = statement.successor_hold(&self.config.params, state, &opening, blue, daa, unspent)? {
                    kaspa_core::debug!("[palw-tb1] successor {} awaiting authorization at {}: {reason}", statement.freeze, point.block);
                    return Ok(None);
                }
                Ok(Some((statement, opening)))
            })
        })
    }

    fn palw_fast_exec_registration_v1(&self, tip: Hash64, close: Hash64, slot: u64)
        -> std::io::Result<Option<Vec<u8>>> {
        self.with_gc2_candidate_clock(tip, |_,_| {
            self.virtual_processor.gc2_checked_history_read_v1(||self.read_holder_state(tip, |state,_| {
                if state.fast_exec_close(close)?.is_none() {return Ok(None)}
                let body=self.virtual_processor.qf1_source_block_at(state,close).map_err(std::io::Error::other)?;
                let (context,_,_)=state.execution_registration(&body,slot)?;
                Ok(Some(context.to_vec()))
            }))
        })
    }
    fn palw_fast_cycle_lease_preflight_v1(&self, tip: BlockHash,
        lease: &kaspa_consensus_core::palw_fast_final600::cycle::CycleLeaseV1) -> std::io::Result<bool> {
        self.with_gc2_candidate_clock(tip, |candidate_blue, candidate_daa| {
            self.virtual_processor.gc2_checked_history_read_v1(|| self.read_holder_state(tip, |state, _| {
                if self.get_sink() != tip || state.last_point().is_none_or(|point| point.block != tip) {
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                kaspa_consensus_core::palw_state_v2::fast_cycle::preflight_unsigned(
                    &self.config.params, self, state, lease, candidate_blue, candidate_daa,
                    |input| self.get_virtual_utxo_entry(*input).map(|entry| entry.amount))?;
                if self.get_sink() != tip { return Err(std::io::ErrorKind::WouldBlock.into()); }
                Ok(true)
            }))
        })
    }

    fn palw_fast_job_preflight_v1(&self, tip: BlockHash,
        offer: &kaspa_consensus_core::palw_fast_final600::offer::JobOfferV1) -> std::io::Result<bool> {
        self.with_gc2_candidate_clock(tip, |candidate_blue, candidate_daa| {
            let locked = self.palw_locked_bond_outpoints_checked_v3().map_err(std::io::Error::other)?
                .into_iter().map(|input| (input.transaction_id, input.index)).collect::<std::collections::BTreeSet<_>>();
            self.virtual_processor.gc2_checked_history_read_v1(|| self.read_holder_state(tip, |state, _| {
                if self.get_sink() != tip || state.last_point().is_none_or(|point| point.block != tip) {
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                kaspa_consensus_core::palw_state_v2::fast_jobs::preflight_unsigned(
                    &self.config.params, self, state, offer, candidate_blue, candidate_daa,
                    |input| self.get_virtual_utxo_entry(*input), |input| locked.contains(&(input.transaction_id, input.index)))?;
                if self.get_sink() != tip { return Err(std::io::ErrorKind::WouldBlock.into()); }
                Ok(true)
            }))
        })
    }

    fn palw_minimal_review_funding_room_v1(
        &self, tip: BlockHash, checked: &kaspa_consensus_core::palw_canonical_ccu_v1::VerifiedCanonicalJobWorkV1,
        body: &kaspa_consensus_core::palw_minimal_review_v1::miner::MinimalMinerAdmissionV1,
    ) -> std::io::Result<bool> {
        self.with_gc2_candidate_clock(tip, |blue, daa| {
            self.virtual_processor.gc2_checked_history_read_v1(|| self.read_holder_state(tip, |state, _| {
                if state.last_point().is_none_or(|point| point.block != tip) {
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                state.minimal_review_funding_room(&self.config.params, self, blue, daa, checked, body)
            }))
        })
    }

    fn palw_fast_exec_close_v2(&self, tip: BlockHash, cycle: Hash64)
        -> std::io::Result<Option<kaspa_consensus_core::palw_state_v2::fast_jobs::execution::PreparedExecCloseV2>> {
        self.with_gc2_candidate_clock(tip, |_,daa| {
            self.virtual_processor.gc2_checked_history_read_v1(||self.read_holder_state(tip,|state,_| {
                let Some(row)=state.fast_vss_cycle(cycle)? else{return Ok(None)};
                if !row.plan.is_execution() || state.fast_cycle_queue(row.plan.lease,row.plan.cycle_sequence)?.is_none() || row.ready().is_none() || state.fast_exec_close_for_cycle(cycle)?.is_some(){return Ok(None)}
                let now=kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(
                    &self.config.params,self,state,&row.profile)?;
                if now.0>=row.profile.cycle_start(row.plan.cycle_sequence).map_err(std::io::Error::other)?{return Ok(None)}
                kaspa_consensus_core::palw_state_v2::fast_jobs::execution::prepare(&self.config.params,state,cycle,daa).map(Some)
            }))
        })
    }
    fn palw_minimal_producer_work_v1(&self, tip: BlockHash, offer: Hash64, prompt: &[u32])
        -> std::io::Result<Option<kaspa_consensus_core::palw_fast_worker_v1::producer::ProducerWorkV1>> {
        self.with_gc2_candidate_clock(tip, |_,_| {
            self.virtual_processor.minimal_producer_work_v1(tip, offer, prompt)
        })
    }
    fn palw_minimal_facts_work_v1(&self, tip: BlockHash, claim: Hash64)
        -> std::io::Result<Option<kaspa_consensus_core::palw_fast_worker_v1::minimal_review::FactsWorkV1>> {
        use kaspa_consensus_core::palw_fast_worker_v1::minimal_review::{original_locator,FactsWorkV1};
        self.with_gc2_candidate_clock(tip,|_,daa| {
            self.virtual_processor.gc2_checked_history_read_v1(||self.read_holder_state(tip,|state,_| {
                let Some((original,execution))=original_locator(state,claim)? else{return Ok(None)};
                let origin=self.virtual_processor.qf1_source_block_at(state,original).map_err(std::io::Error::other)?;
                let close=self.virtual_processor.qf1_source_block_at(state,execution).map_err(std::io::Error::other)?;
                FactsWorkV1::read(&self.config.params,self,state,claim,daa,&origin,&close)
            }))
        })
    }
    fn palw_minimal_award_payloads_v1(&self, tip: BlockHash, claim: Hash64)
        -> std::io::Result<Option<kaspa_consensus_core::palw_fast_worker_v1::minimal_review::AwardWorkV1>> {
        use kaspa_consensus_core::palw_fast_worker_v1::minimal_review::AwardWorkV1;
        self.with_gc2_candidate_clock(tip, |_, daa| {
            self.virtual_processor.gc2_checked_history_read_v1(|| self.read_holder_state(tip, |state, _| {
                AwardWorkV1::read(&self.config.params, state, claim, daa, |original, execution| {
                    let load = |block| self.virtual_processor.qf1_source_block_at(state, block).map_err(std::io::Error::other);
                    Ok((load(original)?, load(execution)?))
                })
            }))
        })
    }

    fn palw_minimal_reward_source_quote_v1(&self, tip: BlockHash,
        reference: kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference)
        -> std::io::Result<Option<kaspa_consensus_core::palw_state_v2::minimal_review_fee::MinimalReviewRewardQuoteV1>> {
        self.with_gc2_candidate_clock(tip,|_,daa| self.read_holder_state(tip,|state,_| {
            self.virtual_processor.minimal_source_quote_v1(state,reference,daa)
        }))
    }
    fn palw_minimal_reward_source_watch_v1(&self, tip: BlockHash,
        reference: kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference)
        -> std::io::Result<kaspa_consensus_core::palw_state_v2::moe3_award::gc2_confirmation::MinimalSourceWatchV1> {
        self.with_gc2_candidate_clock(tip, |_,daa| self.read_holder_state(tip, |state,_| {
            self.virtual_processor.minimal_source_watch_v1(state,reference,daa)
        }))
    }
    fn palw_minimal_supply_work_v1(&self, tip: BlockHash, claim: Hash64)
        -> std::io::Result<Option<kaspa_consensus_core::palw_fast_worker_v1::minimal_review::SupplyWorkV1>> {
        use kaspa_consensus_core::palw_fast_worker_v1::minimal_review::{original_locator,SupplyWorkV1};
        self.with_gc2_candidate_clock(tip,|_,daa| {
            self.virtual_processor.gc2_checked_history_read_v1(||self.read_holder_state(tip,|state,_| {
                let Some((original,execution))=original_locator(state,claim)? else{return Ok(None)};
                let origin=self.virtual_processor.qf1_source_block_at(state,original).map_err(std::io::Error::other)?;
                let close=self.virtual_processor.qf1_source_block_at(state,execution).map_err(std::io::Error::other)?;
                SupplyWorkV1::read(&self.config.params,state,claim,daa,&origin,&close)
            }))
        })
    }
    fn palw_minimal_original_replay_work_v1(&self, tip: BlockHash, claim: Hash64)
        -> std::io::Result<Option<kaspa_consensus_core::palw_fast_worker_v1::minimal_review::OriginalReplayWorkV1>> {
        use kaspa_consensus_core::palw_fast_worker_v1::minimal_review::{original_locator,OriginalReplayWorkV1};
        self.with_gc2_candidate_clock(tip,|_,_| {
            self.virtual_processor.gc2_checked_history_read_v1(||self.read_holder_state(tip,|state,_| {
                let Some((original,execution))=original_locator(state,claim)? else{return Ok(None)};
                let origin=self.virtual_processor.qf1_source_block_at(state,original).map_err(std::io::Error::other)?;
                let close=self.virtual_processor.qf1_source_block_at(state,execution).map_err(std::io::Error::other)?;
                OriginalReplayWorkV1::read(state,claim,&origin,&close)
            }))
        })
    }
    fn palw_minimal_final_payloads_v1(&self, tip: BlockHash, claim: Hash64)
        -> std::io::Result<Option<kaspa_consensus_core::palw_fast_worker_v1::minimal_review::FinalWorkV1>> {
        use kaspa_consensus_core::palw_fast_worker_v1::minimal_review::FinalWorkV1;
        self.with_gc2_candidate_clock(tip,|_,daa| {
            self.virtual_processor.gc2_checked_history_read_v1(||self.read_holder_state(tip,|state,_| {
                FinalWorkV1::read_with_history(&self.config.params, state, claim, daa, |original, execution| {
                    let load = |block| self.virtual_processor.qf1_source_block_at(state, block).map_err(std::io::Error::other);
                    Ok((load(original)?, load(execution)?))
                })
            }))
        })
    }

    fn palw_natural_target_status_v1(&self, tip: BlockHash, snapshot: Option<Hash64>)
        -> std::io::Result<(u64, Option<serde_json::Value>)> {
        self.with_gc2_candidate_clock(tip, |_, _| {
            self.virtual_processor.gc2_checked_history_read_v1(|| self.read_holder_state(tip, |state, _| {
                let point = state.last_point().ok_or_else(|| std::io::Error::from(std::io::ErrorKind::WouldBlock))?;
                if point.block != tip { return Err(std::io::ErrorKind::WouldBlock.into()); }
                let view = if let Some(id) = snapshot {
                    state.natural_target_snapshot(id)?.map(|row| serde_json::json!({
                        "version": 1, "snapshot": id, "profile": row.profile,
                        "sequence": row.sequence, "windowOpenedMs": row.opened_ms,
                        "globalTarget": row.target, "previous": row.previous,
                        "acceptedBlock": row.accepted.block, "acceptedDaa": row.accepted.daa_score,
                        "acceptedBlueScore": row.accepted.blue_score,
                        "completedWinners": row.completed_winners.len(), "update": row.update,
                        "retainedSnapshot": true,
                    }))
                } else { state.natural_target_status()? };
                Ok((point.daa_score, view.map(|state| serde_json::json!({
                    "version": 1, "selectedBlock": tip, "selectedDaa": point.daa_score,
                    "selectedBlueScore": point.blue_score, "state": state,
                }))))
            }))
        })
    }

    fn palw_natural_job_economics_v1(&self, tip: BlockHash,
        job: &kaspa_consensus_core::palw_fast_final600::offer::StaticJobV1, maximum_ccu: u128)
        -> std::io::Result<(u64, kaspa_consensus_core::palw_minimal_economics_v1::FrozenJobEconomicsV1)> {
        self.with_gc2_candidate_clock(tip, |_, candidate_daa| {
            self.virtual_processor.gc2_checked_history_read_v1(|| self.read_holder_state(tip, |state, _| {
                if state.last_point().is_none_or(|point| point.block != tip) {
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                let quote = state.quote_fast_job_economics(&self.config.params, job, tip, candidate_daa, maximum_ccu)?;
                Ok((candidate_daa, *quote.terms()))
            }))
        })
    }

    fn palw_minimal_review_candidate_snapshot_v1(&self, tip: BlockHash,
        offer: &kaspa_consensus_core::palw_fast_final600::offer::JobOfferV1)
        -> std::io::Result<(u64, kaspa_consensus_core::palw_minimal_review_v1::MinimalCandidateSnapshotV1)> {
        self.with_gc2_candidate_clock(tip, |candidate_blue, candidate_daa| {
            let locked=self.palw_locked_bond_outpoints_checked_v3().map_err(std::io::Error::other)?
                .into_iter().map(|input| (input.transaction_id, input.index)).collect::<std::collections::BTreeSet<_>>();
            self.virtual_processor.gc2_checked_history_read_v1(|| self.read_holder_state(tip, |state, _| {
                if state.last_point().is_none_or(|point| point.block != tip) {
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                let snapshot = kaspa_consensus_core::palw_state_v2::minimal_review::derive_candidate_snapshot(
                    &self.config.params, state, offer)?;
                let mut prepared = offer.clone();
                prepared.review.as_mut().ok_or(std::io::ErrorKind::InvalidData)?.candidate_snapshot = snapshot.id();
                let lease = state.fast_cycle_lease(prepared.lease)?.ok_or(std::io::ErrorKind::InvalidData)?;
                prepared.validate(&lease.profile)?;
                kaspa_consensus_core::palw_state_v2::fast_jobs::preflight_unsigned(
                    &self.config.params,self,state,&prepared,candidate_blue,candidate_daa,
                    |input|self.get_virtual_utxo_entry(*input),|input|locked.contains(&(input.transaction_id, input.index)))?;
                Ok((candidate_daa, snapshot))
            }))
        })
    }

    fn palw_minimal_review_replay_work_v1(&self, tip: BlockHash, claim: Hash64,
        role: kaspa_consensus_core::palw_minimal_review_v1::ReviewRoleV1, allocation: Hash64)
        -> std::io::Result<Option<kaspa_consensus_core::palw_fast_worker_v1::minimal_review::ReplayWorkV1>> {
        use kaspa_consensus_core::palw_fast_worker_v1::minimal_review::{replay_locator, ReplayWorkV1};
        self.with_gc2_candidate_clock(tip, |_, _| {
            self.virtual_processor.gc2_checked_history_read_v1(|| self.read_holder_state(tip, |state, _| {
                let Some((original, execution)) = replay_locator(state, claim, role, allocation)? else { return Ok(None) };
                let origin = self.virtual_processor.qf1_source_block_at(state, original).map_err(std::io::Error::other)?;
                let close = self.virtual_processor.qf1_source_block_at(state, execution).map_err(std::io::Error::other)?;
                ReplayWorkV1::read(state, claim, role, allocation, &origin, &close)
            }))
        })
    }

    fn palw_fast_job_original_funding_v1(&self, tip: Hash64, offer: Hash64, payload: &[u8],
        input: kaspa_consensus_core::tx::TransactionOutpoint)
        -> std::io::Result<Option<kaspa_consensus_core::palw_state_v2::fast_jobs::funding::FastJobOriginalFunding>> {
        self.with_gc2_candidate_clock(tip, |_, daa| {
            self.virtual_processor.gc2_checked_history_read_v1(|| {
                if self.get_sink() != tip { return Err(std::io::ErrorKind::WouldBlock.into()); }
                let Some(entry) = self.get_virtual_utxo_entry(input) else { return Ok(None) };
                if self.palw_bond_payout_payload_v2(kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(input)).is_some()
                    || entry.is_coinbase && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                        entry.block_daa_score,daa,self.config.params.coinbase_spend_maturity(),None) {
                    return Ok(None);
                }
                let quote = self.read_holder_state(tip, |state,_|
                    kaspa_consensus_core::palw_state_v2::fast_jobs::funding::quote_for_candidate(&self.config.params,self,state,offer,payload,input,daa))?;
                if self.get_sink() != tip || self.get_virtual_utxo_entry(input).as_ref() != Some(&entry) {
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                Ok(quote.filter(|q|q.source_amount()==entry.amount
                    && kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key)==Some(q.payer())))
            })
        })
    }

    fn palw_minimal_operator_preflight_v1(&self, tip: Hash64,
        body: &kaspa_consensus_core::palw_minimal_review_v1::operator::MinimalOperatorRegistrationV1)
        -> std::io::Result<(u64,serde_json::Value)> {
        self.with_gc2_candidate_clock(tip,|_,daa| {
            self.virtual_processor.gc2_checked_history_read_v1(|| {
                let entry=self.get_virtual_utxo_entry(body.bond.0);
                let view=self.read_holder_state(tip,|state,_|
                    kaspa_consensus_core::palw_state_v2::minimal_operator::preflight(
                        &self.config.params,state,body,daa,entry.as_ref().map(|e|e.amount)))?;
                if self.get_sink()!=tip || self.get_virtual_utxo_entry(body.bond.0)!=entry {
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                Ok((daa,view))
            })
        })
    }

    fn palw_minimal_review_fee_quote_v1(&self, tip: Hash64, offer: Hash64, allocation: Hash64, transaction_fee: u64)
        -> std::io::Result<Option<kaspa_consensus_core::palw_minimal_review_v1::fees::MinimalReviewFeeQuoteV1>> {
        self.virtual_processor.gc2_checked_history_read_v1(|| {
            if self.get_sink()!=tip {return Err(std::io::ErrorKind::WouldBlock.into());}
            let Some(quote)=self.read_holder_state(tip,|state,_|state.minimal_review_fee_quote(offer,allocation,transaction_fee))?
                else {return Ok(None)};
            let Some(entry)=self.get_virtual_utxo_entry(quote.input) else{return Ok(None)};
            if quote.parent!=tip || quote.input_amount!=entry.amount
                || kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key)
                    !=Some(kaspa_hashes::blake2b_512_address_payload(&quote.payer_key))
                || self.palw_bond_payout_payload_v2(kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(quote.input)).is_some()
                || entry.is_coinbase && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                    entry.block_daa_score,self.get_virtual_daa_score(),self.config.params.coinbase_spend_maturity(),None)
            {return Ok(None)}
            if self.get_sink()!=tip || self.get_virtual_utxo_entry(quote.input).as_ref()!=Some(&entry){
                return Err(std::io::ErrorKind::WouldBlock.into());
            }
            Ok(Some(quote))
        })
    }
    fn palw_minimal_pending_review_fees_v1(&self, tip: Hash64, after: Option<Hash64>, limit: u32)
        -> std::io::Result<Vec<(Hash64,Hash64)>> {
        self.virtual_processor.gc2_checked_history_read_v1(|| {
            if self.get_sink()!=tip{return Err(std::io::ErrorKind::WouldBlock.into());}
            let result=self.read_holder_state(tip,|state,_|state.minimal_pending_review_fees_after(after,limit))?;
            if self.get_sink()!=tip{return Err(std::io::ErrorKind::WouldBlock.into());}
            Ok(result)
        })
    }

    fn palw_autonomous_income_claims_v1(&self, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2)
        -> std::io::Result<Option<(BlockHash, Vec<BlockHash>)>> {
        use kaspa_database::prelude::StoreError;
        use std::io::{Error, ErrorKind};
        let point = state.last_point().ok_or_else(|| Error::new(ErrorKind::InvalidData, "income allocation lacks a block"))?;
        // The caller already holds the checked selected post-state. Do not
        // wait for a ledger writer or turn an I/O failure into a cache miss.
        let lookup = self.storage.palw_state_v2_store.try_read().ok_or(ErrorKind::WouldBlock)?
            .delta_of_retained_v1(point.block);
        let (root, delta) = match lookup {
            Ok(value) => value,
            Err(StoreError::KeyNotFound(_)) => return Ok(None),
            Err(error) => return Err(reader_store_io_error(error)),
        };
        Ok(Some((root, state.moe3_service_delta_claims(&delta)?)))
    }

    fn palw_service_payment_child_v1(&self, parent: BlockHash, tip: BlockHash) -> std::io::Result<Option<BlockHash>> {
        // The accepted walk retains its bounded continuation across calls.
        // A one-child payment query does not need a full fork delta.
        self.virtual_processor.gc2_checked_history_read_v1(|| {
            Ok(self.virtual_processor.gc2_schedule_child_v2(parent, tip)?.map(|child| child.block()))
        })
    }

    fn palw_service_drain_progress_v1(
        &self,
    ) -> std::io::Result<(&kaspa_consensus_core::palw_autonomous_income::ServiceDrainProgressV1, BlockHash)> {
        let point = self.pruning_point_store.try_read().ok_or(std::io::ErrorKind::WouldBlock)?
            .pruning_point().map_err(reader_store_io_error)?;
        Ok((&self.service_drain, point))
    }

    fn palw_service_history_continues_v1(&self, error: &std::io::Error) -> bool {
        self.virtual_processor.palw_service_history_continues_v1(error)
    }

    fn palw_autonomous_service_income_v1(&self, tip: BlockHash, allocation: BlockHash, recipient: Hash64)
        -> std::io::Result<Option<kaspa_consensus_core::palw_autonomous_income::NativeServiceIncomeV1>> {
        kaspa_consensus_core::palw_autonomous_income::read(self, &self.config.params, tip, allocation, recipient)
    }

    fn palw_tb1_live_holder(
        &self, tip: BlockHash, assignment: BlockHash,
    ) -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::holder::Selected>> {
        kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::holder::read(
            &self.config.params, self, tip, assignment,
        )
    }

    fn palw_tb1_edge_projection(&self, tip: BlockHash, assignment: BlockHash)
        -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::Projection>> {
        kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::from_selected(
            &self.config.params, self, tip, assignment,
        )
    }

    fn palw_tb1_read_schedule_state(&self, tip: BlockHash, block: BlockHash,
        read: &mut dyn FnMut(&kaspa_consensus_core::palw_state_v2::PalwChainStateV2) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        self.virtual_processor.palw_read_schedule_state_checked_v2(tip, block, read)
    }

    fn palw_tb1_role_source(&self, tip: BlockHash) -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::common_role::RoleSource>> {
        self.read_holder_state(tip, |state, _| kaspa_consensus_core::palw_tb1::common_role::RoleSource::selected(state))
    }

    fn palw_tb1_common_initial_recovery(&self, tip: BlockHash)
        -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::common_rebootstrap::CommonRecoveryReceipt>> {
        self.read_holder_state(tip, |state, _| state.tb1_common_initial_recovery())
    }

    fn palw_tb1_initial_recovery(&self, tip: BlockHash) -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryReceipt>> {
        self.read_holder_state(tip, |state, _| state.tb1_initial_recovery())
    }

    fn palw_tb1_bootstrap_prepared_block(&self, tip: BlockHash, plan: BlockHash) -> std::io::Result<Option<BlockHash>> {
        self.read_holder_state(tip, |state, _| state.tb1_bootstrap_prepared_block(tip, plan))
    }

    fn palw_tb1_holder_round(
        &self,
        tip: BlockHash,
        close: BlockHash,
        purpose: kaspa_consensus_core::palw_tb1::freeze::Tb1MiningPurpose,
    ) -> std::io::Result<kaspa_consensus_core::palw_tb1::publication::SelectedHolderRound> {
        self.read_holder_state(tip, |state, limit| {
            kaspa_consensus_core::palw_tb1::publication::SelectedHolderRound::from_state(self, state, tip, close, purpose, limit)
        })
    }

    fn palw_tb1_holder_freeze(
        &self,
        tip: BlockHash,
        close: BlockHash,
        purpose: kaspa_consensus_core::palw_tb1::freeze::Tb1MiningPurpose,
    ) -> std::io::Result<kaspa_consensus_core::palw_tb1::publication::SelectedHolderFreeze> {
        self.read_holder_state(tip, |state, limit| {
            kaspa_consensus_core::palw_tb1::publication::SelectedHolderFreeze::from_state(self, state, tip, close, purpose, limit)
        })
    }

    fn palw_qf1_supplier_reply_funding(&self, tip: BlockHash, claim: BlockHash,
        initial: [kaspa_consensus_core::tx::TransactionOutpoint; 2]) -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::material_supplier::SupplierFunding>> {
        self.read_holder_state(tip, |state, _| Ok(state.qf1_supplier_reply_funding(claim, initial)))
    }

    fn palw_qf1_pending_opening_page(&self, tip: BlockHash, original: Option<BlockHash>, after: Option<&[u8]>)
        -> std::io::Result<kaspa_consensus_core::palw_tb1::panel_material::PendingOpeningPage> {
        let daa = self.get_virtual_daa_score();
        self.read_holder_state(tip, |state, _| {
            let mut page = state.qf1_pending_opening_page(original, after)?;
            page.scheduled = state.qf1_scheduled_opening(original, daa)?;
            Ok(page)
        })
    }

    fn palw_qf1_pending_material_case(
        &self, tip: BlockHash, original: BlockHash, actor: BlockHash,
    ) -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::panel_material::PanelMaterialCase>> {
        self.read_holder_state(tip, |state, _| state.qf1_pending_material_case(original, actor))
    }

    fn palw_qf1_pending_material_page(
        &self, tip: BlockHash, actor: BlockHash, after: Option<BlockHash>,
    ) -> std::io::Result<(Vec<BlockHash>, Option<BlockHash>)> {
        self.read_holder_state(tip, |state, _| {
            let (live, next) = state.qf1_live_original_page(after)?;
            let mut pending = Vec::new();
            for (original, _) in live {
                if state.qf1_pending_material_case(original, actor)?.is_some() {
                    pending.push(original);
                }
            }
            Ok((pending, next))
        })
    }

    fn palw_qf1_source_body(&self, hash: BlockHash) -> ConsensusResult<Block> {
        let local = self.storage.headers_store.get_header(hash).and_then(|header|
            self.virtual_processor.qf1_source_transactions(hash).map(|transactions| Block::from_arcs(header, transactions)));
        match local {
            Ok(block) => {
                crate::model::stores::qf1_legacy::verify_stored_body(&block, hash)
                    .map_err(VirtualStateProcessor::history_read_error_v1)?;
                Ok(block)
            }
            Err(kaspa_database::prelude::StoreError::KeyNotFound(_)) => self.read_holder_state(self.get_sink(),
                |state, _| crate::model::stores::gc2_bootstrap::available_body(&self.db,state,hash))
                .map_err(VirtualStateProcessor::history_read_error_v1)?.ok_or(ConsensusError::BlockNotFound(hash)),
            Err(e) => Err(VirtualStateProcessor::history_read_error_v1(reader_store_io_error(e))),
        }
    }

    fn palw_qf1_deadlines(&self, tip: BlockHash, claim: BlockHash)
        -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::winner_clock::Deadlines>> {
        self.read_holder_state(tip, |state, _| Ok(state.qf1_deadlines(claim)))
    }

    fn palw_qf1_selected_verdict(&self, tip: BlockHash, claim: BlockHash)
        -> std::io::Result<Option<(kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome, Option<BlockHash>)>> {
        self.read_holder_state(tip, |state, _| Ok(state.qf1_court_outcome(claim)
            .map(|outcome| (outcome, state.qf1_court_deciding_block(claim)))))
    }

    fn palw_qf1_public_opening(&self, tip: BlockHash, claim: BlockHash, position: kaspa_consensus_core::palw_tb1::panel_material::PublicOpening)
        -> std::io::Result<Option<(Vec<u8>, Vec<[u8; 64]>)>> {
        self.read_holder_state(tip, |state, _| {
            if let Some((record, path)) = state.qf1_retained_opening(claim, position) {
                return Ok(Some((record.to_vec(), path.chunks_exact(64).map(|v| v.try_into().expect("verified sibling")).collect())));
            }
            let Some(at) = state.qf1_public_opening_reply_block(claim, position) else { return Ok(None) };
            let block = self.virtual_processor.qf1_source_block_at(state, at).map_err(std::io::Error::other)?;
            kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, at).map_err(|_| std::io::ErrorKind::InvalidData)?;
            let (record, path) = state.qf1_answered_public_opening(claim, &block, position).ok_or(std::io::ErrorKind::InvalidData)?;
            Ok(Some((record.to_vec(), path.chunks_exact(64).map(|v| v.try_into().expect("verified sibling")).collect())))
        })
    }

    fn palw_qf1_check_public_material_reply(&self, tip: BlockHash, claim: BlockHash, actor: BlockHash, payload: &[u8])
        -> std::io::Result<bool> {
        self.read_holder_state(tip, |state, _| state.qf1_check_public_material_reply(claim, actor, payload))
    }

    fn palw_qf1_public_opening_request(&self, tip: BlockHash, claim: BlockHash,
        openings: &[kaspa_consensus_core::palw_tb1::panel_material::PublicOpening]) -> std::io::Result<Option<[Vec<u8>; 2]>> {
        use kaspa_consensus_core::{palw_state_v2::Qf1CourtOutcome, palw_tb1::panel_material::OriginalMaterial};
        self.read_holder_state(tip, |state, _| {
            let daa = self.get_virtual_daa_score();
            let params = &self.config.params;
            let domain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
            let Some(terms) = kaspa_consensus_core::palw_tb1::panel_material::PublicMaterialTerms::selected(state, domain.as_bytes(), claim)
                else { return Ok(None) };
            if !self.config.params.palw_final_material_validation_at(daa)
                || !state.qf1_filing_open_at(claim, daa)
                || state.qf1_court_outcome(claim) == Some(Qf1CourtOutcome::Refuted) { return Ok(None); }
            let block = self.virtual_processor.qf1_source_block_at(state, terms.original_block).map_err(std::io::Error::other)?;
            let material = OriginalMaterial::from_accepted(&block, terms.original_block)
                .map_err(|_| std::io::ErrorKind::InvalidData)?.ok_or(std::io::ErrorKind::InvalidData)?;
            let quote = material.quote_openings(state, &terms, tip, daa, openings);
            if self.get_virtual_daa_score() != daa { return Err(std::io::ErrorKind::WouldBlock.into()); }
            Ok(quote)
        })
    }

    fn palw_qf1_history_work(&self, tip: BlockHash, claim: BlockHash)
        -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::HistoryWork>> {
        use kaspa_consensus_core::{palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
            palw_state_v2::Qf1CourtOutcome, palw_tb1::qf1_terminal_carrier::HistoryWork};
        use std::io::{Error, ErrorKind};
        self.read_holder_state(tip, |state, _| {
            let Some((block, deadline)) = state.qf1_original_receipt(claim) else { return Ok(None) };
            let daa = state.last_point().ok_or(ErrorKind::WouldBlock)?.daa_score;
            let deadline = if state.qf1_split_open(claim) {
                state.qf1_hard_end(claim).ok_or(ErrorKind::InvalidData)?
            } else { deadline };
            // Keep the legacy DAA value as the signed history commitment; Fast
            // admission follows the accepted native millisecond contract.
            let open = state.fast_court_window(claim)?.map_or(daa < deadline, |window| window.hard_open());
            if !open || self.config.params.palw_tb1_panel_policy_at(daa).is_none()
                || (state.qf1_court_outcome(claim) == Some(Qf1CourtOutcome::Refuted)
                    && (state.qf1_deadlines(claim).is_none() || !state.qf1_panel_material_pending(claim))) { return Ok(None); }
            let origin = self.virtual_processor.qf1_source_block_at(state, block).map_err(Error::other)?;
            let reference = Moe2AwardReference::from_transactions(origin.transactions.iter())
                .map_err(|e| Error::new(ErrorKind::InvalidData, e.reason()))?;
            let close = self.virtual_processor.qf1_source_block_at(state, reference.close).map_err(Error::other)?;
            let params = &self.config.params;
            let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                params.net.to_string().as_bytes(), Some(params.genesis.hash));
            HistoryWork::from_original_native_v1(network.as_bytes(), state, claim, &origin, &close)
                .map_err(|error| match error {
                    kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Decode(why) => Error::new(ErrorKind::InvalidData, why),
                    kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Resource(why) => Error::new(ErrorKind::WouldBlock, why.to_string()),
                })
        })
    }

    fn palw_qf1_checked_history_filing(&self, tip: BlockHash, claim: BlockHash, evidence: &[u8])
        -> std::io::Result<Option<[Vec<u8>; 2]>> {
        self.palw_qf1_next_history_step(tip, claim, &[], evidence)
    }

    fn palw_qf1_next_history_step(&self, tip: BlockHash, claim: BlockHash, preparation: &[u8], evidence: &[u8])
        -> std::io::Result<Option<[Vec<u8>; 2]>> {
        self.qf1_holder_history_pair(tip, claim, Some(preparation), evidence, None)
    }

    fn palw_qf1_history_filing_for(&self, tip: BlockHash, claim: BlockHash, evidence: &[u8], payer: Option<BlockHash>)
        -> std::io::Result<Option<[Vec<u8>; 2]>> {
        self.qf1_holder_history_pair(tip, claim, Some(&[]), evidence, payer)
    }

    fn palw_qf1_evaluation_state(&self, tip: BlockHash, claim: BlockHash, actor: BlockHash)
        -> std::io::Result<Option<Arc<kaspa_consensus_core::palw_native_resource_v1::NativeChainStateV1>>> {
        use kaspa_consensus_core::palw_mode_v2::PalwConsensusMode;
        use std::io::ErrorKind;
        let PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode else {
            return Err(ErrorKind::Unsupported.into());
        };
        let (at, state) = self.virtual_processor.palw_v2_reader_state(&bundle.state)
            .map_err(reader_store_io_error)?.ok_or(ErrorKind::WouldBlock)?;
        if at != tip || self.get_sink() != tip || state.last_point().is_none_or(|point| point.block != tip) {
            return Err(ErrorKind::WouldBlock.into());
        }
        Ok((state.qf1_evaluation_actor(claim) == Some(actor)).then_some(state))
    }

    fn palw_qf1_evaluation_filing(&self, tip: BlockHash, claim: BlockHash, evidence: &[u8])
        -> std::io::Result<Option<[Vec<u8>; 2]>> {
        self.qf1_holder_history_pair(tip, claim, None, evidence, None)
    }

    fn palw_qf1_live_original_page(&self, tip: BlockHash, after: Option<BlockHash>)
        -> std::io::Result<(Vec<(BlockHash, BlockHash)>, Option<BlockHash>)> {
        self.read_holder_state(tip, |state, _| state.qf1_live_original_page(after))
    }

    fn palw_qf1_public_end_original(&self, tip: BlockHash, claim: BlockHash, record: kaspa_consensus_core::palw_tb1::panel_material::PublicEndRecord)
        -> std::io::Result<Option<BlockHash>> {
        self.read_holder_state(tip, |state, _| {
            let daa = state.last_point().ok_or(std::io::ErrorKind::WouldBlock)?.daa_score;
            if !kaspa_consensus_core::palw_tb1::bootstrap::holder_public_end_request_at(&self.config.params, daa) {
                return Err(std::io::ErrorKind::Unsupported.into());
            }
            let Some((block, _)) = state.qf1_original_receipt(claim) else { return Ok(None) };
            if state.qf1_deadlines(claim).is_none() && state.qf1_panel_draw(claim).is_none() { return Ok(None); }
            Ok((state.qf1_filing_open_at(claim, daa)
                && daa.checked_add(1).is_some_and(|at| state.qf1_hard_open_at(claim, at))
                && !state.qf1_material_request_exists(claim, record.request_key(claim))
                && state.qf1_court_outcome(claim) != Some(kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::Refuted))
                .then_some(block))
        })
    }

    fn palw_gc2_verify_funding_v1(&self, tip: BlockHash, slot: BlockHash) -> std::io::Result<bool> {
        self.gc2_verify_funding_at_v1(tip, slot)
    }

    fn palw_gc2_public_vss_v1(&self, tip: BlockHash, slot: BlockHash)
        -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::vss_public::gc2::Gc2VssHistory>> {
        self.gc2_public_vss_at_v1(tip, slot)
    }

    fn palw_gc2_stage_funding_v1(&self, tip: BlockHash, slot: BlockHash, payload: &[u8],
        input: kaspa_consensus_core::tx::TransactionOutpoint)
        -> std::io::Result<Option<kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::Gc2StageFunding>>
    {
        self.gc2_selected_action_v1(tip, |_, _| self.gc2_stage_funding_at_v1(tip, slot, payload, input))
    }

    fn palw_gc2_publication_payload_v1(&self, tip: BlockHash, slot: BlockHash,
        action: kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::Gc2PublicationAction)
        -> std::io::Result<Option<Vec<u8>>> {
        self.gc2_selected_action_v1(tip, |_, _| self.gc2_publication_payload_at_v1(tip, slot, action))
    }

    fn palw_gc2_visit_shared_vss_payments(&self, tip: Hash64, slot: Hash64,
        terms: &kaspa_consensus_core::palw_state_v2::gc2_dealer_funding::FundingTerms,
        visit: &mut dyn FnMut(kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::Gc2StagePayment) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let owner = self.virtual_processor.palw_historical_state_checked_v1(tip)?;
        let result = owner.state().visit_shared_vss_payments(&self.config.params, tip, slot, terms, visit);
        self.virtual_processor.check_palw_historical_state_v1(&owner)?;
        result
    }
    fn palw_gc2_paid_vss_action_v1(&self,tip:Hash64,accepting:Hash64,source:Hash64,tx:Hash64,slot:Hash64,reservation:Hash64,phase:u8)->std::io::Result<bool>{
        let owner=self.virtual_processor.palw_historical_state_checked_v1(tip)?;
        let result=kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::paid_vss_action(owner.state(),accepting,source,tx,slot,reservation,phase);
        self.virtual_processor.check_palw_historical_state_v1(&owner)?;
        result
    }
    fn palw_gc2_freeze_statement_v1(&self,tip:Hash64,slot:Hash64)->std::io::Result<Option<kaspa_consensus_core::palw_tb1::publication::gc2::freeze_consent::FreezeConsentStatement>>{
        self.gc2_selected_action_v1(tip, |_, _| self.read_holder_state(tip, |state, _|
            kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::freeze_statement(&self.config.params, self, state, tip, slot)))
    }
    fn palw_gc2_with_publication_v1(&self,tip:Hash64,slot:Hash64,
        visit:&mut dyn FnMut(&kaspa_consensus_core::palw_tb1::publication::gc2::GateCPublication<'_>)->std::io::Result<()>)->std::io::Result<bool>{
        self.gc2_selected_action_v1(tip, |_, confirm| {
            let scope = self.virtual_processor.checked_history_scope_v1()?;
            self.read_holder_state(tip, |state, _| {
                kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::with_publication(
                    &self.config.params, self, state, tip, slot, |publication| {
                        if self.virtual_processor.checked_history_scope_v1()? != scope {
                            return Err(crate::model::stores::gc2_bootstrap::recovery::availability::generation_changed(
                                "GC2 release history changed before writer callback",
                            ));
                        }
                        confirm()?;
                        visit(publication)
                    },
                ).map(|value| value.is_some())
            })
        })
    }
    fn palw_gc2_with_gate_c_assignment_v1(&self,tip:BlockHash,slot:BlockHash,
        visit:&mut dyn FnMut(&kaspa_consensus_core::palw_state_v2::gc2_panel_v2::Gc2PanelFreeze,
            &kaspa_consensus_core::palw_gc2::attestation::GateCAssignment<'_>)->std::io::Result<()>)->std::io::Result<bool>{
        self.gc2_selected_action_v1(tip, |selected, confirm| {
            let Some((profile, root)) = selected else { return Ok(false) };
            self.virtual_processor.gc2_verified_bootstrap_v1(profile)?;
            let parent = self.virtual_processor.palw_historical_state_checked_v1(tip)?;
            if parent.committed_root() != root { return Err(std::io::ErrorKind::InvalidData.into()); }
            let result = kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::with_paid_gate_c_assignment(
                &self.config.params, self, parent.state(), tip, slot, |freeze, assignment| {
                    self.virtual_processor.check_palw_historical_state_v1(&parent)?;
                    confirm()?;
                    visit(freeze, assignment)
                },
            );
            self.virtual_processor.check_palw_historical_state_v1(&parent)?;
            result.map(|opening| opening.is_some())
        })
    }
    fn palw_gc2_panel_replay_work_v2(&self,tip:BlockHash,slot:BlockHash)
        ->std::io::Result<Option<kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::HistoryWork>>{
        use kaspa_consensus_core::{palw_native_resource_v1::NativeDecodeErrorV1,palw_tb1::qf1_terminal_carrier::HistoryWork};
        let mut result=None;
        let available=self.palw_gc2_with_gate_c_assignment_v1(tip,slot,&mut |freeze,_|{
            if result.is_some(){return Err(std::io::ErrorKind::InvalidData.into());}
            let owner=self.virtual_processor.palw_historical_state_checked_v1(tip)?;
            let read=||{
                let origin=self.virtual_processor.qf1_source_block_at(owner.state(),freeze.history().original).map_err(reader_store_io_error)?;
                let close=self.virtual_processor.qf1_source_block_at(owner.state(),freeze.work().execution_anchor).map_err(reader_store_io_error)?;
                HistoryWork::for_gate_c_assignment_v2(owner.state(),freeze,&origin,&close).map_err(|why|match why{
                    NativeDecodeErrorV1::Decode(reason)=>std::io::Error::new(std::io::ErrorKind::InvalidData,reason),
                    NativeDecodeErrorV1::Resource(reason)=>std::io::Error::new(std::io::ErrorKind::WouldBlock,reason.to_string()),
                })
            };
            let work=read();self.virtual_processor.check_palw_historical_state_v1(&owner)?;
            result=Some(work?);Ok(())
        })?;
        if !available{return Ok(None);}
        result.ok_or_else(||std::io::ErrorKind::WouldBlock.into())
    }
    fn gc2_has_certificate_v1(&self,profile:Hash64,id:Hash64)->std::io::Result<bool>{
        Ok(self.virtual_processor.gc2_certificate_frame_v1(profile,id)?.is_some())
    }
    fn gc2_submit_notice_v3(&self, original: BlockHash, bytes: &[u8]) -> std::io::Result<bool> {
        self.virtual_processor.gc2_submit_notice_v3(original, bytes)
    }

    fn gc2_review_material_inventory_v3(
        &self, tip: BlockHash, block: BlockHash,
    ) -> std::io::Result<kaspa_consensus_core::api::Gc2ReviewedMaterialsV3> {
        let mut observed = None;
        self.virtual_processor.palw_read_schedule_state_checked_v2(tip, block, &mut |state| {
            if observed.is_some() || state.last_point().map(|p| p.block) != Some(block) {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            self.virtual_processor.gc2_review_execution_v3(block, None)?;
            let (root, source_references, required_source_pairs) =
                crate::model::stores::gc2_bootstrap::recovery::materials(&self.db, state, &self.config.params)?;
            observed = Some(kaspa_consensus_core::api::Gc2ReviewedMaterialsV3 { root, source_references, required_source_pairs });
            Ok(())
        })?;
        observed.ok_or_else(|| std::io::ErrorKind::WouldBlock.into())
    }

    fn gc2_review_generation_v3(
        &self, tip: BlockHash, generation: u64, certified_index: BlockHash,
        effective_order: BlockHash, secure: BlockHash, confirmed: BlockHash,
    ) -> std::io::Result<()> {
        if self.is_consensus_in_transitional_ibd_state() {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        self.gc2_review_generation_contents(tip, generation, certified_index, effective_order, secure, confirmed)
    }

    fn gc2_read_payment_edge_v3(
        &self,
        tip: BlockHash,
        child: BlockHash,
    ) -> std::io::Result<kaspa_consensus_core::api::Gc2ReviewedPaymentEdgeV3> {
        self.virtual_processor.gc2_read_payment_edge_v3(tip, child)
    }
    fn gc2_review_notice_v3(
        &self,
        cause: BlockHash,
        branch: BlockHash,
        position: Option<(BlockHash, u32, u32)>,
        paid_reference: BlockHash,
        bytes: &[u8],
    ) -> std::io::Result<()> {
        self.virtual_processor.gc2_review_notice_v3(cause, branch, position, paid_reference, bytes)
    }
    fn gc2_review_corrected_notice_v3(
        &self,
        tip: BlockHash,
        at: BlockHash,
        branch: BlockHash,
        bytes: &[u8],
    ) -> std::io::Result<kaspa_consensus_core::palw_gc2::court_v3::notice::Recheck> {
        self.virtual_processor.gc2_review_corrected_notice_v3(tip, at, branch, bytes)
    }
    fn gc2_submit_certificate_v1(&self,original:BlockHash,bytes:&[u8])->std::io::Result<kaspa_consensus_core::palw_gc2::relay::CertificateSubmitV1>{
        self.virtual_processor.gc2_submit_certificate_v1(original,bytes)
    }
    fn gc2_certificate_inventory_v1(&self,profile:Hash64,after:Hash64,limit:u8)->std::io::Result<kaspa_consensus_core::palw_gc2::relay::CertificateInventoryV1>{
        self.virtual_processor.gc2_certificate_inventory_v1(profile,after,limit)
    }
    fn gc2_certificate_frame_v1(&self,profile:Hash64,id:Hash64)->std::io::Result<Option<kaspa_consensus_core::palw_gc2::relay::CertificateFrameV1>>{
        self.virtual_processor.gc2_certificate_frame_v1(profile,id)
    }
    fn palw_gc2_original_receipt(&self, close: BlockHash, original: BlockHash)
        -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::publication::gc2::SelectedOriginalReceipt>> {
        self.gc2_original_receipt_at_v1(close, original)
    }

    fn palw_qf1_original_block(&self, tip: BlockHash, original: BlockHash) -> std::io::Result<Option<BlockHash>> {
        self.read_holder_state(tip, |state, _| Ok(state.qf1_original_receipt(original).map(|(block, _)| block)))
    }

    fn palw_qf1_retained_original(&self, tip: BlockHash, claim: BlockHash, block: BlockHash)
        -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::panel_material::OriginalMaterial>> {
        self.read_holder_state(tip, |state, _| {
            let Some((selected, _)) = state.qf1_original_receipt(claim) else { return Ok(None) };
            state.qf1_retention_end(claim).ok_or(std::io::ErrorKind::InvalidData)?;
            if selected != block || !state.qf1_material_required_at_tip(claim)? { return Ok(None); }
            let body = match self.virtual_processor.qf1_source_block_at(state, block) {
                Ok(body) => body,
                Err(kaspa_database::prelude::StoreError::KeyNotFound(_)) => return Ok(None),
                Err(e) => return Err(std::io::Error::other(e)),
            };
            let material=kaspa_consensus_core::palw_tb1::panel_material::OriginalMaterial::from_accepted(&body,block)
                .map_err(|e| match e {
                    kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Decode(()) => std::io::Error::from(std::io::ErrorKind::InvalidData),
                    kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Resource(why) => std::io::Error::other(why.to_string()),
                })?;
            Ok(material.filter(|m|m.request_terms(block,claim).is_some()))
        })
    }

    fn palw_qf1_missing_original_page(&self, tip: BlockHash, after: Option<BlockHash>)
        -> std::io::Result<(Vec<(BlockHash, BlockHash)>, Option<BlockHash>)> {
        self.observe_material_page(tip, after, || {
            if tip == self.config.params.genesis.hash { return Ok((Vec::new(), None)); }
            self.read_holder_state(tip, |state, _| {
                let daa = state.last_point().map(|p| p.daa_score).unwrap_or(0);
                if self.config.params.palw_tb1_panel_policy_at(daa).is_none() {
                    return Ok((Vec::new(), None));
                }
                let (page, next) = state.qf1_source_inventory_page(after)?;
                let mut missing = Vec::new();
                let mut seen = std::collections::BTreeSet::new();
                let mut checked = std::collections::BTreeMap::new();
                for (claim, block) in page {
                    let court = state.qf1_material_required_at_tip(claim)?;
                    if !court && !state.qf1_award_source_pending(claim)? { continue; }
                    let close = state.qf1_source_close(claim);
                    if close.is_some() != state.qf1_deadlines(claim).is_some() {
                        return Err(std::io::ErrorKind::InvalidData.into());
                    }
                    if close.is_none() {
                        for hash in self.legacy_court_inventory(state,claim,block)?.1 {
                            if seen.insert(hash) { missing.push((claim,hash)); }
                        }
                        continue;
                    }
                    let limit = state.qf1_deadlines(claim).ok_or(std::io::ErrorKind::InvalidData)?.source_body_bytes;
                    for hash in std::iter::once(block).chain(close) {
                        let read = match checked.entry((hash, court)) {
                            std::collections::btree_map::Entry::Occupied(row) => *row.get(),
                            std::collections::btree_map::Entry::Vacant(row) => *row.insert(self.clocked_source_read(state, hash, court)?),
                        };
                        if read.check_limit(limit)?.needs_refill()? && seen.insert(hash) {
                            missing.push((claim, hash));
                        }
                    }
                }
                Ok((missing, next))
            })
        })
    }

    fn palw_qf1_import_original(&self, tip: BlockHash, claim: BlockHash, block: Block) -> std::io::Result<()> {
        use std::io::{Error, ErrorKind};
        self.read_holder_state(tip, |state, _| {
            let (expected, _) = state.qf1_original_receipt(claim).ok_or(ErrorKind::InvalidData)?;
            state.qf1_retention_end(claim).ok_or(ErrorKind::InvalidData)?;
            let daa = state.last_point().ok_or(ErrorKind::InvalidData)?.daa_score;
            if self.config.params.palw_tb1_panel_policy_at(daa).is_none() { return Err(ErrorKind::Unsupported.into()); }
            let hash = block.hash();
            let close = state.qf1_source_close(claim);
            if close.is_some() != state.qf1_deadlines(claim).is_some() { return Err(ErrorKind::InvalidData.into()); }
            let required = state.qf1_material_required_at_tip(claim)?;
            let Some(close) = close else {
                if !required { return Err(ErrorKind::WouldBlock.into()); }
                return self.import_legacy_court_source(state,claim,expected,&block);
            };
            // A released Court has no native extent to repair. Its independent
            // payment right still fixes *both* hashes in authenticated state.
            let award_only = !required && state.qf1_award_source_pending(claim)?
                && state.fast_final_payload_release(claim)?.is_some_and(|release|
                    release.terminal.kind == kaspa_consensus_core::palw_state_v2::court6h::CourtTerminalKindV1::ClosedVerified);
            let native = legacy_court::clocked_refill_native(
                (expected, close), hash, required, award_only, state.gc2_protocol_manifest()?.is_some(),
                |id| state.qf1_has_source_body(id),
            )?;
            if let Some(header) = self.storage.headers_store.get_header(hash).optional().map_err(reader_store_io_error)? {
                if header.hash != hash || kaspa_consensus_core::hashing::header::hash(&header)!=hash {
                    return Err(Error::new(ErrorKind::InvalidData,"retained source header identity mismatch"));
                }
            } else if !native && !award_only {
                return Err(Error::new(ErrorKind::WouldBlock, "legacy clocked Court needs its accepted header"));
            }
            crate::model::stores::qf1_legacy::verify_stored_body(&block, hash)?;
            if !kaspa_consensus_core::evm::evm_payload_matches_header(&block.header, &block.evm_payload) {
                return Err(ErrorKind::InvalidData.into());
            }
            let size = kaspa_consensus_core::palw_tb1::winner_clock::source_body_size(&block).ok_or(ErrorKind::InvalidData)?;
            if state.qf1_deadlines(claim).is_none_or(|clock| size > clock.source_body_bytes) { return Err(ErrorKind::InvalidData.into()); }
            let mut inventory = self.virtual_processor.qf1_legacy.lock();
            let batch = self.source_payload_batch(&block)?;
            if !native && (award_only || !self.storage.block_transactions_store.has(hash).map_err(reader_store_io_error)?) {
                let limit = self.config.params.palw_winner_material_stock_at(daa).ok_or(ErrorKind::InvalidData)?;
                return inventory.persist_bounded(&self.db, &block, batch, Some(limit));
            }
            if !batch.is_empty() {
                let mut options=rocksdb::WriteOptions::default();
                options.set_sync(true);
                self.db.write_opt(batch,&options).map_err(Error::other)?;
            }
            Ok(())
        })
    }

    fn palw_qf1_material_duties(
        &self, tip: BlockHash, actor: BlockHash, after: Option<BlockHash>, limit: usize,
    ) -> std::io::Result<kaspa_consensus_core::palw_tb1::panel_reply_carrier::PanelMaterialDuties> {
        self.read_holder_state(tip, |state, _| state.qf1_material_duties(actor, after, limit))
    }

    fn palw_qf1_material_duty(
        &self, tip: BlockHash, close: BlockHash, slot: u64, actor: BlockHash,
    ) -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::panel_reply_carrier::PanelReplayDuty>> {
        self.read_holder_state(tip, |state, _| {
            let duty = state.qf1_material_duty_for_slot(close, slot, actor)?;
            let params = &self.config.params;
            let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                params.net.to_string().as_bytes(), Some(params.genesis.hash),
            );
            if duty.as_ref().is_some_and(|draw| draw.chain != network.as_bytes()) {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "QF1 PANEL draw network mismatch"));
            }
            Ok(duty)
        })
    }

    fn palw_tb1_certified_exec(
        &self, tip: BlockHash, close: BlockHash,
    ) -> std::io::Result<(kaspa_consensus_core::palw_tb1::moe2_exec_close::Moe2ExecCloseReceipt,
        kaspa_consensus_core::palw_tb1::publication::ExecCertificateReceipt)> {
        self.read_holder_state(tip, |state, _| state.read_certified_exec(tip, close).map_err(std::io::Error::from))
    }

    fn palw_mad2_admission_authority(
        &self, parent: BlockHash,
    ) -> Result<Option<kaspa_consensus_core::palw_tb1::mad2_authority::AdmissionAuthorityReceipt>, String> {
        let params = &self.config.params;
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            return Err("MAD2 authority requires ConsensusV2".into());
        };
        let (tip, state) = self.virtual_processor.palw_v2_reader_state(&bundle.state)
            .map_err(|e| e.to_string())?.ok_or("MAD2 selected state unavailable")?;
        if tip != parent { return Err("MAD2 selected parent changed".into()); }
        let daa = state.last_point().map(|p| p.daa_score).unwrap_or(0);
        if params.palw_mad2_plan_at(daa).is_none() { return Ok(None); }
        state.mad2_admission_authority().map(Some).ok_or_else(|| "MAD2 assigned authority not enrolled".into())
    }

    fn market_lock_publication_v1(&self) -> std::io::Result<(u64, BlockHash, BlockHash)> {
        self.read_external_publication(self.lkg_virtual_state.load_versioned().0, ||
            self.virtual_processor.checked_lock_publication_v1(None, &mut || Ok(())))
    }

    fn with_market_lock_publication_v1(
        &self, generation: u64, tip: BlockHash, confirmed: BlockHash,
        action: &mut dyn FnMut() -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        self.issue_market_receipt(generation, tip, confirmed, action)
    }

    /// One authenticated market generation, selected block and protected prefix.
    /// Read-only even when no external lock or withdrawal policy exists.
    fn palw_order_publication_v1(&self) -> std::io::Result<(u64, BlockHash, BlockHash)> {
        self.read_external_publication(self.lkg_virtual_state.load_versioned().0, ||
            self.virtual_processor.checked_order_publication_v1())
    }

    /// Retained market move on a checked branch. The caller also pins
    /// the publication and opens the adjacent parent before using the row.
    fn palw_market_payment_v1(
        &self, tip: BlockHash, block: BlockHash, parent: BlockHash, order: BlockHash,
        leg: kaspa_consensus_core::palw_state_v2::moe3_order::batch::settlement::Leg,
    ) -> std::io::Result<(
        kaspa_consensus_core::palw_state_v2::moe3_order::batch::settlement::Payment,
        kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2,
    )> {
        self.virtual_processor.market_payment_v1(tip, block, parent, order, leg)
    }

    fn palw_market_credit_v1(
        &self,
        tip: BlockHash,
        payment: BlockHash,
        credit: kaspa_consensus_core::palw_autonomous_income::credit::PaymentAcceptance,
        point: TransactionOutpoint,
        row: kaspa_consensus_core::palw_state_v2::PalwPayoutV2,
    ) -> std::io::Result<()> {
        self.virtual_processor.check_market_credit_v1(tip, payment, credit, point, row)
    }

    /// Diagnostic rebuild against one checked publication. Never reserves orders.
    fn palw_market_capacity_v1(
        &self, publication: (u64, BlockHash, BlockHash),
    ) -> std::io::Result<kaspa_consensus_core::palw_state_v2::moe3_order::provisional::MarketCapacityV1> {
        self.virtual_processor.selected_market_capacity_v1(publication)
    }

    fn moe3_position_view(
        &self, parent: BlockHash, model: BlockHash, owner: BlockHash, spender: BlockHash,
        bond: Option<kaspa_consensus_core::palw_state_v2::PalwBondKeyV2>,
    ) -> std::io::Result<kaspa_consensus_core::palw_state_v2::moe3_order::PositionView> {
        use kaspa_consensus_core::market_external_v1::{PositionSettlement, PositionStatus, PrefixView};
        use std::io::ErrorKind;
        let generation = self.lkg_virtual_state.load_versioned().0;
        self.read_holder_state(parent, |state, _| {
            let mut view = state.moe3_position_view(model, owner, spender, bond)
                .map_err(|error| kaspa_consensus_core::palw_state_v2::moe3_award::SelectedStateError::attach(state.state_root(), error))?;
            let daa = state.last_point().ok_or(ErrorKind::WouldBlock)?.daa_score;
            let Some(tx) = self.config.params.palw_tx_profile_at(daa) else { return Ok(view) };
            let mut settlement = PositionSettlement {
                profile: tx.id(), safe: None, settled: None, settled_atoms: None,
                // POSITION can move inside the market. No external redemption
                // contract for these atoms has been activated.
                external_atoms: "0".into(), status: PositionStatus::Pending,
            };
            let read = || -> std::io::Result<_> {
                let profile = self.config.params.isolated_gc2_profile_at(daa).ok_or(ErrorKind::Unsupported)?;
                let processor = &self.virtual_processor;
                state.check_gc2_protocol_profile(Some(profile))?;
                if state.gc2_consensus_fault_receipt(profile.id())?.is_some() { return Err(ErrorKind::InvalidData.into()); }
                let (tip, confirmed, _) = processor.gc2_checked_market_publication_v1(profile)?;
                if tip != parent { return Err(ErrorKind::WouldBlock.into()); }
                processor.check_market_settlement_v1(confirmed)?;
                let snapshot = processor.palw_historical_state_checked_v1(confirmed)?;
                let safe = PrefixView { block: confirmed, root: snapshot.inner_root() };
                let balance = match snapshot.state().moe3_position_view(model, owner, spender, bond) {
                    Ok(previous) if previous.root == safe.root => Some(previous.balance),
                    Ok(_) => return Err(ErrorKind::InvalidData.into()),
                    Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied) => None,
                    Err(e) => return Err(e),
                };
                processor.check_palw_historical_state_v1(&snapshot)?;
                Ok((safe, balance))
            };
            match self.read_external_publication(generation, read) {
                Ok((safe, balance)) => {
                    settlement.safe = Some(safe);
                    if let Some(atoms) = balance {
                        settlement.settled = Some(safe);
                        settlement.settled_atoms = Some(atoms.to_string());
                        settlement.status = if safe.block == parent { PositionStatus::Settled } else { PositionStatus::Provisional };
                    }
                }
                Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::NotFound) => {}
                Err(_) => settlement.status = PositionStatus::SafetyStop,
            }
            if self.lkg_virtual_state.load_versioned().0 != generation { return Err(ErrorKind::WouldBlock.into()); }
            settlement.validate_position_v1(PrefixView { block: parent, root: view.root }, view.balance)
                .map_err(|why| std::io::Error::new(ErrorKind::InvalidData, why))?;
            view.settlement = Some(settlement);
            Ok(view)
        })
    }

    fn palw_moe3_check_funding_source(
        &self, parent: BlockHash, daa: u64, job: kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        contract: kaspa_consensus_core::palw_state_v2::moe3_award::SourceContract,
    ) -> std::io::Result<()> {
        use kaspa_consensus_core::palw_model_market_v1::moe2::{Moe2WorkerPlan, award_reference::Moe2AwardSource};
        use std::io::{Error, ErrorKind};
        if !self.config.params.palw_fow1_public_final_active_at(daa) { return Err(ErrorKind::Unsupported.into()); }
        use kaspa_consensus_core::palw_state_v2::moe3_award::{FundingError, SelectedStateError};
        self.read_holder_state(parent, |state, _| {
            let read = || {
                use kaspa_consensus_core::palw_state_v2::moe3_award::SourceContract;
                if state.qf1_has_deferred_award(job.claim) != (contract == SourceContract::Deferred)
                    || !contract.matches_source(self.config.params.moe3_market_burn_active(daa))
                {
                    return Err(Error::new(ErrorKind::InvalidInput, "MOE3 source script differs from the retained award contract"));
                }
                let original = state.moe3_funding_status(job, daa, self.config.params.palw_current_protocol_cut())
                    .map_err(FundingError::into_io)?;
                let block = self.virtual_processor.qf1_source_block_at(state, original).map_err(|error| match error {
                    kaspa_database::prelude::StoreError::DataInconsistency(_) => Error::new(ErrorKind::InvalidData, error),
                    other => Error::other(other),
                })?;
                use kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1;
                kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, original).map_err(|error| match error {
                    NativeDecodeErrorV1::Decode(()) => Error::from(ErrorKind::InvalidData),
                    NativeDecodeErrorV1::Resource(why) => Error::other(why.to_string()),
                })?;
                let source = Moe2AwardSource::from_transactions(block.transactions.iter()).map_err(|e| Error::new(ErrorKind::InvalidData, e.reason()))?;
                if source.reference != job { return Err(Error::new(ErrorKind::InvalidInput, FundingError::SourceMismatch)); }
                let (slot, _) = self.virtual_processor.read_private_moe2_reserved_terms(parent, source).map_err(Error::other)?;
                if slot.quote.plan != Moe2WorkerPlan::Moe3Atoms { return Err(Error::new(ErrorKind::Unsupported, "funding request names a legacy MOE2 job")); }
                if state.fast_final_contract_exists(job.claim)? {
                    self.virtual_processor.minimal_source_quote_v1(state,job,daa)?
                        .ok_or_else(||Error::new(ErrorKind::InvalidData,"minimal source lost original reward authority"))?;
                }
                Ok(())
            };
            read().map_err(|error| SelectedStateError::attach(state.state_root(), error))
        })
    }

    fn palw_mad2_pending_marker(
        &self, parent: BlockHash, network: [u8; 64], anchor: BlockHash,
    ) -> std::io::Result<Option<[u8; 64]>> {
        use std::io::{Error, ErrorKind};
        let params = &self.config.params;
        if !params.private_mad2_ballot_ledger() && params.palw_common_admission_v1_fence().is_none() && !params.private_common_admission() {
            return Err(ErrorKind::Unsupported.into());
        }
        let domain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            params.net.to_string().as_bytes(), Some(params.genesis.hash),
        );
        if domain.as_bytes() != network {
            return Err(Error::new(ErrorKind::InvalidInput, "MAD2 opening outside assigned network"));
        }
        self.read_holder_state(parent, |state, _| {
            let daa = state.last_point().ok_or_else(|| Error::other("missing selected point"))?.daa_score;
            if params.palw_common_admission_active_at(daa) {
                let Some(proposal) = state.common_admission_pending(anchor, daa) else { return Ok(None) };
                let authority = if params.public_model_profile_at(daa).is_some() {
                    state.frozen_admission_authority(anchor)
                } else {
                    state.mad2_admission_authority()
                }.ok_or_else(|| Error::other("missing opening authority"))?;
                return Ok(Some(proposal.commitment(authority)));
            }
            if !params.private_mad2_ballot_ledger() { return Err(ErrorKind::Unsupported.into()); }
            let Some(proposal) = state.mad2_open_proposal(anchor) else { return Ok(None) };
            let authority = state.mad2_admission_authority().ok_or_else(|| Error::new(ErrorKind::InvalidData, "missing MAD2 authority"))?;
            Ok(Some(proposal.commitment(authority.block, authority.marker)))
        })
    }

    fn palw_bmr1_review_collateral(
        &self, parent: BlockHash, case_id: BlockHash,
    ) -> std::io::Result<Option<kaspa_consensus_core::palw_bmr1::ReviewCollateral>> {
        self.read_holder_state(parent, |state, _| {
            let point = state.last_point().ok_or_else(|| std::io::Error::other("missing BMR1 selected point"))?;
            if !self.config.params.palw_common_admission_active_at(point.daa_score) {
                return Err(std::io::ErrorKind::Unsupported.into());
            }
            let Some(review) = state.bmr1_review_collateral(case_id, point.daa_score).map_err(std::io::Error::other)? else {
                return Ok(None);
            };
            use crate::model::stores::virtual_state::VirtualStateStoreReader;
            let stores = self.virtual_stores.read();
            if stores.state.get().map_err(std::io::Error::other)?.ghostdag_data.selected_parent != parent {
                return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "BMR1 selected parent changed"));
            }
            let funded = review.funding_available(|outpoint| {
                UtxoSetStoreReader::get(&stores.utxo_set, outpoint).optional()
                    .map(|entry| entry.map(|v| v.amount)).map_err(std::io::Error::other)
            })?;
            Ok(funded.then_some(review))
        })
    }

    fn palw_model_metadata_scope(
        &self, parent: BlockHash, model: BlockHash, anchor: BlockHash,
    ) -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::mad2_admission::metadata::Scope>> {
        self.read_model_metadata(parent, model, anchor, |scope, _| Ok(scope))
    }

    fn palw_verify_model_metadata(
        &self, parent: BlockHash, model: BlockHash, bundle: &kaspa_consensus_core::palw_tb1::mad2_admission::metadata::Bundle,
    ) -> std::io::Result<BlockHash> {
        self.read_model_metadata(parent, model, bundle.draft.scope.anchor, |scope, daa| {
            let selected = scope.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "no selected metadata assignment"))?;
            bundle.verify(&selected, daa)
        })
    }

    fn palw_common_admission_decision(
        &self, parent: BlockHash, accepted: BlockHash,
    ) -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::mad2_admission::AdmissionDecision>> {
        self.read_holder_state(parent, |state, _| {
            let daa = state.last_point().map(|p| p.daa_score).unwrap_or(0);
            if !self.config.params.palw_common_admission_active_at(daa) {
                return Err(std::io::ErrorKind::Unsupported.into());
            }
            Ok(state.common_admission_decision(accepted))
        })
    }

    fn palw_mad2_latest_additional_ballot(
        &self, parent: BlockHash, model: &kaspa_consensus_core::palw_qf1::readout_court::ReadoutRegistration, disclosure: &[u8],
    ) -> Result<Option<(BlockHash, kaspa_consensus_core::palw_tb1::mad2_quorum::VerifiedBallot)>, String> {
        let params = &self.config.params;
        if !params.private_mad2_generations() { return Err("MAD2 quorum generations unavailable".into()); }
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            return Err("MAD2 quorum requires ConsensusV2".into());
        };
        let (tip, state) = self.virtual_processor.palw_v2_reader_state(&bundle.state)
            .map_err(|e| e.to_string())?.ok_or("MAD2 selected state unavailable")?;
        if parent != tip { return Err("MAD2 selected parent changed".into()); }
        model.latest_additional_ballot(&state, params, disclosure).map_err(str::to_owned)
    }

    fn palw_mad2_verified_ballot(
        &self, parent: BlockHash, network: [u8; 64], accepted: BlockHash,
    ) -> Result<Option<kaspa_consensus_core::palw_tb1::mad2_quorum::VerifiedBallot>, String> {
        let params = &self.config.params;
        let domain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            params.net.to_string().as_bytes(), Some(params.genesis.hash),
        );
        if !params.private_mad2_ballot_ledger() { return Ok(None); }
        if domain.as_bytes() != network {
            return Err("MAD2 ballot outside assigned network".into());
        }
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            return Err("MAD2 ballot requires ConsensusV2".into());
        };
        let (tip, state) = self.virtual_processor.palw_v2_reader_state(&bundle.state)
            .map_err(|e| e.to_string())?.ok_or("MAD2 selected state unavailable")?;
        if tip != parent { return Err("MAD2 selected parent changed".into()); }
        state.mad2_verified_ballot(accepted).map(Some).ok_or_else(|| "no retained MAD2 ballot at this parent".into())
    }

    fn palw_additional_qf1_kernel_contract(
        &self,
        parent: BlockHash,
        model: &kaspa_consensus_core::palw_qf1::readout_court::ReadoutRegistration,
        disclosure: &[u8],
    ) -> Result<BlockHash, String> {
        let params = &self.config.params;
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            return Err("MAD2 requires ConsensusV2".into());
        };
        let (tip, state) = self
            .virtual_processor
            .palw_v2_reader_state(&bundle.state)
            .map_err(|e| e.to_string())?
            .ok_or("MAD2 selected state unavailable")?;
        if tip != parent {
            return Err("MAD2 selected parent changed".into());
        }
        model.additional_kernel_contract(&state, params, disclosure).map_err(str::to_owned)
    }

    fn palw_non_genesis_control_target_v1(&self, parent: BlockHash, class: BlockHash, artifact: BlockHash) -> Result<bool, String> {
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return Err("model-control target requires PALW ConsensusV2".into());
        };
        let (tip, state) = self
            .virtual_processor
            .palw_v2_reader_state(&bundle.state)
            .map_err(|e| e.to_string())?
            .ok_or("model-control selected state unavailable")?;
        if tip != parent {
            return Err("model-control selected parent changed".into());
        }
        let genesis = bundle.is_genesis_model_registration(&state, &self.config.params.genesis, class, artifact)?;
        Ok(!genesis)
    }

    fn palw_producer_context_v1(&self, parent: BlockHash, daa: u64, root: kaspa_hashes::Hash64) -> Result<u64, String> {
        self.virtual_processor.palw_producer_context_v1(parent, daa, root)
    }

    fn palw_producer_view_current_v1(&self, parent: BlockHash, daa: u64, epoch: u64) -> bool {
        let Ok((tip, snapshot)) = self.checked_sink_snapshot_v1() else { return false };
        if tip != parent || snapshot.daa_score != daa {
            return false;
        }
        // Reuse the nonblocking identity and import checks. No guard survives
        // this call and GC2 uses its validated ledger tip, not the DAG parent.
        let view = kaspa_consensus_core::palw_producer_v2::PalwProviderDaCurrentViewV1::new(daa, epoch, snapshot);
        // Give a concurrent writer a bounded opportunity to finish. Keep
        // the original Arc and epoch pinned across all checks. Never adopt
        // another selected view under an earlier authorization.
        for _ in 0..2 {
            if self.palw_provider_da_view_current_v1(&view) {
                return true;
            }
            std::thread::yield_now();
        }
        self.palw_provider_da_view_current_v1(&view)
    }

    fn palw_fp_commitment_price_v1(
        &self,
        class_id: kaspa_hashes::Hash64,
        prompt_token_ids: Vec<u32>,
        prompt_tokens: u32,
        decode_tokens_executed: u32,
        work_leaves: u64,
        bond: Option<kaspa_consensus_core::tx::TransactionOutpoint>,
    ) -> Option<kaspa_consensus_core::palw_state_v2::PalwFpPriceAnswerV1> {
        self.virtual_processor.palw_fp_commitment_price_impl(
            class_id,
            &prompt_token_ids,
            prompt_tokens,
            decode_tokens_executed,
            work_leaves,
            bond,
        )
    }

    fn palw_fp_commitment_price_answered_v1(
        &self,
        commitment: &kaspa_consensus_core::palw_freeprompt_v3::PalwFreePromptCommitmentV3,
        prompt_token_ids: &[u32],
        answer: &[u32],
    ) -> Option<kaspa_consensus_core::palw_state_v2::PalwFpPriceAnswerV1> {
        self.virtual_processor.palw_fp_commitment_price_answered_impl(commitment, prompt_token_ids, answer)
    }

    fn palw_fp_spendable_v3(
        &self,
        bond: kaspa_consensus_core::tx::TransactionOutpoint,
    ) -> Vec<kaspa_consensus_core::palw_freeprompt_v3::PalwFpSpendableQuantumV3> {
        self.palw_fp_spendable_with_parent_v3(bond).map_or_else(Vec::new, |(_, rows)| rows)
    }

    fn palw_fp_spendable_at_virtual_v3(
        &self,
        bond: kaspa_consensus_core::tx::TransactionOutpoint,
    ) -> Option<(BlockHash, u64, Vec<kaspa_consensus_core::palw_freeprompt_v3::PalwFpSpendableQuantumV3>)> {
        self.virtual_processor.palw_fp_spendable_at_virtual_v3_impl(bond)
    }

    fn palw_locked_bond_outpoints_checked_v3(
        &self,
    ) -> Result<Vec<kaspa_consensus_core::tx::TransactionOutpoint>, kaspa_consensus_core::palw_state_v2::PalwStateV2Error> {
        self.virtual_processor.palw_locked_bond_outpoints_checked_v3_impl()
    }

    fn palw_locked_bond_outpoints_with_point_v1(
        &self,
    ) -> Result<(BlockHash, u64, Vec<TransactionOutpoint>), kaspa_consensus_core::palw_state_v2::PalwStateV2Error> {
        self.virtual_processor.palw_locked_bond_outpoints_with_point_v1_impl()
    }

    fn palw_locked_bond_outpoints_v2(&self) -> Vec<kaspa_consensus_core::tx::TransactionOutpoint> {
        self.virtual_processor.palw_locked_bond_outpoints_v2_impl()
    }

    fn palw_partition_refusal_v1(&self) -> Option<kaspa_consensus_core::api::PalwPartitionRefusalV1> {
        self.virtual_processor.palw_partition_refusal_v1()
    }

    /// ADR-0078 Decision 5, on the node: the materialized tip, then [`palw_derived_claim_view_v1`].
    ///
    /// The state store's tip is a snapshot read like every other `palw_*` answer here, and the
    /// arithmetic is the free function below so a test can put the same question to a folded state
    /// without a store — the read a consumer makes and the read the transition just wrote must be
    /// the same read.
    #[allow(clippy::type_complexity)]
    fn palw_derived_artifacts_v1(
        &self,
        claim_id: kaspa_hashes::Hash64,
    ) -> Option<(
        kaspa_consensus_core::palw_state_v2::PalwClaimStateV2,
        Vec<u8>,
        Vec<(kaspa_consensus_core::palw_derived_v1::PalwDerivedKeyV1, kaspa_consensus_core::palw_derived_v1::PalwDerivedRowV1)>,
    )> {
        let state_params = match &self.config.params.palw_consensus_mode {
            kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) => &bundle.state,
            _ => return None,
        };
        // Audit M-7: the shared materialization, so a read path cannot cost the node a whole
        // re-rooting of the PALW state per unauthenticated call.
        let (_chain_point, state) = self.virtual_processor.palw_v2_reader_state(state_params).ok().flatten()?;
        palw_derived_claim_view_v1(&state, claim_id)
    }

    fn palw_material_retention_owed_v1(&self, claim: kaspa_hashes::Hash64) -> Result<bool, String> {
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(_) = &self.config.params.palw_consensus_mode else {
            return Ok(false);
        };
        self.selected_material_owed(claim).map(|(owed, _)| owed)
    }

    fn palw_material_gc_pinned_v1(&self, claim: Hash64) -> Result<bool, String> {
        self.material_reorg_pinned(claim, false).map(|observation| observation.0)
    }

    fn palw_material_gc_recheck_v1(&self, claim: Hash64) -> Result<bool, String> {
        self.material_reorg_pinned(claim, true).map(|observation| observation.0)
    }

    fn palw_material_gc_observed_v1(
        &self,
        claim: Hash64,
        recheck: bool,
    ) -> Result<kaspa_consensus_core::api::PalwMaterialGcObservationV1, String> {
        self.material_reorg_pinned(claim, recheck)
    }

    fn palw_with_material_gc_cut_v1(
        &self,
        selected: Option<(Hash64, u64)>,
        claims: &[Hash64],
        action: &mut dyn FnMut() -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        self.with_material_gc_cut(selected, claims, action)
    }

    fn palw_material_income_hold_until_v1(&self, claim: kaspa_hashes::Hash64) -> Option<u64> {
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return None;
        };
        let Ok((generation, tip, before)) = self.checked_sink_io_v1() else { return Some(u64::MAX) };
        if !self.config.params.palw_material_income_active_at(before.daa_score) {
            return None;
        }
        let epoch = self.material_import_epoch().ok();
        let snapshot = self.virtual_processor.palw_resident_at_v1(tip);
        palw_material_hold::material_hold_from_snapshot_v1(
            true,
            epoch.is_some() && epoch == self.material_import_epoch().ok()
                && self.checked_sink_io_v1().is_ok_and(|(v, at, _)| (v, at) == (generation, tip)),
            tip,
            snapshot,
            |state| state.material_income_hold_until_v1(&bundle.state, claim),
        )
    }

    fn palw_native_material_provider_authority_v3(
        &self,
        checkpoint: BlockHash,
        header: &Header,
        ready: &kaspa_consensus_core::palw_attempt_material_v3::PalwAttemptMaterialEnvelopeV3,
    ) -> Result<kaspa_consensus_core::palw_attempt_material_v3::PalwNativeMaterialProviderAuthorityV3, String> {
        self.virtual_processor.palw_native_material_provider_authority_v3_impl(checkpoint, header, ready)
    }
    fn palw_native_material_provider_authority_v4(
        &self,
        checkpoint: BlockHash,
        header: &Header,
        ready: &kaspa_consensus_core::palw_attempt_material_v3::PalwAttemptMaterialEnvelopeV3,
    ) -> Result<kaspa_consensus_core::api::PalwNativeMaterialProviderAuthorityV4, String> {
        self.virtual_processor.palw_native_material_provider_authority_v4_impl(&self.config.params, checkpoint, header, ready)
    }
    fn palw_native_routing_execution_authority_v2(
        &self,
        checkpoint: BlockHash,
        candidate: &Header,
        job: &kaspa_consensus_core::palw_v2::PalwJobContextV2,
        executor: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Result<Option<Arc<kaspa_consensus_core::palw_reader_router_v2::PalwNativeRoutingExecutionAuthorityV2>>, String> {
        self.virtual_processor.palw_native_routing_execution_authority_v2_impl(
            &self.config.params,
            checkpoint,
            candidate,
            job,
            executor,
        )
    }
    fn palw_native_routing_fp_work_authority_v2(
        &self,
        fp: &kaspa_consensus_core::palw_freeprompt_v3::PalwFreePromptJobV3,
        job: &kaspa_consensus_core::palw_v2::PalwJobContextV2,
    ) -> Result<
        Option<Arc<kaspa_consensus_core::palw_reader_router_v2::PalwNativeRoutingWorkAuthorityV2>>,
        kaspa_consensus_core::palw_reader_router_v2::PalwNativeRoutingWorkFaultV2,
    > {
        self.virtual_processor.palw_native_routing_fp_work_authority_v2_impl(&self.config.params, fp, job)
    }
    fn palw_native_routing_rider_work_authority_v2(
        &self,
        job: &kaspa_consensus_core::palw_v2::PalwJobContextV2,
        executor: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        lead: kaspa_consensus_core::Hash64,
        index: u32,
        retention: u64,
    ) -> Result<
        Option<Arc<kaspa_consensus_core::palw_reader_router_v2::PalwNativeRoutingWorkAuthorityV2>>,
        kaspa_consensus_core::palw_reader_router_v2::PalwNativeRoutingWorkFaultV2,
    > {
        self.virtual_processor.palw_native_routing_rider_work_authority_v2_impl(
            &self.config.params,
            job,
            executor,
            lead,
            index,
            retention,
        )
    }
    fn palw_native_routing_refresh_work_authority_v2(
        &self,
        original: &kaspa_consensus_core::palw_reader_router_v2::PalwNativeRoutingWorkAuthorityV2,
    ) -> Result<
        Arc<kaspa_consensus_core::palw_reader_router_v2::PalwNativeRoutingWorkAuthorityV2>,
        kaspa_consensus_core::palw_reader_router_v2::PalwNativeRoutingWorkFaultV2,
    > {
        self.virtual_processor.palw_native_routing_refresh_work_authority_v2_impl(&self.config.params, original)
    }
    fn palw_native_routing_claim_authority_v2(
        &self,
        claim: Hash64,
        job: &kaspa_consensus_core::palw_v2::PalwJobContextV2,
    ) -> Result<Option<Arc<kaspa_consensus_core::palw_reader_router_v2::PalwNativeRoutingClaimAuthorityV2>>, String> {
        self.virtual_processor.palw_native_routing_claim_authority_v2_impl(&self.config.params, claim, job)
    }
    fn palw_paid_material_generation_snapshot_v5(
        &self,
        original: &kaspa_consensus_core::palw_state_v2::PalwConsensusObjectV2,
    ) -> Result<kaspa_consensus_core::palw_paid_material_generation_v5::PalwPaidMaterialGenerationSnapshotV5, String> {
        use kaspa_consensus_core::{
            palw_paid_claim_observation_v5::NativePaidClaimSnapshotV5,
            palw_paid_material_generation_v5::{PalwPaidMaterialGenerationSnapshotV5, paid_material_generation_for_original_v5},
        };
        if self.config.params.palw_claim_challenge_v2.is_none() || self.config.params.palw_material_release_recovery_v2.is_none() {
            return Err("own paid generation requires explicit paid/recovery capabilities".into());
        }
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return Err("own paid generation requires ConsensusV2".into());
        };
        let before = self.lkg_virtual_state.load();
        let (import, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable || import.active.is_some() {
            return Err("own paid generation import incomplete".into());
        }
        let (checkpoint, state) = self
            .virtual_processor
            .palw_v2_reader_state(&bundle.state)
            .map_err(|e| e.to_string())?
            .ok_or("own paid generation state absent")?;
        if checkpoint != before.ghostdag_data.selected_parent || state.last_point().is_none_or(|p| p.block != checkpoint) {
            return Err("own paid generation point differs from selected parent".into());
        }
        let generation = paid_material_generation_for_original_v5(&state, original).map_err(|e| e.to_string())?;
        let result = PalwPaidMaterialGenerationSnapshotV5 {
            snapshot: NativePaidClaimSnapshotV5 {
                checkpoint,
                state_point: checkpoint,
                state_root: self.virtual_processor.palw_committed_root_v1(&state),
                daa: before.daa_score,
                import_epoch: import.epoch,
            },
            generation,
        };
        let after = self.lkg_virtual_state.load();
        let (end, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable
            || end.active.is_some()
            || end.epoch != import.epoch
            || checkpoint != after.ghostdag_data.selected_parent
            || before.daa_score != after.daa_score
        {
            return Err("own paid generation changed point/clock/import generation".into());
        }
        Ok(result)
    }
    fn palw_paid_claim_observation_v5(
        &self,
        base: kaspa_hashes::Hash64,
    ) -> Result<
        kaspa_consensus_core::palw_native_resource_v1::NativeRetainedV1<
            kaspa_consensus_core::palw_paid_claim_observation_v5::NativePaidClaimObservationV5,
        >,
        String,
    > {
        use kaspa_consensus_core::palw_paid_claim_observation_v5::{NativePaidClaimSnapshotV5, native_paid_claim_observation_v5};
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return Err("native paid observations require ConsensusV2".into());
        };
        let before = self.lkg_virtual_state.load();
        let (import, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable || import.active.is_some() {
            return Err("native paid observation import is incomplete".into());
        }
        let (checkpoint, state) = self
            .virtual_processor
            .palw_v2_reader_state(&bundle.state)
            .map_err(|e| e.to_string())?
            .ok_or("native paid observation state absent")?;
        let point = state.last_point().ok_or("native paid observation state point absent")?;
        if checkpoint != before.ghostdag_data.selected_parent || point.block != checkpoint {
            return Err("native paid observation is not the own selected parent".into());
        }
        let snapshot = NativePaidClaimSnapshotV5 {
            checkpoint,
            state_point: point.block,
            state_root: self.virtual_processor.palw_committed_root_v1(&state),
            daa: before.daa_score,
            import_epoch: import.epoch,
        };
        let observed = native_paid_claim_observation_v5(&state, snapshot, base).map_err(|e| e.to_string())?;
        let after = self.lkg_virtual_state.load();
        let (end, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable
            || end.active.is_some()
            || import.epoch != end.epoch
            || checkpoint != after.ghostdag_data.selected_parent
            || before.daa_score != after.daa_score
        {
            return Err("native paid observation changed own point/clock/import generation".into());
        }
        Ok(observed)
    }
    fn palw_paid_bootstrap_observation_v6(
        &self,
        base: Hash64,
    ) -> Result<
        kaspa_consensus_core::palw_native_resource_v1::NativeRetainedV1<
            kaspa_consensus_core::palw_paid_claim_observation_v6::NativePaidBootstrapObservationV6,
        >,
        String,
    > {
        use kaspa_consensus_core::{
            palw_paid_claim_observation_v5::NativePaidClaimSnapshotV5,
            palw_paid_claim_observation_v6::native_paid_bootstrap_observation_v6,
        };
        let before = self.lkg_virtual_state.load();
        let fence = self
            .config
            .params
            .palw_paid_bootstrap_source_v6
            .filter(|f| {
                f.activation != kaspa_consensus_core::config::params::ForkActivation::never()
                    && f.activation.is_active(before.daa_score)
            })
            .ok_or("own V6 paid observation capability is dormant")?;
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return Err("own V6 paid observation requires ConsensusV2".into());
        };
        if !bundle.state.paid_bootstrap_source_v6_mirror_matches(fence.activation.daa_score(), &fence.policy) {
            return Err("own V6 paid observation Params mirror differs".into());
        }
        let (import, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable || import.active.is_some() {
            return Err("own V6 paid observation import incomplete".into());
        }
        let (checkpoint, state) = self
            .virtual_processor
            .palw_v2_reader_state(&bundle.state)
            .map_err(|e| e.to_string())?
            .ok_or("own V6 paid observation state absent")?;
        let point = state.last_point().ok_or("own V6 paid observation state point absent")?;
        if checkpoint != before.ghostdag_data.selected_parent || point.block != checkpoint {
            return Err("own V6 paid observation is not the current selected parent".into());
        }
        let observed = native_paid_bootstrap_observation_v6(
            &state,
            NativePaidClaimSnapshotV5 {
                checkpoint,
                state_point: point.block,
                state_root: self.virtual_processor.palw_committed_root_v1(&state),
                daa: before.daa_score,
                import_epoch: import.epoch,
            },
            base,
            fence.policy,
        )
        .map_err(|e| e.to_string())?;
        let after = self.lkg_virtual_state.load();
        let (end, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable
            || end.active.is_some()
            || end.epoch != import.epoch
            || checkpoint != after.ghostdag_data.selected_parent
            || before.daa_score != after.daa_score
        {
            return Err("own V6 paid observation changed point/clock/import generation".into());
        }
        Ok(observed)
    }
    fn palw_source_bootstrap_observation_v1(
        &self,
        work: kaspa_hashes::Hash64,
    ) -> Result<
        kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapObservationV1,
        kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1,
    > {
        use kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1 as F;
        use kaspa_consensus_core::palw_state_v2::PalwStateV2Error as E;
        let observed = self.palw_source_bootstrap_epoch_observation_v1()?;
        let fault = |error: E| match error {
            E::NativeResource(why) => F::Capacity(why),
            E::NativeContextUnavailable(why) => why,
            _ => F::StoreUnreadable,
        };
        if observed.state.source_bootstrap_work_v1(work).map_err(fault)?.is_none() {
            return Err(F::HistoryUnavailable);
        }
        observed.state.source_bootstrap_check_work_authority_v1(work).map_err(fault)?;
        let after = self.lkg_virtual_state.load();
        let import_fault = |error: kaspa_consensus_core::errors::pruning::PruningImportError| {
            use kaspa_consensus_core::errors::pruning::PruningImportError as I;
            match error {
                I::PruningPointImportContextUnavailable(_, _)
                | I::PruningImportSessionRefused { .. }
                | I::ImportedPalwStateHeaderMissing(_)
                | I::MissingPointedPruningPoint
                | I::PruningPointsWrongGenesis(_, _) => F::HistoryUnavailable,
                _ => F::StoreUnreadable,
            }
        };
        let (import, stable) = self.virtual_processor.pruning_import_status().map_err(import_fault)?;
        if !stable
            || import.active.is_some()
            || import.epoch != observed.import_epoch
            || after.ghostdag_data.selected_parent != observed.checkpoint
            || after.daa_score != observed.virtual_daa
        {
            return Err(F::HistoryUnavailable);
        }
        Ok(observed)
    }
    fn palw_source_bootstrap_epoch_observation_v1(
        &self,
    ) -> Result<
        kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapObservationV1,
        kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1,
    > {
        use kaspa_consensus_core::palw_source_bootstrap_v1::{
            PalwSourceBootstrapContextFaultV1 as F, PalwSourceBootstrapObservationV1,
        };
        use kaspa_consensus_core::palw_state_v2::PalwStateV2Error as E;
        let fault = |e: kaspa_database::prelude::StoreError| match e {
            kaspa_database::prelude::StoreError::KeyNotFound(_) => F::HistoryUnavailable,
            kaspa_database::prelude::StoreError::LocalResourceUnavailable(_) => F::CapacityUnavailable,
            _ => F::StoreUnreadable,
        };
        let import_fault = |error: kaspa_consensus_core::errors::pruning::PruningImportError| {
            use kaspa_consensus_core::errors::pruning::PruningImportError as I;
            match error {
                I::PruningPointImportContextUnavailable(_, _)
                | I::PruningImportSessionRefused { .. }
                | I::ImportedPalwStateHeaderMissing(_)
                | I::MissingPointedPruningPoint
                | I::PruningPointsWrongGenesis(_, _) => F::HistoryUnavailable,
                _ => F::StoreUnreadable,
            }
        };
        let state_fault = |e: E| match e {
            E::NativeResource(why) => F::Capacity(why),
            E::NativeContextUnavailable(why) => why,
            _ => F::StoreUnreadable,
        };
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return Err(F::HistoryUnavailable);
        };
        let before = self.lkg_virtual_state.load();
        let fence = self
            .config
            .params
            .palw_selected_source_bootstrap_v1
            .as_ref()
            .filter(|f| f.at != kaspa_consensus_core::config::params::ForkActivation::never() && f.at.is_active(before.daa_score))
            .ok_or(F::HistoryUnavailable)?;
        let (import, stable) = self.virtual_processor.pruning_import_status().map_err(import_fault)?;
        if !stable || import.active.is_some() {
            return Err(F::HistoryUnavailable);
        }
        let (checkpoint, state) =
            self.virtual_processor.palw_v2_reader_state(&bundle.state).map_err(fault)?.ok_or(F::HistoryUnavailable)?;
        if checkpoint != before.ghostdag_data.selected_parent || state.last_point().is_none_or(|p| p.block != checkpoint) {
            return Err(F::HistoryUnavailable);
        }
        let epoch = state.source_bootstrap_epoch_v1().map_err(state_fault)?.ok_or(F::HistoryUnavailable)?;
        if epoch.context.policy != fence.policy {
            return Err(F::StoreUnreadable);
        }
        state.source_bootstrap_check_epoch_authority_v1().map_err(state_fault)?;
        let after = self.lkg_virtual_state.load();
        let (after_import, stable) = self.virtual_processor.pruning_import_status().map_err(import_fault)?;
        if !stable
            || after_import.active.is_some()
            || import.epoch != after_import.epoch
            || checkpoint != after.ghostdag_data.selected_parent
            || before.daa_score != after.daa_score
        {
            return Err(F::HistoryUnavailable);
        }
        Ok(PalwSourceBootstrapObservationV1 { checkpoint, virtual_daa: before.daa_score, import_epoch: import.epoch, state })
    }
    fn palw_monetary_material_covenants_v1(
        &self,
    ) -> Result<Vec<kaspa_consensus_core::palw_monetary_material_v1::PalwMonetaryMaterialRowV1>, String> {
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return Err("monetary material requires ConsensusV2".into());
        };
        let (version, tip, _before) = self.checked_sink_generation_v1().map_err(|e| e.to_string())?;
        let (import, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable || import.active.is_some() {
            return Err("monetary material view has an incomplete import".into());
        }
        let (point, state) = self
            .virtual_processor
            .palw_v2_reader_state(&bundle.state)
            .map_err(|e| e.to_string())?
            .ok_or("monetary material state is missing")?;
        let (after_version, after_tip, _after) = self.checked_sink_generation_v1().map_err(|e| e.to_string())?;
        let (after_import, after_stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !after_stable
            || after_import.active.is_some()
            || import.epoch != after_import.epoch
            || point != after_tip || tip != point || version != after_version
        {
            return Err("monetary material view changed generation or returned an old tip".into());
        }
        state.assert_monetary_material_consistency_v1(&bundle.state).map_err(|e| e.to_string())?;
        Ok(state.monetary_material_rows_v1())
    }

    fn palw_material_recovery_observation_v4(
        &self,
    ) -> Result<
        kaspa_consensus_core::palw_native_resource_v1::NativeRetainedV1<
            kaspa_consensus_core::palw_material_recovery_observation_v4::NativeRecoveryObservationV4,
        >,
        String,
    > {
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return Err("recovery observation requires ConsensusV2".into());
        };
        let (version, tip, before) = self.checked_sink_generation_v1().map_err(|e| e.to_string())?;
        let (import, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable || import.active.is_some() {
            return Err("recovery observation import incomplete".into());
        }
        let policy = bundle.state.material_release_recovery_at_v2(before.daa_score).ok_or("recovery observation gate dormant")?;
        let (point, state) = self
            .virtual_processor
            .palw_v2_reader_state(&bundle.state)
            .map_err(|e| e.to_string())?
            .ok_or("recovery observation state absent")?;
        if point != tip {
            return Err("recovery observation is not the accepted sink".into());
        }
        let finalized = self.palw_finalized_material_recovery_state_v2()?;
        let result = kaspa_consensus_core::palw_material_recovery_observation_v4::native_recovery_observation_v4(
            &state,
            point,
            before.daa_score,
            import.epoch,
            finalized.as_ref().map(|(pin, _, state)| (*pin, &***state)),
            policy.max_reserved_contracts,
        )?;
        let (after_version, after_tip, after) = self.checked_sink_generation_v1().map_err(|e| e.to_string())?;
        let (after_import, after_stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !after_stable
            || after_import.active.is_some()
            || after_import.epoch != import.epoch
            || point != after_tip || version != after_version
            || before.daa_score != after.daa_score
        {
            return Err("recovery observation changed native/import generation".into());
        }
        Ok(result)
    }

    /// RFC-0008 PAV3: the same coherent tip read as [`Self::palw_monetary_material_covenants_v1`], with the canonical session
    /// selected by the ONE rule `verify_prior` re-runs and the rows/bonds taken from that single state snapshot.
    fn palw_native_session_v3(
        &self,
        attempt: &kaspa_consensus_core::palw_attempt_v2::PalwAttemptUnsignedV2,
        daa: u64,
    ) -> Result<
        (
            BlockHash,
            Option<(
                kaspa_consensus_core::palw_monetary_material_v1::PalwMonetaryMaterialRowV1,
                Vec<(kaspa_consensus_core::palw_state_v2::PalwBondKeyV2, kaspa_hashes::Hash64)>,
            )>,
        ),
        String,
    > {
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return Err("native session requires ConsensusV2".into());
        };
        let before = self.lkg_virtual_state.load();
        let (import, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable || import.active.is_some() {
            return Err("native session view has an incomplete import".into());
        }
        let (point, state) = self
            .virtual_processor
            .palw_v2_reader_state(&bundle.state)
            .map_err(|e| e.to_string())?
            .ok_or("native session state is missing")?;
        let after = self.lkg_virtual_state.load();
        let (after_import, after_stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !after_stable
            || after_import.active.is_some()
            || import.epoch != after_import.epoch
            || point != after.ghostdag_data.selected_parent
            || before.ghostdag_data.selected_parent != point
        {
            return Err("native session view changed generation or returned an old tip".into());
        }
        state.assert_monetary_material_consistency_v1(&bundle.state).map_err(|e| e.to_string())?;
        let operator_of = |provider: &kaspa_consensus_core::palw_state_v2::PalwBondKeyV2| state.bond(provider).map(|b| b.operator_id);
        let Some(row) = kaspa_consensus_core::palw_attempt_material_v3::select_native_session_with_recovery_v4(
            &state,
            &bundle.state,
            attempt,
            daa,
        )
        .map_err(|e| e.to_string())?
        else {
            return Ok((point, None));
        };
        let operators = row
            .providers
            .iter()
            .filter(|p| !p.charged)
            .map(|p| operator_of(&p.provider).map(|operator| (p.provider, operator)).ok_or("native session provider bond absent"))
            .collect::<Result<Vec<_>, _>>()?;
        Ok((point, Some((row, operators))))
    }

    fn palw_monetary_material_release_finalized_v1(
        &self,
        root: kaspa_hashes::Hash64,
        consent: kaspa_hashes::Hash64,
        tail: kaspa_hashes::Hash64,
        release_block: BlockHash,
    ) -> Result<bool, String> {
        // This coherent read also refuses incomplete imports, stale tips and
        // missing states. An unsigned absence can never authorize file GC.
        let (version, tip, before) = self.checked_sink_generation_v1().map_err(|e| e.to_string())?;
        let (import_before, stable_before) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable_before || import_before.active.is_some() {
            return Err("material GC import is incomplete".into());
        }
        let rows = self.palw_monetary_material_covenants_v1()?;
        if rows.iter().any(|row| row.terms.root == root) {
            return Ok(false);
        }
        if !self.virtual_processor.palw_monetary_material_release_delta_v1(root, consent, tail, release_block)? {
            return Ok(false);
        }
        let finality = self.virtual_processor.virtual_finality_point(&before.ghostdag_data, self.pruning_point());
        self.check_material_finality(version, tip, finality)?;
        for block in [tail, release_block] {
            if !self.services.reachability_service.has_reachability_data(block)
                || !self.services.reachability_service.is_chain_ancestor_of(block, before.ghostdag_data.selected_parent)
                || !self.services.reachability_service.is_chain_ancestor_of(block, finality)
                || (self.config.params.isolated_gc2_profile().is_some()
                    && !self.virtual_processor.gc2_is_chain_ancestor_checked_v1(block, finality).map_err(|e|e.to_string())?)
            {
                return Ok(false);
            }
        }
        self.check_material_publication(version)?;
        let (after_version, after_tip, after) = self.checked_sink_generation_v1().map_err(|e| e.to_string())?;
        let (import, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable
            || import.active.is_some()
            || import.epoch != import_before.epoch
            || before.ghostdag_data.selected_parent != after.ghostdag_data.selected_parent
            || version != after_version || tip != after_tip
        {
            return Err("material GC witness changed snapshot/import generation".into());
        }
        Ok(true)
    }

    fn palw_material_terminal_receipt_finalized_v2(
        &self,
        root: kaspa_hashes::Hash64,
        stored_consent: kaspa_hashes::Hash64,
    ) -> Result<Option<(BlockHash, kaspa_consensus_core::palw_material_release_recovery_v2::PalwMaterialTerminalReceiptV2)>, String>
    {
        use kaspa_consensus_core::palw_material_release_recovery_v2::PalwMaterialRecoveryRowV2;
        let Some((pin, _, state)) = self.palw_finalized_material_recovery_state_v2()? else { return Ok(None) };
        Ok(match state.material_recovery_row_v2(root) {
            Some(PalwMaterialRecoveryRowV2::Terminal(receipt)) if receipt.covers(root, stored_consent) => Some((pin, receipt)),
            _ => None,
        })
    }
    fn palw_material_provider_terminal_receipts_finalized_v4(
        &self,
        provider: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Result<
        kaspa_consensus_core::palw_native_resource_v1::NativeRetainedV1<
            Vec<kaspa_consensus_core::palw_material_release_recovery_v2::PalwMaterialTerminalReceiptV2>,
        >,
        String,
    > {
        let Some((_, _, state)) = self.palw_finalized_material_recovery_state_v2()? else {
            return Err("native finalized recovery state unavailable".into());
        };
        kaspa_consensus_core::palw_material_release_recovery_v2::material_provider_terminals_owned_v4(&state, provider)
    }
    fn palw_material_recovery_finalized_daa_v4(&self) -> Result<Option<u64>, String> {
        let Some((pin, _, _)) = self.palw_finalized_material_recovery_state_v2()? else { return Ok(None) };
        // The header is the native finality witness, never a wall-clock estimate.
        self.headers_store.get_daa_score(pin).map(Some).map_err(|e| e.to_string())
    }
    fn palw_kernel_producer_candidate_v4(
        &self,
        checkpoint: BlockHash,
        producer: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        commit: &misaka_palw_kernel::route::SaltedCommitV1,
        salt: &[u8; 64],
        commit_daa: u64,
        expires_daa: u64,
    ) -> Result<kaspa_consensus_core::palw_kernel_producer_candidate_v4::PalwKernelProducerCandidateOwnedV4, String> {
        let before = self.lkg_virtual_state.load();
        let now = self.get_virtual_daa_score();
        let (generation, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable || generation.active.is_some() {
            return Err("kernel ingress import incomplete".into());
        }
        if !self.services.reachability_service.has_reachability_data(checkpoint)
            || !self.services.reachability_service.is_chain_ancestor_of(checkpoint, before.ghostdag_data.selected_parent)
        {
            return Err("kernel ingress checkpoint is not on own accepted chain".into());
        }
        let daa = self.headers_store.get_daa_score(checkpoint).map_err(|e| e.to_string())?;
        if daa > now || now - daa > kaspa_consensus_core::palw_prospective_kernel_material_v4::PALW_KERNEL_INGRESS_CHECKPOINT_WINDOW_V4
        {
            return Err("kernel ingress checkpoint outside bounded native window".into());
        }
        let state = self
            .virtual_processor
            .palw_candidate_state_v2_checked(checkpoint)
            .map_err(|e| format!("kernel ingress native state unavailable: {e:?}"))?;
        let prepared = self.virtual_processor.palw_kernel_producer_candidate_v4_impl(
            &state,
            checkpoint,
            now,
            producer,
            commit,
            salt,
            commit_daa,
            expires_daa,
        )?;
        let after = self.lkg_virtual_state.load();
        let (generation_after, stable_after) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable_after
            || generation_after.active.is_some()
            || generation.epoch != generation_after.epoch
            || before.ghostdag_data.selected_parent != after.ghostdag_data.selected_parent
            || now != self.get_virtual_daa_score()
        {
            return Err("kernel ingress changed native tip/clock/import generation".into());
        }
        Ok(prepared)
    }
    fn palw_kernel_material_consent_accepted_v4(
        &self,
        root: kaspa_hashes::Hash64,
        consent: kaspa_hashes::Hash64,
    ) -> Result<bool, String> {
        use kaspa_consensus_core::palw_material_release_recovery_v2::PalwMaterialRecoveryRowV2;
        let before = self.lkg_virtual_state.load();
        let now = self.get_virtual_daa_score();
        let (epoch, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable || epoch.active.is_some() {
            return Err("kernel consent import incomplete".into());
        }
        let state = self
            .virtual_processor
            .palw_candidate_state_v2_checked(before.ghostdag_data.selected_parent)
            .map_err(|e| format!("kernel consent state unavailable: {e:?}"))?;
        let Some(row) = state.monetary_material_row_v1(root) else { return Ok(false) };
        if row.consent != consent
            || row.terms.native_session.is_some()
            || row.terms.material_manifest.as_ref().is_none_or(|m| m.root != root)
            || now > row.terms.enrollment_until_daa
        {
            return Ok(false);
        }
        let Some(PalwMaterialRecoveryRowV2::Active(recovery)) = state.material_recovery_row_v2(root) else { return Ok(false) };
        if !recovery.generations.iter().any(|g| g.consent == consent) {
            return Ok(false);
        }
        let valid = true;
        let after = self.lkg_virtual_state.load();
        let (end, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable
            || end.active.is_some()
            || end.epoch != epoch.epoch
            || before.ghostdag_data.selected_parent != after.ghostdag_data.selected_parent
            || now != self.get_virtual_daa_score()
        {
            return Err("kernel consent native point changed".into());
        }
        Ok(valid)
    }
    fn palw_kernel_material_admission_accepted_v4(
        &self,
        request: &kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwProspectiveKernelMaterialRequestV4,
        draft: &kaspa_consensus_core::palw_material_release_recovery_v2::PalwMaterialRecoveryActionV2,
    ) -> Result<bool, String> {
        use kaspa_consensus_core::palw_material_release_recovery_v2::PalwMaterialRecoveryRowV2;
        let before = self.lkg_virtual_state.load();
        let now = self.get_virtual_daa_score();
        let (epoch, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable || epoch.active.is_some() {
            return Err("kernel admission import incomplete".into());
        }
        let current = self
            .virtual_processor
            .palw_candidate_state_v2_checked(before.ghostdag_data.selected_parent)
            .map_err(|e| format!("kernel material current state unavailable: {e:?}"))?;
        let kaspa_consensus_core::palw_material_release_recovery_v2::PalwMaterialRecoveryActionV2::FundedEnroll {
            monetary,
            terms,
            ..
        } = draft
        else {
            return Err("kernel admission requires atomic funded enrollment".into());
        };
        if monetary.terms.root != request.intent.manifest.root
            || monetary.terms.material_manifest.as_ref() != Some(&request.intent.manifest)
            || monetary.terms.sponsor != request.intent.producer
            || terms.initial_consent != monetary.id()
        {
            return Err("kernel admission draft/request mismatch".into());
        }
        if now > monetary.terms.enrollment_until_daa {
            return Err("kernel funded enrollment expired before claim admission".into());
        }
        let rid =
            kaspa_hashes::Hash64::from_bytes(misaka_palw_kernel::hash::object_id(b"MISAKA/PALW/RELEASE-RECOVERY-CONSENT/V2", terms));
        let matches = |state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2| {
            state
                .monetary_material_row_v1(monetary.terms.root)
                .is_some_and(|row| row.consent == monetary.id() && row.terms == monetary.terms)
                && matches!(state.material_recovery_row_v2(monetary.terms.root),Some(PalwMaterialRecoveryRowV2::Active(ref c)) if c.id()==rid&&c.generations.iter().any(|g|g.consent==monetary.id()))
        };
        if !matches(&current) {
            return Ok(false);
        }
        let result = matches(&current);
        let after = self.lkg_virtual_state.load();
        let (end, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable
            || end.active.is_some()
            || end.epoch != epoch.epoch
            || before.ghostdag_data.selected_parent != after.ghostdag_data.selected_parent
            || now != self.get_virtual_daa_score()
        {
            return Err("kernel admission native point changed".into());
        }
        Ok(result)
    }
    fn palw_kernel_material_ingress_v4(
        &self,
        checkpoint: BlockHash,
        request: &kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwProspectiveKernelMaterialRequestV4,
    ) -> Result<kaspa_consensus_core::palw_kernel_material_enrollment_v4::PalwKernelMaterialIngressOwnedV4, String> {
        self.palw_kernel_material_ingress_checked_v4(checkpoint, request).map_err(|error| error.to_string())
    }
    fn palw_kernel_material_ingress_checked_v4(
        &self,
        checkpoint: BlockHash,
        request: &kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwProspectiveKernelMaterialRequestV4,
    ) -> Result<
        kaspa_consensus_core::palw_kernel_material_enrollment_v4::PalwKernelMaterialIngressOwnedV4,
        kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4,
    > {
        let before = self.lkg_virtual_state.load();
        let now = self.get_virtual_daa_score();
        let (generation, stable) = self
            .virtual_processor
            .pruning_import_status()
            .map_err(|_| kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::store_unreadable_v4())?;
        if !stable || generation.active.is_some() {
            return Err(kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::history_unavailable_v4());
        }
        if !self.services.reachability_service.has_reachability_data(checkpoint)
            || !self.services.reachability_service.is_chain_ancestor_of(checkpoint, before.ghostdag_data.selected_parent)
        {
            return Err("kernel ingress checkpoint is not on own accepted chain".into());
        }
        let daa = self
            .headers_store
            .get_daa_score(checkpoint)
            .map_err(|_| kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::store_unreadable_v4())?;
        if daa > now || now - daa > kaspa_consensus_core::palw_prospective_kernel_material_v4::PALW_KERNEL_INGRESS_CHECKPOINT_WINDOW_V4
        {
            return Err("kernel ingress checkpoint outside bounded native window".into());
        }
        let state = self.virtual_processor.palw_candidate_state_v2_checked(checkpoint).map_err(|error| match error {
            PalwWeighFaultV2::NativeCapacityUnavailable => {
                kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::capacity_unavailable_v4()
            }
            PalwWeighFaultV2::StoreUnreadable => {
                kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::store_unreadable_v4()
            }
            PalwWeighFaultV2::NoOpinion => {
                kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::history_unavailable_v4()
            }
        })?;
        let prepared = self.virtual_processor.palw_kernel_material_ingress_checked_v4_impl(&state, checkpoint, now, request)?;
        let after = self.lkg_virtual_state.load();
        let (generation_after, stable_after) = self
            .virtual_processor
            .pruning_import_status()
            .map_err(|_| kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::store_unreadable_v4())?;
        if !stable_after
            || generation_after.active.is_some()
            || generation.epoch != generation_after.epoch
            || before.ghostdag_data.selected_parent != after.ghostdag_data.selected_parent
            || now != self.get_virtual_daa_score()
        {
            return Err(kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::history_unavailable_v4());
        }
        Ok(prepared)
    }
    fn palw_kernel_material_context_authority_v4(
        &self,
        context: &kaspa_consensus_core::palw_kernel_material_context_v4::PalwProspectiveKernelMaterialContextV4,
        capsule: &kaspa_consensus_core::palw_material_release_recovery_v2::PalwMaterialRecoveryActionV2,
        provider: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        pubkey: &[u8],
    ) -> Result<(), String> {
        let before = self.lkg_virtual_state.load();
        let now = self.get_virtual_daa_score();
        let (generation, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable || generation.active.is_some() {
            return Err("kernel context import incomplete".into());
        }
        let state = self
            .virtual_processor
            .palw_candidate_state_v2_checked(before.ghostdag_data.selected_parent)
            .map_err(|e| format!("kernel current native state unavailable: {e:?}"))?;
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return Err("kernel context needs ConsensusV2".into());
        };
        state.assert_monetary_material_consistency_v1(&bundle.state).map_err(|e| e.to_string())?;
        state.assert_material_release_recovery_consistency_v2(&bundle.state).map_err(|e| e.to_string())?;
        kaspa_consensus_core::palw_kernel_material_enrollment_v4::require_kernel_context_current_v4(
            &state,
            &bundle.state,
            now,
            context,
            capsule,
            &provider,
            pubkey,
            kaspa_consensus_core::palw_attempt_material_v3::verify_ready_signature_v3,
        )?;
        let after = self.lkg_virtual_state.load();
        let (end, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable
            || end.active.is_some()
            || generation.epoch != end.epoch
            || before.ghostdag_data.selected_parent != after.ghostdag_data.selected_parent
            || now != self.get_virtual_daa_score()
        {
            return Err("kernel context native point/import changed".into());
        }
        Ok(())
    }
    fn palw_material_generation_authority_v4(
        &self,
        root: kaspa_hashes::Hash64,
        consent: kaspa_hashes::Hash64,
        provider: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        scope: &kaspa_consensus_core::palw_material_capacity_v1::PalwMaterialScopeV1,
    ) -> Result<(), String> {
        self.palw_material_generation_authority_checked_v4(root, consent, provider, scope).map_err(|why| why.to_string())
    }
    fn palw_material_generation_authority_checked_v4(
        &self,
        root: kaspa_hashes::Hash64,
        consent: kaspa_hashes::Hash64,
        provider: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        scope: &kaspa_consensus_core::palw_material_capacity_v1::PalwMaterialScopeV1,
    ) -> Result<(), kaspa_consensus_core::palw_kernel_material_enrollment_v4::PalwMaterialGenerationAuthorityErrorV4> {
        use crate::pipeline::virtual_processor::PalwWeighFaultV2;
        use kaspa_consensus_core::palw_kernel_material_enrollment_v4::PalwMaterialGenerationAuthorityErrorV4 as E;
        use kaspa_consensus_core::palw_state_v2::PalwStateV2Error as S;
        let state_fault = |why: S| match why {
            S::NativeResource(why) => E::Resource(why),
            S::NativeContextUnavailable(
                kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::Capacity(why),
            ) => E::Resource(why),
            S::NativeContextUnavailable(
                kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::CapacityUnavailable,
            ) => E::CapacityUnavailable,
            why => E::Unavailable(why.to_string()),
        };
        let before = self.lkg_virtual_state.load();
        let now = self.get_virtual_daa_score();
        let (generation, stable) = self.virtual_processor.pruning_import_status().map_err(|why| E::Unavailable(why.to_string()))?;
        if !stable || generation.active.is_some() {
            return Err(E::Unavailable("material generation import incomplete".into()));
        }
        let state =
            self.virtual_processor.palw_candidate_state_v2_checked(before.ghostdag_data.selected_parent).map_err(|why| match why {
                PalwWeighFaultV2::NativeCapacityUnavailable => E::CapacityUnavailable,
                why => E::Unavailable(format!("material generation native state unavailable: {why:?}")),
            })?;
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return Err(E::Unavailable("material generation needs ConsensusV2".into()));
        };
        state.assert_monetary_material_consistency_v1(&bundle.state).map_err(state_fault)?;
        state.assert_material_release_recovery_consistency_v2(&bundle.state).map_err(state_fault)?;
        kaspa_consensus_core::palw_kernel_material_enrollment_v4::require_material_generation_current_checked_v4(
            &state,
            &bundle.state,
            now,
            root,
            consent,
            provider,
            scope,
        )?;
        let after = self.lkg_virtual_state.load();
        let (end, stable) = self.virtual_processor.pruning_import_status().map_err(|why| E::Unavailable(why.to_string()))?;
        if !stable
            || end.active.is_some()
            || end.epoch != generation.epoch
            || before.ghostdag_data.selected_parent != after.ghostdag_data.selected_parent
            || now != self.get_virtual_daa_score()
        {
            return Err(E::Unavailable("material generation native point/import changed".into()));
        }
        Ok(())
    }
    fn palw_kernel_material_replacement_v4(
        &self,
        context: &kaspa_consensus_core::palw_kernel_material_context_v4::PalwProspectiveKernelMaterialContextV4,
        bundle: &kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwProspectiveKernelBundleV4,
        intent: &kaspa_consensus_core::palw_kernel_material_replacement_v4::PalwKernelMaterialReplacementIntentV4,
    ) -> Result<kaspa_consensus_core::palw_kernel_material_replacement_v4::PalwKernelMaterialReplacementOwnedV4, String> {
        self.palw_kernel_material_replacement_checked_v4(context, bundle, intent).map_err(|error| error.to_string())
    }
    fn palw_kernel_material_replacement_checked_v4(
        &self,
        context: &kaspa_consensus_core::palw_kernel_material_context_v4::PalwProspectiveKernelMaterialContextV4,
        bundle: &kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwProspectiveKernelBundleV4,
        intent: &kaspa_consensus_core::palw_kernel_material_replacement_v4::PalwKernelMaterialReplacementIntentV4,
    ) -> Result<
        kaspa_consensus_core::palw_kernel_material_replacement_v4::PalwKernelMaterialReplacementOwnedV4,
        kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4,
    > {
        let before = self.lkg_virtual_state.load();
        let now = self.get_virtual_daa_score();
        let (generation, stable) = self
            .virtual_processor
            .pruning_import_status()
            .map_err(|_| kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::store_unreadable_v4())?;
        if !stable || generation.active.is_some() {
            return Err(kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::history_unavailable_v4());
        }
        let state =
            self.virtual_processor.palw_candidate_state_v2_checked(before.ghostdag_data.selected_parent).map_err(
                |error| match error {
                    PalwWeighFaultV2::NativeCapacityUnavailable => {
                        kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::capacity_unavailable_v4()
                    }
                    PalwWeighFaultV2::StoreUnreadable => {
                        kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::store_unreadable_v4()
                    }
                    PalwWeighFaultV2::NoOpinion => {
                        kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::history_unavailable_v4()
                    }
                },
            )?;
        let quote = self.virtual_processor.palw_kernel_material_replacement_checked_v4_impl(&state, now, context, bundle, intent)?;
        let after = self.lkg_virtual_state.load();
        let (end, stable) = self
            .virtual_processor
            .pruning_import_status()
            .map_err(|_| kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::store_unreadable_v4())?;
        if !stable
            || end.active.is_some()
            || end.epoch != generation.epoch
            || before.ghostdag_data.selected_parent != after.ghostdag_data.selected_parent
            || now != self.get_virtual_daa_score()
        {
            return Err(kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::history_unavailable_v4());
        }
        Ok(quote)
    }
    fn palw_kernel_material_capsule_unused_finalized_v4(
        &self,
        capsule: &kaspa_consensus_core::palw_material_release_recovery_v2::PalwMaterialRecoveryActionV2,
    ) -> Result<bool, String> {
        use kaspa_consensus_core::{
            palw_kernel_material_enrollment_v4::kernel_material_capsule_identity_v4,
            palw_kernel_material_replacement_v4::material_generation_present_v4,
        };
        let (enrollment, consent, until) = kernel_material_capsule_identity_v4(capsule)?;
        let root = enrollment.terms.root;
        let (version, tip, before) = self.checked_sink_generation_v1().map_err(|e| e.to_string())?;
        let now = self.get_virtual_daa_score();
        let (generation, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable || generation.active.is_some() {
            return Err("generation expiry native import incomplete".into());
        }
        let current = self.material_ledger_state(tip)?;
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return Err("generation expiry needs ConsensusV2".into());
        };
        if bundle.state.material_release_recovery_at_v2(now).is_none() {
            return Ok(false);
        }
        current.assert_monetary_material_consistency_v1(&bundle.state).map_err(|e| e.to_string())?;
        current.assert_material_release_recovery_consistency_v2(&bundle.state).map_err(|e| e.to_string())?;
        if material_generation_present_v4(&current, root, consent)? {
            return Ok(false);
        }
        let Some((_, parent, finalized)) = self.palw_finalized_material_recovery_state_v2()? else { return Ok(false) };
        // A positive finalized parent clock, not local elapsed time. No old
        // unbounded Replace may be represented by this bounded capsule helper.
        if self.headers_store.get_daa_score(parent).map_err(|e| e.to_string())? <= until {
            return Ok(false);
        }
        finalized.assert_monetary_material_consistency_v1(&bundle.state).map_err(|e| e.to_string())?;
        if material_generation_present_v4(&finalized, root, consent)? {
            return Ok(false);
        }
        self.check_material_publication(version)?;
        let (after_version, after_tip, after) = self.checked_sink_generation_v1().map_err(|e| e.to_string())?;
        let (end, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable
            || end.active.is_some()
            || end.epoch != generation.epoch
            || before.ghostdag_data.selected_parent != after.ghostdag_data.selected_parent
            || version != after_version || tip != after_tip
            || now != self.get_virtual_daa_score()
        {
            return Err("generation expiry native point/clock/import changed".into());
        }
        Ok(true)
    }
    fn palw_kernel_material_query_authority_v4(
        &self,
        query: &kaspa_consensus_core::palw_kernel_material_query_v4::PalwKernelMaterialUnitQueryV4,
        requester: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        pubkey: &[u8],
    ) -> Result<
        kaspa_consensus_core::palw_native_resource_v1::NativeRetainedV1<
            kaspa_consensus_core::palw_kernel_material_query_v4::PalwKernelMaterialQueryAuthorityV4,
        >,
        String,
    > {
        let before = self.lkg_virtual_state.load();
        let now = self.get_virtual_daa_score();
        let (generation, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable || generation.active.is_some() {
            return Err("material query import incomplete".into());
        }
        let point = before.ghostdag_data.selected_parent;
        let state = self
            .virtual_processor
            .palw_candidate_state_v2_checked(point)
            .map_err(|e| format!("material query native state unavailable: {e:?}"))?;
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return Err("material query needs ConsensusV2".into());
        };
        state.assert_monetary_material_consistency_v1(&bundle.state).map_err(|e| e.to_string())?;
        state.assert_material_release_recovery_consistency_v2(&bundle.state).map_err(|e| e.to_string())?;
        let authority = kaspa_consensus_core::palw_kernel_material_query_v4::kernel_material_query_authority_v4(
            &state,
            &bundle.state,
            point,
            now,
            query,
            requester,
            pubkey,
        )?;
        let after = self.lkg_virtual_state.load();
        let (end, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable
            || end.active.is_some()
            || end.epoch != generation.epoch
            || before.ghostdag_data.selected_parent != after.ghostdag_data.selected_parent
            || now != self.get_virtual_daa_score()
        {
            return Err("material query native point/clock/import changed".into());
        }
        Ok(authority)
    }
    fn palw_exec_origin_coverage_v1(
        &self,
        listed: usize,
    ) -> Result<kaspa_consensus_core::palw_work_slice_v2::PalwExecOriginCoverageOwnedV1, String> {
        let (generation, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable || generation.active.is_some() {
            return Err("historical header census import incomplete".into());
        }
        let before = self.lkg_virtual_state.load();
        let now = self.get_virtual_daa_score();
        let state = self
            .virtual_processor
            .palw_candidate_state_v2_checked(before.ghostdag_data.selected_parent)
            .map_err(|e| format!("historical header census state unavailable: {e:?}"))?;
        let census = kaspa_consensus_core::palw_exec_origin_coverage_v1::palw_exec_origin_coverage_checked_v2(
            &state,
            listed.min(4096),
            |block| self.headers_store.historical_header_borsh_len_v2(block).optional(),
        )
        .map_err(|e| e.to_string())?;
        let after = self.lkg_virtual_state.load();
        let (end, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable
            || end.active.is_some()
            || end.epoch != generation.epoch
            || before.ghostdag_data.selected_parent != after.ghostdag_data.selected_parent
            || now != self.get_virtual_daa_score()
        {
            return Err("historical header census point/clock/import changed".into());
        }
        Ok(census)
    }
    fn palw_native_recovery_session_quote_v4(
        &self,
        checkpoint: Option<BlockHash>,
        daa: u64,
        class: kaspa_hashes::Hash64,
        executor: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        providers: Vec<kaspa_consensus_core::palw_state_v2::PalwBondKeyV2>,
    ) -> Result<
        kaspa_consensus_core::palw_native_resource_v1::NativeRetainedV1<
            kaspa_consensus_core::palw_material_session_enrollment_v4::PalwNativeRecoverySessionQuoteV4,
        >,
        String,
    > {
        self.palw_native_recovery_session_quote_checked_v4(checkpoint, daa, class, executor, providers)
            .map_err(|error| error.to_string())
    }
    fn palw_native_recovery_session_quote_checked_v4(
        &self,
        checkpoint: Option<BlockHash>,
        daa: u64,
        class: kaspa_hashes::Hash64,
        executor: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        providers: Vec<kaspa_consensus_core::palw_state_v2::PalwBondKeyV2>,
    ) -> Result<
        kaspa_consensus_core::palw_native_resource_v1::NativeRetainedV1<
            kaspa_consensus_core::palw_material_session_enrollment_v4::PalwNativeRecoverySessionQuoteV4,
        >,
        kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4,
    > {
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return Err("recovery enrollment quote needs ConsensusV2".into());
        };
        let before = self.lkg_virtual_state.load();
        let (generation, stable) = self
            .virtual_processor
            .pruning_import_status()
            .map_err(|_| kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::store_unreadable_v4())?;
        if !stable || generation.active.is_some() {
            return Err(kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::history_unavailable_v4());
        }
        let point = checkpoint.unwrap_or(before.ghostdag_data.selected_parent);
        if !self.services.reachability_service.has_reachability_data(point)
            || !self.services.reachability_service.is_chain_ancestor_of(point, before.ghostdag_data.selected_parent)
        {
            return Err("recovery checkpoint not on current accepted chain".into());
        }
        let point_daa = self
            .headers_store
            .get_daa_score(point)
            .map_err(|_| kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::store_unreadable_v4())?;
        if daa < point_daa || point_daa.saturating_add(600) < daa {
            return Err("recovery quote checkpoint/DAA exceeds bounded window".into());
        }
        let state = self.virtual_processor.palw_candidate_state_v2_checked(point).map_err(|error| match error {
            PalwWeighFaultV2::NativeCapacityUnavailable => {
                kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::capacity_unavailable_v4()
            }
            PalwWeighFaultV2::StoreUnreadable => {
                kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::store_unreadable_v4()
            }
            PalwWeighFaultV2::NoOpinion => {
                kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::history_unavailable_v4()
            }
        })?;
        state
            .assert_monetary_material_consistency_v1(&bundle.state)
            .map_err(kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::from)?;
        state
            .assert_material_release_recovery_consistency_v2(&bundle.state)
            .map_err(kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::from)?;
        let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            self.config.params.net.to_string().as_bytes(),
            Some(self.config.params.genesis.hash),
        );
        let quote = kaspa_consensus_core::palw_material_session_enrollment_v4::native_recovery_session_quote_checked_v4(
            &state,
            &bundle.state,
            point,
            daa,
            network,
            class,
            executor,
            &providers,
        )?;
        let after = self.lkg_virtual_state.load();
        let (generation_after, stable_after) = self
            .virtual_processor
            .pruning_import_status()
            .map_err(|_| kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::store_unreadable_v4())?;
        if !stable_after
            || generation_after.active.is_some()
            || generation.epoch != generation_after.epoch
            || before.ghostdag_data.selected_parent != after.ghostdag_data.selected_parent
        {
            return Err(kaspa_consensus_core::palw_prospective_kernel_material_v4::PalwMaterialQuoteFaultV4::history_unavailable_v4());
        }
        Ok(quote)
    }
    fn palw_material_recovery_enrollment_finalized_v4(
        &self,
        root: kaspa_hashes::Hash64,
        consent: kaspa_hashes::Hash64,
        recovery: kaspa_hashes::Hash64,
    ) -> Result<bool, String> {
        let Some((_, _, state)) = self.palw_finalized_material_recovery_state_v2()? else { return Ok(false) };
        Ok(state
            .material_recovery_row_v2(root)
            .is_some_and(|row| row.contract().id() == recovery && row.contract().generations.iter().any(|g| g.consent == consent)))
    }
    fn palw_material_provider_ack_checkpoint_finalized_v2(
        &self,
        provider: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Result<
        Option<(BlockHash, kaspa_consensus_core::palw_material_release_recovery_v2::PalwMaterialProviderAckCheckpointV2)>,
        String,
    > {
        let Some((pin, _, state)) = self.palw_finalized_material_recovery_state_v2()? else { return Ok(None) };
        Ok(state.material_provider_ack_checkpoint_v2(&provider).map(|checkpoint| (pin, checkpoint)))
    }

    fn palw_material_challenge_finalized_v4(
        &self,
        actor: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Result<Option<kaspa_consensus_core::palw_material_challenge_history_v4::PalwMaterialChallengeFinalizedViewV4>, String> {
        use kaspa_consensus_core::{
            palw_material_challenge_checkpoint_v4::material_challenge_checkpoint_from_route_v4,
            palw_material_challenge_history_v4::{
                PalwMaterialChallengeFinalizedViewV4, material_challenge_history_base_anchor_v4,
                material_challenge_history_from_route_v4,
            },
        };
        // The helper pins import generation, selected chain, finalized header,
        // its committed parent state root, and recovery consistency together.
        let Some((pin, state_point, state)) = self.palw_finalized_material_recovery_state_v2()? else { return Ok(None) };
        let header = self.headers_store.get_header(pin).map_err(|e| e.to_string())?;
        let state_root =
            kaspa_consensus_core::palw_state_proof_v1::state_root_of_pinned_header_v1(&header, pin).map_err(|e| e.to_string())?;
        let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            self.config.params.net.to_string().as_bytes(),
            Some(self.config.params.genesis.hash),
        );
        let anchor = if let Some(route) = state.kernel_route() {
            if kaspa_hashes::Hash64::from_bytes(route.header.policy.network_domain) != network {
                return Err("finalized challenge route differs from configured network incarnation".into());
            }
            let checkpoint = material_challenge_checkpoint_from_route_v4(route, actor).map_err(|e| e.to_string())?;
            let history = material_challenge_history_from_route_v4(route, actor).map_err(|e| e.to_string())?;
            material_challenge_history_base_anchor_v4(network, actor, checkpoint.as_ref(), history.as_ref()).map_err(str::to_string)?
        } else {
            material_challenge_history_base_anchor_v4(network, actor, None, None).map_err(str::to_string)?
        };
        // All fields are fixed and owned. This is the own API's observation;
        // receiving/decoding its bytes remotely does not establish authority.
        let view =
            PalwMaterialChallengeFinalizedViewV4 { version: 4, finality_block: pin, state_point, state_root, network, actor, anchor };
        view.validate().map_err(str::to_string)?;
        Ok(Some(view))
    }

    fn palw_monetary_material_unused_offer_finalized_v1(
        &self,
        root: kaspa_hashes::Hash64,
        enrollment_until: u64,
    ) -> Result<bool, String> {
        let (version, tip, before) = self.checked_sink_generation_v1().map_err(|e| e.to_string())?;
        let (import_before, stable_before) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable_before || import_before.active.is_some() {
            return Err("unused-offer import is incomplete".into());
        }
        if self.palw_monetary_material_covenants_v1()?.iter().any(|row| row.terms.root == root) {
            return Ok(false);
        }
        let current_state = self.material_ledger_state(tip)?;
        let recovery_present = |state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2| {
            state.kernel_route().is_some_and(|route| {
                route.aux.keys().any(|(table, key)| {
                    *table == kaspa_consensus_core::palw_material_release_recovery_v2::PALW_MATERIAL_RELEASE_RECOVERY_TABLE_V2
                        && key.as_slice() == root.as_byte_slice()
                })
            })
        };
        // Terminal generations need their ordinary durable GC completion and
        // ACK path. An expiry shortcut must never erase that receipt evidence.
        if recovery_present(&current_state) {
            return Ok(false);
        }
        let finality = self.virtual_processor.virtual_finality_point(&before.ghostdag_data, self.pruning_point());
        self.check_material_finality(version, tip, finality)?;
        if !self.services.reachability_service.has_reachability_data(finality)
            || !self.services.reachability_service.is_chain_ancestor_of(finality, before.ghostdag_data.selected_parent)
            || self.headers_store.get_daa_score(finality).map_err(|e| e.to_string())? <= enrollment_until
        {
            return Ok(false);
        }
        // Current absence could be caused by an unfinalized release, which
        // an admitted reorg may undo. Require absence AT the finalized block.
        let finalized_state = self.material_ledger_state(finality)?;
        if finalized_state.monetary_material_row_v1(root).is_some() {
            return Ok(false);
        }
        if recovery_present(&finalized_state) {
            return Ok(false);
        }
        self.check_material_publication(version)?;
        let (after_version, after_tip, after) = self.checked_sink_generation_v1().map_err(|e| e.to_string())?;
        let (import_after, stable_after) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable_after
            || import_after.active.is_some()
            || import_before.epoch != import_after.epoch
            || before.ghostdag_data.selected_parent != after.ghostdag_data.selected_parent
            || version != after_version || tip != after_tip
        {
            return Err("unused offer changed snapshot/import generation".into());
        }
        Ok(true)
    }

    fn palw_monetary_aux_page_v1(
        &self,
        block: BlockHash,
        row: u64,
        offset: u64,
        limit: usize,
    ) -> Result<kaspa_consensus_core::palw_monetary_material_rpc_v1::PalwMonetaryAuxPageV1, String> {
        self.virtual_processor.palw_monetary_aux_page_v1_impl(block, row, offset, limit)
    }

    fn palw_state_carriage_page_v1(
        &self,
        block: BlockHash,
        offset: u64,
        limit: usize,
    ) -> Result<kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriagePageV1, String> {
        self.virtual_processor.palw_state_carriage_page_v1_impl(block, offset, limit)
    }

    /// ADR-0080 design A, on the node: the materialized tip, then the row itself. The tip read is
    /// the same snapshot every other `palw_*` answer here takes.
    fn palw_model_market_v1(
        &self,
        line_id: kaspa_hashes::Hash64,
    ) -> Option<(
        kaspa_consensus_core::palw_model_market_v1::PalwModelMarketV1,
        bool,
        kaspa_consensus_core::palw_state_v2::PalwClassStatusV2,
    )> {
        let state = self.palw_state_v2_tip()?;
        // ADR-0088 Decision 9: the market is keyed by line; a founding line IS its class until a
        // row is written, so a class id resolves through the same reader the fold uses.
        let line = state.model_line_or_founding(&line_id)?;
        let class = state.class(&line.class_id)?;
        let daa = state.last_point().map(|p| p.daa_score).unwrap_or(0);
        let closed_line = !line.is_active();
        // **ADR-0162 Decision 1: past the virtual fence every line's market is open from the line's
        // creation**, and this answers what the fold of the virtual's next block moves — the row, or
        // the opening every surface synthesizes (`X = V`, the supply in the curve), the same function
        // the fold calls. It answers as a market (`true`): there is no "not opened" line past the
        // fence. The row's `closed_to_buys` is a record of its last move there, not the gate, so the
        // answer carries the line's own state and the service adds the class's and the registry's.
        if let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
            && let Some(fence_daa) = self.config.params.palw_model_virtual_v1_from_at(self.get_virtual_daa_score())
            && let Some(mut market) = state.model_market_in_force_v2(&line_id, fence_daa, &bundle.state.base_class_id())
        {
            market.closed_to_buys = closed_line;
            return Some((market, true, class.status.clone()));
        }
        match state.model_market(&line_id) {
            Some(market) => {
                let mut market = *market;
                market.closed_to_buys |= closed_line;
                Some((market, true, class.status.clone()))
            }
            None => {
                let mut market = kaspa_consensus_core::palw_model_market_v1::PalwModelMarketV1::seed_v1(
                    daa,
                    0,
                    kaspa_consensus_core::Hash64::default(),
                );
                market.closed_to_buys = closed_line;
                Some((market, false, class.status.clone()))
            }
        }
    }

    /// The 2026-09-23 Position route matrix, P-B3: the processor holds the fences, so it resolves the
    /// extras the gate is asked under — the same way the producer's class gate is (route-matrix #7).
    fn palw_model_market_gate_v1(
        &self,
        line_id: kaspa_hashes::Hash64,
    ) -> Option<kaspa_consensus_core::api::PalwModelMarketGateReadV1> {
        self.virtual_processor.palw_model_market_gate_v1_impl(line_id)
    }

    fn palw_model_positions_v1(&self, holder: kaspa_hashes::Hash64) -> Vec<(kaspa_hashes::Hash64, u64)> {
        let Some(state) = self.palw_state_v2_tip() else {
            return Vec::new();
        };
        state.model_positions_of(&holder)
    }

    /// ADR-0088 Decision 12: the tip as every registry reader takes it — the same cached snapshot
    /// the market reads, `None` off ConsensusV2 or before the first state was written.
    fn palw_model_line_v1(&self, line_id: kaspa_hashes::Hash64) -> Option<kaspa_consensus_core::api::PalwModelLineReadV1> {
        let state = self.palw_state_v2_tip()?;
        let row = Self::palw_model_line_row_read_v1(&state, line_id)?;
        let tip_daa = state.last_point().map(|p| p.daa_score).unwrap_or(0);
        let current_root = state.model_version(&line_id, row.line.current).map(|v| v.root);
        let roots_in_force = state.class_roots_in_force(&row.line.class_id, tip_daa);
        // ADR-0095: resolved here, at the tip, so every caller sees the same answer §4.6 gives.
        let benefits = state.model_benefits(&line_id).map(|b| kaspa_consensus_core::api::PalwModelBenefitsReadV1 {
            row: b.clone(),
            in_effect: state.model_benefit_tiers_in_effect(&line_id, tip_daa),
            lapse: state.model_benefit_lapse(&line_id, tip_daa),
            enforced_lead_daa: state.model_benefit_enforced_lead(&line_id, tip_daa),
        });
        // ADR-0101 / ADR-0143: the facts a client checks a provider's descriptor against, read at
        // the same tip as everything above so one answer describes one height.
        let service_facts = state.line_service_facts_v1(
            &row.line.class_id,
            &line_id,
            tip_daa,
            self.config.params.palw_artifact_root_ownership_at(tip_daa),
        );
        Some(kaspa_consensus_core::api::PalwModelLineReadV1 { row, current_root, roots_in_force, tip_daa, benefits, service_facts })
    }

    /// The holder's rows with ADR-0095's tenure and tier, all from the one cached tip snapshot (the
    /// 2026-09-23 Position route matrix, P-B2). A read: nothing here reaches a rule or the root.
    fn palw_model_positions_read_v1(&self, holder: kaspa_hashes::Hash64) -> kaspa_consensus_core::api::PalwModelPositionsReadV1 {
        let Some(state) = self.palw_state_v2_tip() else {
            return Default::default();
        };
        kaspa_consensus_core::api::PalwModelPositionsReadV1::at_tip(&state, &holder)
    }

    fn palw_model_version_v1(
        &self,
        line_id: kaspa_hashes::Hash64,
        version: u32,
    ) -> Option<kaspa_consensus_core::api::PalwModelVersionReadV1> {
        let state = self.palw_state_v2_tip()?;
        let row = state.model_version(&line_id, version)?;
        let evaluations = state.model_evaluations_of(&line_id, version).into_iter().map(|(b, e)| (*b, e.clone())).collect();
        let tip_daa = state.last_point().map(|p| p.daa_score).unwrap_or(0);
        Some(kaspa_consensus_core::api::PalwModelVersionReadV1 { version: row, evaluations, tip_daa })
    }

    fn palw_evm_view_v1(
        &self,
    ) -> Option<(
        Arc<kaspa_consensus_core::evm::model_market::PalwEvmViewV1>,
        kaspa_consensus_core::evm::model_market::PalwEvmMarketFencesV1,
    )> {
        let state_params = match &self.config.params.palw_consensus_mode {
            kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) => &bundle.state,
            _ => return None,
        };
        let state = self.palw_state_v2_tip()?;
        // The fences the executor resolves for the block built on this tip use THAT block's
        // DAA score; the tip's own score is the closest the simulator can read without a
        // template. They differ only in the one block that crosses an activation.
        let tip_daa = state.last_point().map(|p| p.daa_score).unwrap_or(0);
        let fences = self.config.params.palw_evm_market_fences_at(tip_daa);
        // **ADR-0089 Decision 9: below the fence there is no window** (mainnet audit 2026-09-06,
        // M-13). This resolved the fences and then returned them ALONGSIDE the view instead of
        // consulting them, so the whole flattening — every class, every line, every version, and a
        // `BTreeMap` copy of the markets and of every position row — was built for every `eth_call`
        // and `eth_estimateGas` on any ConsensusV2 network, including a carded mainnet, with no
        // per-caller budget. It is cheap today only because the tables are empty, which is not a
        // bound, it is a coincidence.
        //
        // `None` is the documented "the market's doors are not registered, whatever the fences say"
        // (`kaspa_evm::sim::EthCallEnv::palw_view`), which is exactly Decision 9's sentence: below
        // the fence the four addresses and the facades are empty accounts. The consumer in
        // `kaspad/src/eth_rpc.rs` already maps `None` to an empty view and default fences, and its
        // second call site deliberately passes `None` for the same reason.
        //
        // The registry reads (F010–F012) are ADR-0088's fence and the market reads ADR-0087's, so
        // the window is built when ANY of the three is in force and not otherwise.
        if !fences.any_active() {
            return None;
        }
        // P-B3 (the 2026-09-23 Position route matrix): the same builder consensus uses, so an
        // `eth_call` / `eth_estimateGas` of a seed or a buy the fold's market gate refuses reverts
        // `ClassNotEligible()` here as it will in the block. The tip is the next block's selected
        // parent, and its score stands in for that block's, as the fences above do.
        let tip = state.last_point().map(|p| p.block).unwrap_or_default();
        Some((Arc::new(self.virtual_processor.palw_evm_view_with_market_gate_v1(&state, state_params, tip, tip_daa)), fences))
    }

    fn palw_evm_view_at_owned_v2(
        &self,
        target: BlockHash,
    ) -> Result<
        Option<kaspa_consensus_core::evm::view_owned_v2::NativeEvmViewAtV2>,
        kaspa_consensus_core::evm::view_owned_v2::NativeEvmViewFaultV2,
    > {
        use kaspa_consensus_core::evm::view_owned_v2::NativeEvmViewFaultV2 as E;
        let params = &self.config.params;
        let bundle = match &params.palw_consensus_mode {
            kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) => bundle,
            _ => return Ok(None),
        };
        // Keep the exact header, import epoch and projection in one reader-first
        // pruning session. The internal state reader supports recursive reads.
        let _session = self.pruning_lock.blocking_read();
        // A reader session prevents pruning, but begin_import may still change
        // epoch. Preserve its typed result before header read and validate only
        // for an active view: dormant windows do no state work and return None.
        let generation = self.virtual_processor.evm_asof_import_status_v2();
        let header = self.headers_store.get_header(target).map_err(|e| match e {
            kaspa_database::prelude::StoreError::KeyNotFound(_) => E::HistoryUnavailable,
            kaspa_database::prelude::StoreError::LocalResourceUnavailable(reason) => {
                E::Resource(kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<
                    kaspa_consensus_core::header::Header,
                >("historical EVM header", &reason))
            }
            other => E::Store(other.to_string()),
        })?;
        let fences = params.palw_evm_market_fences_at(header.daa_score);
        if !fences.any_active() {
            return Ok(None);
        }
        let (generation, stable) = generation.map_err(crate::pipeline::virtual_processor::NativeEvmAsOfFaultV2::into_public_v2)?;
        if !stable || generation.active.is_some() {
            return Err(E::Context("import incomplete".into()));
        }
        let state = self
            .virtual_processor
            .palw_evm_post_state_owned_v2(target)
            .map_err(crate::pipeline::virtual_processor::NativeEvmAsOfFaultV2::into_public_v2)?
            .ok_or(E::HistoryUnavailable)?;
        if state.last_point().is_some_and(|p| p.block != target || p.daa_score != header.daa_score) {
            return Err(E::Context("post-target state/header point differs".into()));
        }
        let gate = kaspa_consensus_core::palw_state_v2::NativeEvmMarketGateInputsV2::at_params_v2(params, header.daa_score);
        let view = state
            .evm_view_owned_v2(kaspa_consensus_core::evm::EVM_CHAIN_ID, bundle.state.base_class_id(), gate)
            .map_err(E::Resource)?;
        #[cfg(test)]
        evm_view_projection_hook_v2::invoke(self);
        let (after, stable) = self
            .virtual_processor
            .evm_asof_import_status_v2()
            .map_err(crate::pipeline::virtual_processor::NativeEvmAsOfFaultV2::into_public_v2)?;
        if !stable || after.active.is_some() || after.epoch != generation.epoch {
            return Err(E::Context("import generation changed during historical view projection".into()));
        }
        Ok(Some((view, fences)))
    }

    fn palw_evm_replay_market_owned_v2(
        &self,
        accepting: BlockHash,
    ) -> Result<
        Option<kaspa_consensus_core::evm::view_owned_v2::NativeEvmReplayMarketV2>,
        kaspa_consensus_core::evm::view_owned_v2::NativeEvmViewFaultV2,
    > {
        self.read_evm_replay_market_owned_v2(accepting)
    }

    fn palw_model_lines_v1(&self, class_id: kaspa_hashes::Hash64) -> Option<Vec<kaspa_consensus_core::api::PalwModelLineRowReadV1>> {
        let state = self.palw_state_v2_tip()?;
        state.class(&class_id)?;
        // The founding line first (its id is the class id, written or synthesised), then every
        // other row of the class in id order — the order `class_line_rows` walks them in.
        let mut ids: Vec<kaspa_hashes::Hash64> = vec![class_id];
        ids.extend(state.class_line_rows(&class_id).into_iter().map(|(id, _)| *id).filter(|id| *id != class_id));
        Some(ids.into_iter().filter_map(|id| Self::palw_model_line_row_read_v1(&state, id)).collect())
    }

    fn palw_model_proposals_v1(
        &self,
        line_id: kaspa_hashes::Hash64,
    ) -> Option<Vec<(kaspa_hashes::Hash64, kaspa_consensus_core::palw_model_lines_v1::PalwModelProposalV1)>> {
        let state = self.palw_state_v2_tip()?;
        state.model_line_or_founding(&line_id)?;
        Some(state.model_proposals_of(&line_id).into_iter().map(|(id, p)| (*id, p.clone())).collect())
    }

    fn palw_court_close_group_v1(
        &self,
        session_id: kaspa_hashes::Hash64,
        side: kaspa_consensus_core::palw_state_v2::PalwCourtSideV1,
    ) -> Option<kaspa_consensus_core::palw_state_v2::PalwCourtCloseGroupV2> {
        let state_params = match &self.config.params.palw_consensus_mode {
            kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) => &bundle.state,
            _ => return None,
        };
        // Audit M-7: the same materialized tip every other `palw_*` answer takes, decoded once per
        // tip row rather than once per request. W5's chunk bytes are inside that carriage — up to
        // `2 x 27 x 100 KB` per open session — and this call is reachable unauthenticated.
        let (_chain_point, state) = self.virtual_processor.palw_v2_reader_state(state_params).ok().flatten()?;
        state.court_close_group(&session_id, side).cloned()
    }

    fn get_virtual_bits(&self) -> u32 {
        self.lkg_virtual_state.load().bits
    }

    fn get_virtual_past_median_time(&self) -> u64 {
        self.lkg_virtual_state.load().past_median_time
    }

    fn get_virtual_merge_depth_root(&self) -> Option<BlockHash> {
        // TODO: consider saving the merge depth root as part of virtual state
        let pruning_point = self.pruning_point_store.read().pruning_point().unwrap();
        let virtual_state = self.lkg_virtual_state.load();
        let virtual_ghostdag_data = &virtual_state.ghostdag_data;
        let root = self.services.depth_manager.calc_merge_depth_root(virtual_ghostdag_data, pruning_point);
        if root.is_origin() { None } else { Some(root) }
    }

    fn get_virtual_merge_depth_blue_work_threshold(&self) -> BlueWorkType {
        // PRUNE SAFETY: merge depth root is never close to being pruned (in terms of block depth)
        self.get_virtual_merge_depth_root().map_or(BlueWorkType::ZERO, |root| self.ghostdag_store.get_blue_work(root).unwrap())
    }

    fn get_checked_sink_v1(&self) -> ConsensusResult<BlockHash> {
        self.checked_sink_snapshot_v1().map(|(parent, _)| parent)
    }

    fn palw_exec_mempool_tip_v1(&self) -> std::io::Result<(u64, BlockHash)> {
        let (generation, tip, state) = self.checked_sink_generation_v1()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::WouldBlock, e.to_string()))?;
        if !self.config.params.isolated_gc2_profile_at(state.daa_score).is_some_and(|p| p.exec_annex_at(state.daa_score)) {
            return Err(std::io::ErrorKind::Unsupported.into());
        }
        Ok((generation, tip))
    }

    fn palw_exec_mempool_transactions_v1(&self, accepting: BlockHash,
        visit: &mut dyn FnMut(&Transaction) -> std::io::Result<()>) -> std::io::Result<()> {
        let _guard = self.pruning_lock.blocking_read();
        self.virtual_processor.visit_accepted_read_v1(accepting, None, |tx| {
            if tx.is_coinbase() { Ok(()) } else { visit(tx) }
        })
    }


    fn get_sink(&self) -> BlockHash {
        // This infallible legacy interface reads only the already published
        // pair. Startup and the virtual writer reject an active state without
        // its sidecar. Fallible public/canonicality consumers use the method above.
        let captured = self.lkg_virtual_state.load();
        match (self.config.params.isolated_gc2_profile_at(captured.daa_score), captured.gc2_sidecar()) {
            (None, None) => captured.ghostdag_data.selected_parent,
            (Some(profile), Some(row)) => {
                row.check_profile(profile).expect("published GC2 profile invariant");
                row.ledger_tip
            }
            _ => panic!("unpublished GC2 state reached the infallible sink interface"),
        }
    }

    fn get_sink_timestamp(&self) -> u64 {
        self.headers_store.get_timestamp(self.get_sink()).unwrap()
    }

    fn get_sink_blue_score(&self) -> u64 {
        self.headers_store.get_blue_score(self.get_sink()).unwrap()
    }

    fn get_dns_confirmation(&self) -> Option<DnsConfirmation> {
        if self.config.params.dns_voting_retired_at(self.get_sink_daa_score_timestamp().daa_score) {
            return None;
        }
        // kaspa-pq Phase 10 (ADR-0009): build the DNS confirmation view from the
        // current DnsState + this network's thresholds. `None` when the overlay
        // is not configured or no DnsState has been written yet.
        let dns_params = self.config.params.dns_params.as_ref()?;
        let state = self.storage.dns_state_store.read().get().ok()?;
        Some(dns_confirmation_from_state(&state, dns_params.required_work_depth, dns_params.required_stake_depth))
    }

    fn get_stake_bond(&self, bond_outpoint: TransactionOutpoint) -> Option<StakeBondRecord> {
        // kaspa-pq Phase 11 (ADR-0010): look up a stake bond by outpoint for the
        // validator service's eligibility check. `None` when the overlay is not
        // configured for this network or the bond is absent from the store.
        self.config.params.dns_params.as_ref()?;
        let record = self.storage.stake_bonds_store.read().get(&bond_outpoint).ok()?;
        Some((*record).clone())
    }

    fn get_stake_bonds(&self, query: StakeBondQuery) -> StakeBondPage {
        // kaspa-pq: paged enumeration of the StakeBonds overlay store behind the
        // GetStakeBonds RPC. The store is outpoint-keyed with no secondary owner
        // index, so owner/status filtering is a full scan; `paginate_stake_bonds`
        // applies the filters, ordering, cursor, and limit (unit-tested there).
        //
        // Cost/exposure note: like the sibling `get_attestation_quality_deficits`, this clones the
        // whole store per call
        // (the page cap bounds the wire response, not the scan). The bond set is
        // validator-order and economically bounded on mainnet; operators should not
        // expose unauthenticated wRPC on low-`min_bond` networks, same as those ops.
        if self.config.params.dns_params.is_none() {
            return StakeBondPage::default();
        }
        // Effective status is evaluated at `pov`: the caller-pinned score if given
        // (so a status-filtered multi-page walk stays a consistent snapshot),
        // otherwise the live sink (matching what a validator would attest for).
        let pov_daa_score = query.pov_daa_score.unwrap_or_else(|| self.get_sink_daa_score_timestamp().daa_score);
        let records: Vec<StakeBondRecord> =
            self.storage.stake_bonds_store.read().iterator().filter_map(|r| r.ok().map(|(_, rec)| (*rec).clone())).collect();
        paginate_stake_bonds(records, &query, pov_daa_score)
    }

    fn get_active_validator_set(&self) -> Option<ActiveValidatorSet> {
        if self.config.params.dns_voting_retired_at(self.get_sink_daa_score_timestamp().daa_score) {
            return None;
        }
        // kaspa-pq Phase 13 (ADR-0017): all active-bond validators attest every
        // epoch — there is no sortition committee. Return the full active set at
        // the sink (the pov is the sink DAA score so the epoch matches the
        // attestation target the validator will sign for).
        let dns_params = self.config.params.dns_params.as_ref()?;
        let pov_daa_score = self.get_sink_daa_score_timestamp().daa_score;
        let epoch = pov_daa_score / dns_params.epoch_length_blocks.max(1);

        let active = self.dns_active_validator_records(pov_daa_score);
        let active_validator_count = active.len();
        let mut members: Vec<_> = active.into_iter().map(|r| r.validator_id).collect();
        members.sort();
        Some(ActiveValidatorSet { epoch, pov_daa_score, active_validator_count, members })
    }

    fn get_attestation_quality_deficits(&self) -> Vec<AttestationQualityDeficit> {
        let Some(dns_params) = self.config.params.dns_params.as_ref() else {
            return Vec::new();
        };
        let virtual_daa_score = self.get_virtual_daa_score();
        if virtual_daa_score < dns_params.dns_activation_daa_score || !dns_params.dns_v3_params_consistent() {
            return Vec::new();
        }

        let sink = self.get_sink();
        // RFC-0012: past the retirement no attestation is admitted, so no deficit can be cured — report none (lane R12, 2026-10-11).
        if self.headers_store.get_daa_score(sink).is_ok_and(|daa| self.config.params.dns_voting_retired_at(daa)) {
            return Vec::new();
        }
        let anchors = self.virtual_processor.canonical_anchors_in_window(sink, dns_params, dns_params.stake_score_window_blue_score);
        if anchors.is_empty() {
            return Vec::new();
        }

        let bonds: Vec<StakeBondRecord> =
            self.storage.stake_bonds_store.read().iterator().filter_map(|r| r.ok().map(|(_, rec)| (*rec).clone())).collect();
        let (contributions, _) = self.virtual_processor.collect_stake_contributions_v2(
            sink,
            None,
            &bonds,
            self.config.params.genesis.hash.as_byte_slice(),
            dns_params,
        );

        let mut seen = HashSet::new();
        let mut signed_by_epoch: HashMap<u64, u64> = HashMap::new();
        for c in contributions {
            let key = (c.bond_outpoint, c.validator_id, c.epoch);
            if !seen.insert(key) {
                continue;
            }
            let entry = signed_by_epoch.entry(c.epoch).or_insert(0);
            *entry = entry.saturating_add(c.signed_weight as u64);
        }

        let health = self.storage.dns_state_store.read().get().map(|state| state.health).unwrap_or_default();
        let mut deficits = Vec::new();
        for (&epoch, anchor) in &anchors {
            let active_validator_count = bonds.iter().filter(|bond| is_bond_active_at(bond, anchor.anchor_daa_score)).count();
            if (active_validator_count as u32) < dns_params.min_active_validators {
                continue;
            }
            let expected_stake = bonds
                .iter()
                .filter(|bond| is_bond_active_at(bond, anchor.anchor_daa_score))
                .fold(0u64, |acc, bond| acc.saturating_add(bond.amount));
            if expected_stake == 0 || expected_stake < dns_params.min_active_stake_sompi {
                continue;
            }

            let included_stake = signed_by_epoch.get(&epoch).copied().unwrap_or(0);
            if epoch_meets_quality_floor(included_stake as u128, expected_stake as u128, dns_params.stake_event_quality_floor_bps) {
                continue;
            }

            let required_stake = required_stake_for_quality_floor(expected_stake, dns_params.stake_event_quality_floor_bps);
            deficits.push(AttestationQualityDeficit {
                epoch,
                target_hash: anchor.anchor_hash,
                target_daa_score: anchor.anchor_daa_score,
                included_stake,
                expected_stake,
                required_stake,
                required_stake_delta: required_stake.saturating_sub(included_stake),
                quality_floor_bps: dns_params.stake_event_quality_floor_bps,
                health,
            });
        }

        deficits
    }

    #[cfg(test)]
    fn get_validator_attestation_target(&self, bond_outpoint: TransactionOutpoint) -> Option<ValidatorAttestationTarget> {
        // kaspa-pq DNS v3: sign under-certified ready canonical anchors before already-certified
        // history so recovering validators improve future StakeScore quickly. If the ready window
        // is already above the quality floor, return the newest unsigned ready target so a
        // standalone validator does not stick to a long-certified epoch.
        self.get_validator_attestation_targets(bond_outpoint, 0, 1).into_iter().next()
    }

    #[cfg(test)]
    fn get_validator_attestation_targets(
        &self,
        bond_outpoint: TransactionOutpoint,
        from_epoch: u64,
        limit: usize,
    ) -> Vec<ValidatorAttestationTarget> {
        if self.config.params.dns_voting_retired_at(self.get_sink_daa_score_timestamp().daa_score) {
            return Vec::new();
        }
        // kaspa-pq DNS v3 (batch): scan only the current stake-score window, not `[0, lifetime]`.
        // Return under-certified epochs first in ascending order so optional hard-inclusion forks
        // can clear oldest-first and shipped liveness-first validators still improve stale
        // StakeScore. When there is no backlog, return the newest unsigned ready epochs so sidecars
        // keep up without repeatedly re-signing certified history.
        if limit == 0 {
            return Vec::new();
        }
        let Some(dns_params) = self.config.params.dns_params.as_ref() else {
            return Vec::new();
        };
        let Ok(bond) = self.storage.stake_bonds_store.read().get(&bond_outpoint).map(|r| (*r).clone()) else {
            return Vec::new();
        };
        let sink = self.get_sink();
        let Some(latest_ready) = ready_epoch_from_tip_blue_score(
            self.get_sink_blue_score(),
            dns_params.attestation_epoch_length_blue_score,
            dns_params.attestation_lag_blue_score,
        ) else {
            return Vec::new();
        };

        let bonds: Vec<StakeBondRecord> =
            self.storage.stake_bonds_store.read().iterator().filter_map(|r| r.ok().map(|(_, rec)| (*rec).clone())).collect();
        let (contributions, _) = self.virtual_processor.collect_stake_contributions_v2(
            sink,
            None,
            &bonds,
            self.config.params.genesis.hash.as_byte_slice(),
            dns_params,
        );
        let mut seen = HashSet::new();
        let mut signed_by_epoch: HashMap<u64, u64> = HashMap::new();
        let mut signed_by_this_bond = HashSet::new();
        for c in contributions {
            if !seen.insert((c.bond_outpoint, c.validator_id, c.epoch)) {
                continue;
            }
            let entry = signed_by_epoch.entry(c.epoch).or_insert(0);
            *entry = entry.saturating_add(c.signed_weight as u64);
            if c.bond_outpoint == bond_outpoint && c.validator_id == bond.validator_pubkey_hash {
                signed_by_this_bond.insert(c.epoch);
            }
        }

        let mut deficient = Vec::new();
        let mut fallback = Vec::new();
        for (epoch, anchor) in
            self.virtual_processor.canonical_anchors_in_window(sink, dns_params, dns_params.stake_score_window_blue_score)
        {
            if epoch < from_epoch || epoch > latest_ready || signed_by_this_bond.contains(&epoch) {
                continue;
            }
            if !is_bond_active_at(&bond, anchor.anchor_daa_score) {
                continue;
            }
            let mut expected_stake = 0u64;
            let mut active_validator_count = 0u32;
            for b in bonds.iter().filter(|b| is_bond_active_at(b, anchor.anchor_daa_score)) {
                expected_stake = expected_stake.saturating_add(b.amount);
                active_validator_count = active_validator_count.saturating_add(1);
            }
            if expected_stake == 0
                || expected_stake < dns_params.min_active_stake_sompi
                || active_validator_count < dns_params.min_active_validators
            {
                continue;
            }
            let target = self.build_attestation_target(&anchor, bond_outpoint);
            let included = signed_by_epoch.get(&epoch).copied().unwrap_or(0);
            if epoch_meets_quality_floor(included as u128, expected_stake as u128, dns_params.stake_event_quality_floor_bps) {
                fallback.push(target);
            } else {
                deficient.push(target);
            }
        }

        if !deficient.is_empty() {
            deficient.into_iter().take(limit).collect()
        } else {
            fallback.into_iter().rev().take(limit).collect()
        }
    }

    fn get_sink_daa_score_timestamp(&self) -> DaaScoreTimestamp {
        let sink = self.get_sink();
        let compact = self.headers_store.get_compact_header_data(sink).unwrap();
        DaaScoreTimestamp { daa_score: compact.daa_score, timestamp: compact.timestamp }
    }

    fn get_current_block_color(&self, hash: BlockHash) -> Option<bool> {
        let _guard = self.pruning_lock.blocking_read();

        // Verify the block exists and can be assumed to have relations and reachability data
        self.validate_block_exists(hash).ok()?;

        // Verify that the block is in future(retention root), where Ghostdag data is complete
        self.services.reachability_service.is_dag_ancestor_of(self.get_retention_period_root(), hash).then_some(())?;

        let sink = self.get_sink();

        // Optimization: verify that the block is in past(sink), otherwise the search will fail anyway
        // (means the block was not merged yet by a virtual chain block)
        self.services.reachability_service.is_dag_ancestor_of(hash, sink).then_some(())?;

        let mut heap: BinaryHeap<Reverse<SortableBlock>> = BinaryHeap::new();
        let mut visited = BlockHashSet::new();

        let initial_children = self.get_block_children(hash).unwrap();

        for child in initial_children {
            if visited.insert(child) {
                let blue_work = self.ghostdag_store.get_blue_work(child).unwrap();
                heap.push(Reverse(SortableBlock::new(child, blue_work)));
            }
        }

        while let Some(Reverse(SortableBlock { hash: decedent, .. })) = heap.pop() {
            if self.services.reachability_service.is_chain_ancestor_of(decedent, sink) {
                let decedent_data = self.get_ghostdag_data(decedent).unwrap();

                if decedent_data.mergeset_blues.contains(&hash) {
                    return Some(true);
                } else if decedent_data.mergeset_reds.contains(&hash) {
                    return Some(false);
                }

                // Note: because we are doing a topological BFS up (from `hash` towards virtual), the first chain block
                // found must also be our merging block, so hash will be either in blues or in reds, rendering this line
                // unreachable.
                kaspa_core::warn!("DAG topology inconsistency: {decedent} is expected to be a merging block of {hash}");
                // TODO: we should consider the option of returning Result<Option<bool>> from this method
                return None;
            }

            let children = self.get_block_children(decedent).unwrap();

            for child in children {
                if visited.insert(child) {
                    let blue_work = self.ghostdag_store.get_blue_work(child).unwrap();
                    heap.push(Reverse(SortableBlock::new(child, blue_work)));
                }
            }
        }

        None
    }

    fn get_virtual_state_approx_id(&self) -> VirtualStateApproxId {
        self.lkg_virtual_state.load().to_virtual_state_approx_id()
    }

    fn get_retention_period_root(&self) -> BlockHash {
        self.pruning_point_store.read().retention_period_root().unwrap()
    }

    /// Estimates the number of blocks and headers stored in the node database.
    ///
    /// This is an estimation based on the DAA score difference between the node's `retention root` and `virtual`'s DAA score,
    /// as such, it does not include non-daa blocks, and does not include headers stored as part of the pruning proof.
    fn estimate_block_count(&self) -> BlockCount {
        // PRUNE SAFETY: retention root is always a current or past pruning point which its header is kept permanently
        let retention_period_root_score = self.headers_store.get_daa_score(self.get_retention_period_root()).unwrap();
        let virtual_score = self.get_virtual_daa_score();
        // TODO(relaxed): change virtual's 0 daa initialization, and revert to normal subtraction
        let header_count = self
            .headers_store
            .get_daa_score(self.get_header_download_hint())
            .optional()
            .unwrap()
            .unwrap_or(virtual_score)
            .max(virtual_score)
            .saturating_sub(retention_period_root_score);
        let block_count = virtual_score.saturating_sub(retention_period_root_score);
        BlockCount { header_count, block_count }
    }

    fn virtual_chain_stamp_v1(&self) -> ConsensusResult<Option<kaspa_consensus_core::api::VirtualChainStampV1>> {
        use kaspa_consensus_core::{api::VirtualChainStampV1, errors::consensus::HistoryReadV1};
        if self.config.params.isolated_gc2_profile().is_none() {
            return Ok(None);
        }
        let _guard = self.pruning_lock.blocking_read();
        // Bracket the checked sink with stable import metadata. A publication
        // away from and back to the same sink still advances the generation.
        let scope = || self.virtual_processor.checked_history_scope_v1().map_err(VirtualStateProcessor::history_read_error_v1);
        let history = scope()?;
        let (generation, sink, _) = self.checked_sink_generation_v1()?;
        let retention_root = self.pruning_point_store.read().retention_period_root()
            .map_err(reader_store_io_error).map_err(VirtualStateProcessor::history_read_error_v1)?;
        if scope()? != history || self.lkg_virtual_state.load_versioned().0 != generation {
            return Err(ConsensusError::History(HistoryReadV1::GenerationChanged, "chain changed during page capture".into()));
        }
        Ok(Some(VirtualChainStampV1 { generation, sink, history, retention_root }))
    }

    fn get_virtual_chain_from_block(&self, low: BlockHash, chain_path_added_limit: Option<usize>) -> ConsensusResult<ChainPath> {
        // Calculate chain changes between the given `low` and the current sink hash (up to `limit` amount of block hashes).
        // Note:
        // 1) that we explicitly don't
        // do the calculation against the virtual itself so that we
        // won't later need to remove it from the result.
        // 2) supplying `None` as `chain_path_added_limit` will result in the full chain path, with optimized performance.
        let _guard = self.pruning_lock.blocking_read();

        // Verify that the block exists
        self.validate_block_exists(low)?;

        let retention = self.pruning_point_store.read().retention_period_root()
            .map_err(reader_store_io_error).map_err(VirtualStateProcessor::history_read_error_v1)?;
        if let Some(profile) = self.config.params.isolated_gc2_profile() {
            use kaspa_consensus_core::errors::consensus::HistoryReadV1;
            let (generation, sink, state) = self.checked_sink_generation_v1()?;
            let queried = self.headers_store.get_header(low)
                .map_err(reader_store_io_error).map_err(VirtualStateProcessor::history_read_error_v1)?;
            queried.check_gc2_extension_shape().map_err(|error|
                ConsensusError::History(HistoryReadV1::InvalidData, format!("GC2 queried header shape: {error:?}")))?;
            if queried.hash != low || kaspa_consensus_core::hashing::header::hash(&queried) != low {
                return Err(ConsensusError::History(HistoryReadV1::InvalidData, "GC2 queried header identity differs".into()));
            }
            if profile.active_at(state.daa_score) || profile.active_at(queried.daa_score)
                || queried.version == kaspa_consensus_core::header::GC2_HEADER_VERSION
            {
                let result = self.virtual_processor.gc2_rpc_chain_path_v1(retention, low, sink, chain_path_added_limit)
                    .map_err(VirtualStateProcessor::history_read_error_v1);
                if self.lkg_virtual_state.load_versioned().0 != generation {
                    return Err(ConsensusError::History(HistoryReadV1::GenerationChanged, "virtual chain changed during the read".into()));
                }
                return result;
            }
        }

        // Verify that retention root is on chain(block)
        self.services
            .reachability_service
            .is_chain_ancestor_of(retention, low)
            .then_some(())
            .ok_or(ConsensusError::General("the queried hash does not have retention root on its chain"))?;

        Ok(self.services.dag_traversal_manager.calculate_chain_path(low, self.get_sink(), chain_path_added_limit))
    }

    /// Returns a Vec of header samples since genesis
    /// ordered by ascending daa_score, first entry is genesis
    fn get_chain_block_samples(&self) -> Vec<DaaScoreTimestamp> {
        // We need consistency between the past pruning points, selected chain and header store reads
        let _guard = self.pruning_lock.blocking_read();

        // Sorted from genesis to latest pruning_point_headers
        let pp_headers = self.pruning_point_compact_headers();
        let step_divisor: usize = 3; // The number of extra samples we'll get from blocks after last pp header
        let prealloc_len = pp_headers.len() + step_divisor + 1;

        let mut sample_headers;

        // Part 1: Add samples from pruning point headers:
        if self.config.net.network_type == NetworkType::Mainnet {
            // For mainnet, we add extra data (16 pp headers) from before checkpoint genesis.
            // Source: https://github.com/kaspagang/kaspad-py-explorer/blob/main/src/tx_timestamp_estimation.ipynb
            // For context see also: https://github.com/kaspagang/kaspad-py-explorer/blob/main/src/genesis_proof.ipynb
            const POINTS: &[DaaScoreTimestamp] = &[
                DaaScoreTimestamp { daa_score: 0, timestamp: 1636298787842 },
                DaaScoreTimestamp { daa_score: 87133, timestamp: 1636386662010 },
                DaaScoreTimestamp { daa_score: 176797, timestamp: 1636473700804 },
                DaaScoreTimestamp { daa_score: 264837, timestamp: 1636560706885 },
                DaaScoreTimestamp { daa_score: 355974, timestamp: 1636650005662 },
                DaaScoreTimestamp { daa_score: 445152, timestamp: 1636737841327 },
                DaaScoreTimestamp { daa_score: 536709, timestamp: 1636828600930 },
                DaaScoreTimestamp { daa_score: 624635, timestamp: 1636912614350 },
                DaaScoreTimestamp { daa_score: 712234, timestamp: 1636999362832 },
                DaaScoreTimestamp { daa_score: 801831, timestamp: 1637088292662 },
                DaaScoreTimestamp { daa_score: 890716, timestamp: 1637174890675 },
                DaaScoreTimestamp { daa_score: 978396, timestamp: 1637260956454 },
                DaaScoreTimestamp { daa_score: 1068387, timestamp: 1637349078269 },
                DaaScoreTimestamp { daa_score: 1139626, timestamp: 1637418723538 },
                DaaScoreTimestamp { daa_score: 1218320, timestamp: 1637495941516 },
                DaaScoreTimestamp { daa_score: 1312860, timestamp: 1637609671037 },
            ];
            sample_headers = Vec::<DaaScoreTimestamp>::with_capacity(prealloc_len + POINTS.len());
            sample_headers.extend_from_slice(POINTS);
        } else {
            sample_headers = Vec::<DaaScoreTimestamp>::with_capacity(prealloc_len);
        }

        for header in pp_headers.iter() {
            sample_headers.push(DaaScoreTimestamp { daa_score: header.1.daa_score, timestamp: header.1.timestamp });
        }

        // Part 2: Add samples from recent chain blocks
        let sc_read = self.storage.selected_chain_store.read();
        let high_index = sc_read.get_tip().unwrap().0;
        // The last pruning point is always expected in the selected chain store. However if due to some reason
        // this is not the case, we prefer not crashing but rather avoid sampling (hence set low index to high index)
        let low_index = sc_read.get_by_hash(pp_headers.last().unwrap().0).optional().unwrap().unwrap_or(high_index);
        let step_size = cmp::max((high_index - low_index) / (step_divisor as u64), 1);

        // We chain `high_index` to make sure we sample sink, and dedup to avoid sampling it twice
        for index in (low_index + step_size..=high_index).step_by(step_size as usize).chain(once(high_index)).dedup() {
            let compact = self
                .storage
                .headers_store
                .get_compact_header_data(sc_read.get_by_index(index).expect("store lock is acquired"))
                .unwrap();
            sample_headers.push(DaaScoreTimestamp { daa_score: compact.daa_score, timestamp: compact.timestamp });
        }

        sample_headers
    }
    fn get_transactions_by_accepting_daa_score(
        &self,
        accepting_daa_score: u64,
        tx_ids: Option<Vec<TransactionId>>,
        tx_type: TransactionType,
    ) -> ConsensusResult<TransactionQueryResult> {
        let _guard = self.pruning_lock.blocking_read();
        use kaspa_consensus_core::errors::consensus::HistoryReadV1;
        let scope = || self.config.params.isolated_gc2_profile()
            .map(|_| self.virtual_processor.checked_history_scope_v1().map_err(VirtualStateProcessor::history_read_error_v1))
            .transpose();
        let history = scope()?;
        let (generation, tip, _) = self.checked_sink_generation_v1()?;
        let result = (|| {
            let root = self.pruning_point_store.read().retention_period_root()
                .map_err(reader_store_io_error).map_err(VirtualStateProcessor::history_read_error_v1)?;
            match tx_type {
                TransactionType::Transaction => {
                    let blocks = self.virtual_processor.accepting_chain_blocks_at_daa_score(accepting_daa_score, root)?;
                    self.accepted_transactions_read_v1(&blocks, None, tx_ids)
                }
                TransactionType::SignableTransaction => Ok(TransactionQueryResult::SignableTransaction(Arc::new(
                    self.virtual_processor.get_populated_transactions_by_accepting_daa_score(tx_ids, accepting_daa_score, root)?,
                ))),
            }
        })();
        let (after, selected, _) = self.checked_sink_generation_v1()?;
        if generation != after || tip != selected || history != scope()? {
            return Err(ConsensusError::History(HistoryReadV1::GenerationChanged, "selected chain changed during acceptance query".into()));
        }
        result
    }

    fn get_transactions_by_block_acceptance_data(
        &self,
        accepting_block: BlockHash,
        block_acceptance_data: MergesetBlockAcceptanceData,
        tx_ids: Option<Vec<TransactionId>>,
        tx_type: TransactionType,
    ) -> ConsensusResult<TransactionQueryResult> {
        // Need consistency between the acceptance store and the block transaction store.
        let _guard = self.pruning_lock.blocking_read();

        match tx_type {
            TransactionType::Transaction => self.accepted_transactions_read_v1(&[accepting_block], Some(&block_acceptance_data), tx_ids),
            TransactionType::SignableTransaction => Ok(TransactionQueryResult::SignableTransaction(Arc::new(
                self.virtual_processor.get_populated_transactions_by_block_acceptance_data(
                    tx_ids,
                    block_acceptance_data,
                    accepting_block,
                )?,
            ))),
        }
    }

    fn get_transactions_by_accepting_block(
        &self,
        accepting_block: BlockHash,
        tx_ids: Option<Vec<TransactionId>>,
        tx_type: TransactionType,
    ) -> ConsensusResult<TransactionQueryResult> {
        // need consistency between the acceptance store and the block transaction store,
        let _guard = self.pruning_lock.blocking_read();

        match tx_type {
            TransactionType::Transaction => self.accepted_transactions_read_v1(&[accepting_block], None, tx_ids),
            TransactionType::SignableTransaction => Ok(TransactionQueryResult::SignableTransaction(Arc::new(
                self.virtual_processor.get_populated_transactions_by_accepting_block(tx_ids, accepting_block)?,
            ))),
        }
    }

    fn get_virtual_parents(&self) -> BlockHashSet {
        self.lkg_virtual_state.load().parents.iter().copied().collect()
    }

    fn get_virtual_parents_len(&self) -> usize {
        self.lkg_virtual_state.load().parents.len()
    }

    fn get_virtual_utxos(
        &self,
        from_outpoint: Option<TransactionOutpoint>,
        chunk_size: usize,
        skip_first: bool,
    ) -> Vec<(TransactionOutpoint, UtxoEntry)> {
        let virtual_stores = self.virtual_stores.read();
        let iter = virtual_stores.utxo_set.seek_iterator(from_outpoint, chunk_size, skip_first);
        iter.map(|item| item.unwrap()).collect()
    }

    fn get_dns_reserve_balance(&self, block: BlockHash) -> Option<u64> {
        let _guard = self.pruning_lock.blocking_read();
        self.dns_reserve_balance_checked_v1(block).ok().flatten()
    }

    fn get_palw_acceptance_reads_v1(
        &self,
        blocks: Vec<BlockHash>,
        outpoints: Vec<TransactionOutpoint>,
    ) -> ConsensusResult<kaspa_consensus_core::api::PalwAcceptanceReadsV1> {
        use crate::model::stores::virtual_state::VirtualStateStoreReader;
        if blocks.len() > 64 || outpoints.len() > 64 {
            return Err(ConsensusError::General("at most 64 reserve blocks and 64 outpoints per acceptance read"));
        }
        let _pruning = self.pruning_lock.blocking_read();
        let virtual_stores = self.virtual_stores.read();
        let unavailable = |e| ConsensusError::GeneralOwned(format!("PALW acceptance read: {e}"));
        let state = virtual_stores.state.get().map_err(unavailable)?;
        let reserve_balances = blocks
            .into_iter()
            .map(|block| self.dns_reserve_balance_checked_v1(block).map(|balance| (block, balance)))
            .collect::<ConsensusResult<Vec<_>>>()?;
        let outpoints = outpoints
            .into_iter()
            .map(|outpoint| {
                UtxoSetStoreReader::get(&virtual_stores.utxo_set, &outpoint)
                    .optional()
                    .map(|entry| (outpoint, entry.map(|entry| entry.as_ref().clone())))
                    .map_err(unavailable)
            })
            .collect::<ConsensusResult<Vec<_>>>()?;
        Ok(kaspa_consensus_core::api::PalwAcceptanceReadsV1 {
            virtual_parents: state.parents.iter().copied().collect(),
            sink: state.ghostdag_data.selected_parent,
            virtual_daa: state.daa_score,
            reserve_balances,
            outpoints,
        })
    }

    fn get_checked_selected_utxo_entry_v1(&self, outpoint: TransactionOutpoint) -> std::io::Result<Option<UtxoEntry>> {
        let stores = self.virtual_stores.read();
        // Take the sidecar-checked snapshot inside the UTXO read lock.
        let (_, state) = self.checked_sink_snapshot_v1().map_err(std::io::Error::other)?;
        state.utxo_diff.entry_before(&outpoint, |point| {
            UtxoSetStoreReader::get(&stores.utxo_set, point).optional()
                .map(|entry| entry.map(|utxo| utxo.as_ref().clone()))
                .map_err(reader_store_io_error)
        })
    }

    fn get_checked_virtual_utxo_entry_v1(&self, outpoint: TransactionOutpoint) -> std::io::Result<Option<UtxoEntry>> {
        let virtual_stores = self.virtual_stores.read();
        match UtxoSetStoreReader::get(&virtual_stores.utxo_set, &outpoint) {
            Ok(entry) => Ok(Some(entry.as_ref().clone())),
            Err(kaspa_database::prelude::StoreError::KeyNotFound(_)) => Ok(None),
            Err(error) => Err(reader_store_io_error(error)),
        }
    }

    fn get_virtual_utxo_entry(&self, outpoint: TransactionOutpoint) -> Option<UtxoEntry> {
        let virtual_stores = self.virtual_stores.read();
        UtxoSetStoreReader::get(&virtual_stores.utxo_set, &outpoint).ok().map(|entry| entry.as_ref().clone())
    }

    fn get_tips(&self) -> Vec<BlockHash> {
        self.body_tips_store.read().get().unwrap().read().iter().copied().collect_vec()
    }

    fn get_tips_len(&self) -> usize {
        self.body_tips_store.read().get().unwrap().read().len()
    }

    fn get_pruning_point_utxos(
        &self,
        expected_pruning_point: BlockHash,
        from_outpoint: Option<TransactionOutpoint>,
        chunk_size: usize,
        skip_first: bool,
    ) -> ConsensusResult<Vec<(TransactionOutpoint, UtxoEntry)>> {
        let store_error = |e| ConsensusError::GeneralOwned(format!("reading pruning UTXOs for {expected_pruning_point}: {e}"));
        let check_point = || {
            if self.pruning_point_store.read().pruning_point().map_err(store_error)? == expected_pruning_point {
                Ok(())
            } else {
                Err(ConsensusError::UnexpectedPruningPoint)
            }
        };
        check_point()?;
        let meta = self.pruning_meta_stores.read();
        // Publication of the pruning point precedes the last UTXO diff; same-point
        // re-imports can also be incomplete. Check both under the page reader's lock.
        if meta.utxoset_position().map_err(store_error)? != expected_pruning_point
            || !meta.try_pruning_utxoset_stable_flag().map_err(store_error)?
        {
            return Err(ConsensusError::UnexpectedPruningPoint);
        }
        let utxos = meta.utxo_set.seek_iterator(from_outpoint, chunk_size, skip_first)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| ConsensusError::GeneralOwned(format!("reading pruning UTXO page for {expected_pruning_point}: {e}")))?;
        drop(meta);
        check_point()?;
        Ok(utxos)
    }

    fn palw_coinbase_commits_to(&self, network_domain: [u8; 64], block: BlockHash, commitment: &[u8; 64]) -> ConsensusResult<bool> {
        let local_domain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            self.config.params.net.to_string().as_bytes(),
            Some(self.config.params.genesis.hash),
        );
        if local_domain.as_bytes() != network_domain {
            return Ok(false);
        }
        Ok(self.palw_coinbase_commitment(block)?.as_ref() == Some(commitment))
    }

    fn palw_coinbase_commitment(&self, block: BlockHash) -> ConsensusResult<Option<[u8; 64]>> {
        let body = match self.get_block(block) {
            Err(ConsensusError::BlockNotFound(_)) => self.palw_qf1_source_body(block)?,
            result => result?,
        };
        let coinbase = body.transactions.first().ok_or(ConsensusError::MissingData(block))?;
        self.services
            .coinbase_manager
            .palw_coinbase_commitment(&coinbase.payload)
            .map_err(|error| ConsensusError::GeneralOwned(error.to_string()))
    }

    fn modify_coinbase_payload(&self, payload: Vec<u8>, miner_data: &MinerData) -> CoinbaseResult<Vec<u8>> {
        self.services.coinbase_manager.modify_coinbase_payload(payload, miner_data)
    }

    // PR-9.5c: trait signature widened to `MerkleRoot` (Hash64).
    fn calc_transaction_hash_merkle_root(&self, txs: &[Transaction]) -> kaspa_consensus_core::MerkleRoot {
        calc_hash_merkle_root(txs.iter())
    }

    fn validate_pruning_proof_standalone(&self, proof: &PruningPointProof) -> Result<(), PruningImportError> {
        self.services.pruning_proof_manager.validate_pruning_point_proof_standalone(proof)
    }

    fn validate_pruning_proof(
        &self,
        proof: &PruningPointProof,
        proof_metadata: &PruningProofMetadata,
    ) -> Result<(), PruningImportError> {
        self.services.pruning_proof_manager.validate_pruning_point_proof(proof, proof_metadata)
    }

    fn gc2_checkpoint_window_open_v1(&self) -> bool {
        crate::model::stores::gc2_bootstrap::freshness::ready(&self.config.params, !self.config.is_archival).is_ok()
    }

    fn gc2_checkpoint_ready_v1(&self) -> std::io::Result<()> {
        use crate::model::stores::gc2_bootstrap;
        // A continuously verified view retains its ledger rules after
        // bootstrap expiry. A safety hold still stops external publication.
        let pinned = gc2_bootstrap::trust::ready(&self.config.params, false)?;
        if !pinned {
            gc2_bootstrap::freshness::ready(&self.config.params, !self.config.is_archival)?;
        }
        if let Some(profile) = self.config.params.isolated_gc2_profile()
            && let Some(generation) = gc2_bootstrap::recovery::configured(profile)
        {
            let (version, state, row) = self.lkg_virtual_state.load_gc2_versioned();
            let Some(row) = row else {
                // No publication before activation or while building the
                // first view. A published active sink requires its sidecar.
                if self.config.params.isolated_gc2_profile_at(state.daa_score).is_some()
                    && !self.is_consensus_in_transitional_ibd_state()
                {
                    self.checked_sink_io_v1()?;
                }
                return Err(std::io::ErrorKind::WouldBlock.into());
            };
            let tip = row.ledger_tip;
            let ancestry = if pinned {
                row.check_view(profile, &state).map_err(reader_store_io_error).and_then(|()| {
                    self.virtual_processor.gc2_check_published_origin_v3(&self.config.params, generation.block(), version, row)
                })
            } else {
                self.virtual_processor.gc2_is_chain_ancestor_checked_v1(generation.block(), tip)
            };
            if self.lkg_virtual_state.load_versioned().0 != version {
                use kaspa_consensus_core::errors::consensus::HistoryReadV1;
                return Err(ConsensusError::History(HistoryReadV1::GenerationChanged, "GC2 checkpoint view changed".into()).into_history_io_v1());
            }
            if !ancestry? {
                return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "GC2 adopted checkpoint outside stable selected history"));
            }
        } else if pinned {
            return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "missing GC2 generation for pinned issuer"));
        }
        Ok(())
    }

    fn gc2_publication_ready_v1(&self) -> std::io::Result<u64> {
        // Staging IBD may use the checkpoint gate alone. An external
        // publication must come from the bound processor on both sides.
        self.require_gc2_writer()?;
        let version = self.lkg_virtual_state.load_versioned().0;
        self.gc2_checkpoint_ready_v1()?;
        let Some(profile) = self.config.params.isolated_gc2_profile() else { return Ok(version) };
        self.require_materials(version)?;
        let clean = self.virtual_processor.gc2_clean_generation_v1(profile, version)?;
        crate::model::stores::gc2_bootstrap::freshness::ready(&self.config.params, !self.config.is_archival)?;
        self.require_gc2_writer()?;
        if self.lkg_virtual_state.load_versioned().0 != clean {
            return Err(crate::model::stores::gc2_bootstrap::recovery::availability::generation_changed(
                "GC2 publication changed during writer confirmation",
            ));
        }
        Ok(clean)
    }

    fn gc2_material_refill_needed_v1(&self, epoch:u64) -> bool {
        self.config.params.isolated_gc2_profile().is_some() && self.material_gate.progress.lock().needs_scan(epoch, self.lkg_virtual_state.last_gc2_detach())
    }

    fn gc2_material_fetch_v1(&self, epoch:u64, tip:BlockHash, claim:BlockHash, source:BlockHash)
        -> Option<kaspa_consensus_core::api::gc2_fetch::Attempt> {
        self.config.params.isolated_gc2_profile()?;
        self.material_gate.transfers.begin(epoch, tip, claim, source)
    }

    fn gc2_material_resume_v1(&self, tip: BlockHash) -> std::io::Result<Option<BlockHash>> {
        self.material_resume(tip)
    }

    fn gc2_material_scope_v1(&self, tip: BlockHash) -> std::io::Result<(u64,u64)> {
        self.material_scope(tip)
    }

    fn history_read_kind_v1(&self, error: &std::io::Error) -> kaspa_consensus_core::errors::consensus::HistoryReadV1 {
        VirtualStateProcessor::history_read_kind_v1(error)
    }

    fn gc2_material_status_v1(&self, cursor:&str) -> std::io::Result<(u64,serde_json::Value)> {
        self.material_status_page(cursor)
    }

    fn gc2_sync_status_v1(&self) -> std::io::Result<(u64, serde_json::Value)> {
        use std::io::{Error, ErrorKind};
        use kaspa_consensus_core::errors::consensus::HistoryReadV1 as H;
        let profile=self.config.params.isolated_gc2_profile().ok_or(ErrorKind::Unsupported)?;
        let (version,state,row)=self.lkg_virtual_state.load_gc2_versioned();
        let (session, stable, synced) = self.gc2_import_observation_v1()?;
        let clock=crate::model::stores::gc2_bootstrap::freshness::ready(&self.config.params,!self.config.is_archival);
        let distribution = || crate::model::stores::gc2_bootstrap::trust::distribution(&self.config.params);
        let protection = distribution()?;
        let clock = gc2_sync_clock_v1(clock, protection.as_ref().is_some_and(|(held, _)| *held));
        let archive = crate::model::stores::gc2_certificates::DbGc2CertificateArchive::new(self.db.clone());
        let unpublished = self.virtual_processor.gc2_replay_pending_v1()
            || archive.publication_pending(profile).map_err(reader_store_io_error)?;
        let waiting=session.active.is_some() || session.utxos_started || session.utxos_imported || !stable || !synced;
        let budget=kaspa_utils::storage_budget::global().map(|b|b.snapshot());
        let paused=budget.as_ref().is_some_and(|s|s.paused);
        let memory=kaspa_core::memory_budget::global_memory_budget().snapshot();
        let material_view=||self.material_gate.progress.lock().at_detach(self.lkg_virtual_state.last_gc2_detach());
        let materials=material_view();
        let Gc2SyncPhaseV1 { phase, resume, history, reason } = gc2_sync_phase_v1(
            clock, paused, waiting, materials.held(session.epoch), unpublished,
            || {
                if !self.processors_started.load(Ordering::Acquire) || self.is_consensus_exiting.load(Ordering::Acquire) {
                    return Err(ErrorKind::WouldBlock.into());
                }
                self.checked_publication_at_v1(&state, row.as_ref())
            },
            || self.require_gc2_writer().and_then(|()| self.gc2_checkpoint_ready_v1()),
        );
        let history = if phase == "materialHold" { materials.cause(session.epoch) } else { history };
        let retention=|| -> std::io::Result<_> {
            let store=self.pruning_point_store.try_read().ok_or(ErrorKind::WouldBlock)?;
            let point=store.pruning_point().map_err(reader_store_io_error)?;
            let target=store.retention_period_root().map_err(reader_store_io_error)?;
            let completed=store.retention_checkpoint().map_err(reader_store_io_error)?;
            drop(store);
            let position=self.pruning_meta_stores.try_read().ok_or(ErrorKind::WouldBlock)?
                .utxoset_position().optional().map_err(reader_store_io_error)?;
            use crate::pipeline::virtual_processor::PalwPruningCaptureFaultV1;
            let missing=self.virtual_processor.palw_pruning_snapshot_missing_at_v1(point)
                .map_err(|e| match e {
                    PalwPruningCaptureFaultV1::Store(error) => reader_store_io_error(error),
                    PalwPruningCaptureFaultV1::NativeResource(reason) =>
                        crate::model::stores::gc2_bootstrap::recovery::availability::native(reason),
                    _ => Error::other(e.to_string()),
                })?;
            Ok((point,target,completed,position,missing))
        };
        let (point,target,completed,position,missing)=retention()?;
        // During import this is an observation of the saved publication only.
        // An absent selected view is not evidence of a fault-free frontier.
        let fault = if let Some(saved) = row.as_ref().filter(|_| !waiting && phase == "published") {
            Some(self.read_holder_state(saved.ledger_tip, |selected, _| {
                Ok(selected.gc2_consensus_fault_receipt(profile.id())?.is_some())
            })?)
        } else { None };
        let (secure, confirmed) = row.as_ref().map(|r| gc2_reportable_heads(fault, r.secure_head, r.confirmed_head()))
            .unwrap_or_default();
        let mut result=serde_json::json!({
            "retention":{
                "servingUtxoAt":position,"servingSnapshotMissing":missing,
                "servingPending":waiting || position!=Some(point) || missing,
                "bodyTarget":target,"bodyCheckpoint":completed,"collectionPending":target!=completed,
                "behindPruningPoint":completed!=point,"replayOrigin":profile.manifest().bootstrap.block,
                "acceptedLinkStorage":self.pruning_processor.gc2_link_storage(),
                "retainedBodyStorage":self.pruning_processor.gc2_body_storage(),
                "historyReaders":self.virtual_processor.gc2_reader_status_v1(),
                "operatorRetentionDays":self.config.retention_period_days,
                "liveSstBytes":self.db.property_int_value("rocksdb.live-sst-files-size").ok().flatten(),
                "pendingCompactionBytes":self.db.property_int_value("rocksdb.estimate-pending-compaction-bytes").ok().flatten()
            },
            "version":1,"phase":phase,"resume":resume,"checkpoint":crate::model::stores::gc2_bootstrap::recovery::status(profile),
            "historyRead":history.map(H::as_str),"historyResume":history.map(H::resume_key),
            "creditPublicationPending":unpublished,
            "materialRecovery":materials.status(session.epoch),
            "materialTransfersThisInstance":self.material_gate.transfers.snapshot(),
            "holdReason":reason,
            "archival":self.config.is_archival,
            "memory":{"limitBytes":memory.limit_bytes,"reservedBytes":memory.reserved_bytes,"pendingBytes":memory.pending_bytes},
            "storage":budget.map(|s|serde_json::json!({
                "usageKnown":s.usage_known,"capBytes":s.cap_bytes,"measuredBytes":s.measured_bytes(),
                "chargedBytes":s.charge_total,"paused":s.paused,
                "categories":kaspa_utils::storage_budget::StorageCategory::ALL.map(|c|serde_json::json!({
                    "name":c.name(),"reservedBytes":s.reserved[c.index()],"chargedBytes":s.charge[c.index()],
                    "measuredBytes":s.usage_known.then_some(s.scanned[c.index()])
                }))
            })),
            "pruningPoint":point,"importEpoch":session.epoch,"target":session.active.map(|s|s.point),
            "utxosStarted":session.utxos_started,"utxosImported":session.utxos_imported,
            "stable":stable,"anticoneSynced":synced,"virtualDaa":state.daa_score,
            "publication":row.map(|r|serde_json::json!({"generation":r.generation,"tip":r.ledger_tip,
                "network":r.network,"genesis":r.genesis,"profile":r.protocol_profile,
                "effectiveOrder":r.effective_order,"virtualBinding":r.virtual_binding,
                "profileFault":fault,"observedSecureHead":r.secure_head,"observedConfirmedHead":r.confirmed_head(),
                "secureHead":secure,"confirmedHead":confirmed,"certifiedIndex":r.certified_index,
                "palw":r.parent_palw_commitment,"utxo":r.parent_utxo_commitment,"evm":r.parent_evm_commitment}))
        });
        let (after, after_stable, after_synced) = self.gc2_import_observation_v1()?;
        gc2_sync_observation_guard_v1(version, self.lkg_virtual_state.load_versioned().0, || {
            Ok((session.epoch,session.active,session.utxos_started,session.utxos_imported,stable,synced)
                    == (after.epoch,after.active,after.utxos_started,after.utxos_imported,after_stable,after_synced)
                && (point,target,completed,position,missing)==retention()?
                && materials==material_view()
                && (self.virtual_processor.gc2_replay_pending_v1()
                    || archive.publication_pending(profile).map_err(reader_store_io_error)?) == unpublished)
        })?;
        if phase == "published" {
            self.require_materials(version)?;
            self.virtual_processor.gc2_clean_generation_v1(profile, version)?;
            crate::model::stores::gc2_bootstrap::freshness::ready(&self.config.params, !self.config.is_archival)?;
            self.require_gc2_writer()?;
        }
        // Custody can change without moving the tip or import epoch.
        // Sample the latest review step, but never splice two hold states.
        let current = distribution()?;
        gc2_sync_observation_guard_v1(version, self.lkg_virtual_state.load_versioned().0, || {
            Ok(protection.as_ref().map(|p| p.0) == current.as_ref().map(|p| p.0))
        })?;
        if let Some((held, status)) = current {
            result["trustAnchor"] = status;
            if held && result["publication"].is_object() {
                result["publication"]["secureHead"] = serde_json::Value::Null;
                result["publication"]["confirmedHead"] = serde_json::Value::Null;
            }
        }
        Ok((state.daa_score,result))
    }

    fn gc2_pruned_bootstrap_allowed_v1(&self, point: BlockHash) -> bool {
        self.virtual_processor.gc2_pruned_bootstrap_allowed_v1(point)
    }

    fn apply_pruning_proof(&self, proof: PruningPointProof, trusted_set: &[TrustedBlock]) -> PruningImportResult<()> {
        // Production proof/history context is established on fresh staging before
        // it receives an import session. Legacy context mutation cannot reset a
        // live or completed session, including one naming the same target.
        self.virtual_processor
            .with_pruning_import_session(None, |_| {
                let target = proof.first().and_then(|level| level.last()).ok_or(PruningImportError::PruningProofNotEnoughHeaders)?;
                self.virtual_processor.gc2_check_pruning_context_v1(target)?;
                self.services.pruning_proof_manager.apply_proof(proof, trusted_set)
            })
    }

    fn import_pruning_points(&self, pruning_points: PruningPointsList) -> PruningImportResult<()> {
        self.virtual_processor
            .with_pruning_import_session(None, |_| {
                let target = pruning_points.last().ok_or(PruningImportError::PruningProofNotEnoughHeaders)?;
                self.virtual_processor.gc2_check_pruning_context_v1(target)?;
                self.services.pruning_proof_manager.import_pruning_points(&pruning_points)
            })
    }

    fn begin_pruning_point_import(&self, point: BlockHash) -> PruningImportResult<PruningImportSessionV1> {
        self.virtual_processor.begin_pruning_point_import(point)
    }

    fn pruning_import_session(&self) -> PruningImportResult<PruningImportSessionStateV1> {
        self.virtual_processor.pruning_import_session()
    }

    fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
        self.virtual_processor.pruning_import_status()
    }

    fn append_imported_pruning_point_utxos(
        &self,
        chunk: &[(TransactionOutpoint, UtxoEntry)],
        multiset: &mut MuHash,
    ) -> PruningImportResult<()> {
        self.virtual_processor
            .with_pruning_import_session(None, |_| self.virtual_processor.append_pruning_import_utxos(None, chunk, multiset))
    }

    fn append_imported_pruning_point_utxos_for_session(
        &self,
        session: PruningImportSessionV1,
        chunk: &[(TransactionOutpoint, UtxoEntry)],
        multiset: &mut MuHash,
    ) -> PruningImportResult<()> {
        self.virtual_processor.with_pruning_import_session(Some(session), |state| {
            if !state.utxos_started || state.utxos_imported {
                return Err(PruningImportError::PruningImportSessionRefused {
                    point: session.point,
                    epoch: session.epoch,
                    reason: "UTXO append is outside the active stream phase".into(),
                });
            }
            self.virtual_processor.append_pruning_import_utxos(Some(session.point), chunk, multiset)
        })
    }

    fn import_pruning_point_utxo_set(&self, point: BlockHash, multiset: MuHash) -> PruningImportResult<()> {
        self.virtual_processor
            .with_pruning_import_session(None, |_| self.virtual_processor.import_pruning_point_utxo_set(point, multiset))
    }

    fn import_pruning_point_utxo_set_for_session(&self, session: PruningImportSessionV1, multiset: MuHash) -> PruningImportResult<()> {
        self.virtual_processor.finish_pruning_utxos_for_session(session, multiset, None)
    }

    fn import_pruning_utxos_with_pq_parent(
        &self, session: PruningImportSessionV1, multiset: MuHash, parent: kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2,
    ) -> PruningImportResult<()> {
        self.virtual_processor.finish_pruning_utxos_for_session(session, multiset, Some(parent))
    }

    fn pq_pruning_parent_for_serve(&self, requested: BlockHash) -> Result<Option<(
        kaspa_consensus_core::palw_native_resource_v1::NativeStateCarriageV1,
        Option<kaspa_consensus_core::palw_native_resource_v1::NativeDemandLeaseV1>,
    )>, String> {
        self.virtual_processor.pq_pruning_parent_for_serve(requested)
    }

    fn import_pruning_point_evm_state_for_session(
        &self,
        session: PruningImportSessionV1,
        header: kaspa_consensus_core::evm::EvmExecutionHeader,
        snapshot: kaspa_consensus_core::evm::EvmStateSnapshot,
    ) -> PruningImportResult<()> {
        self.virtual_processor.with_pruning_import_session(Some(session), |_| {
            self.virtual_processor.import_pruning_point_evm_state(session.point, header, snapshot)
        })
    }

    fn import_pruning_point_palw_state_for_session(
        &self,
        session: PruningImportSessionV1,
        carriage: kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2,
    ) -> PruningImportResult<()> {
        self.virtual_processor.with_pruning_import_session(Some(session), |_| {
            self.virtual_processor.import_pruning_point_palw_state(session.point, carriage)
        })
    }

    fn import_pruning_point_palw_snapshot_for_session(
        &self,
        session: PruningImportSessionV1,
        carriage: kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2,
        declarations: Vec<(kaspa_hashes::Hash64, Vec<u8>)>,
        complete: bool,
    ) -> PruningImportResult<()> {
        self.import_pruning_point_palw_with_charges_v2(session, carriage, declarations, complete, None, None)
    }

    fn palw_snapshot_relay_charges_v2(
        &self,
        carriage: &kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2,
    ) -> std::io::Result<Option<kaspa_consensus_core::api::relay_charges::RelayChargesV2>> {
        let Some(route) = &carriage.kernel_route else { return Ok(None) };
        self.storage.palw_state_v2_store.read().snapshot_relay_charges_v2(&route.aux).map_err(reader_store_io_error)
    }

    fn write_pruning_journals_v2(
        &self,
        carriage: &kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2,
        output: &mut dyn std::io::Write,
    ) -> std::io::Result<()> {
        self.virtual_processor.write_pruning_journals_v2(carriage, output)
    }

    fn import_pruning_point_palw_with_charges_v2(
        &self,
        session: PruningImportSessionV1,
        carriage: kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2,
        declarations: Vec<(kaspa_hashes::Hash64, Vec<u8>)>,
        complete: bool,
        charges: Option<kaspa_consensus_core::api::relay_charges::RelayChargesV2>,
        journals: Option<&mut kaspa_consensus_core::api::PruningJournalsV2<'_>>,
    ) -> PruningImportResult<()> {
        self.virtual_processor.with_pruning_import_session(Some(session), |_| {
            self.virtual_processor.import_pruning_point_palw_archive(session.point, carriage, Some((declarations, complete)), charges, journals)
        })
    }

    fn import_pruning_point_overlay_snapshot_for_session(
        &self,
        session: PruningImportSessionV1,
        snapshot: kaspa_consensus_core::dns_finality::OverlaySnapshot,
    ) -> PruningImportResult<()> {
        self.virtual_processor.with_pruning_import_session(Some(session), |_| {
            self.virtual_processor.import_pruning_point_overlay_snapshot(session.point, snapshot)
        })
    }

    // kaspa-pq ADR-0022: pruned-IBD EVM + overlay snapshot transfer.
    fn pruning_point_evm_state(
        &self,
        pruning_point: BlockHash,
    ) -> Option<(kaspa_consensus_core::evm::EvmExecutionHeader, kaspa_consensus_core::evm::EvmStateSnapshot)> {
        self.virtual_processor.pruning_point_evm_state(pruning_point)
    }

    fn import_pruning_point_evm_state(
        &self,
        pruning_point: BlockHash,
        evm_header: kaspa_consensus_core::evm::EvmExecutionHeader,
        snapshot: kaspa_consensus_core::evm::EvmStateSnapshot,
    ) -> PruningImportResult<()> {
        self.virtual_processor.with_pruning_import_session(None, |_| {
            self.virtual_processor.import_pruning_point_evm_state(pruning_point, evm_header, snapshot)
        })
    }

    fn pruning_point_overlay_snapshot(&self) -> Option<kaspa_consensus_core::dns_finality::PruningPointOverlaySnapshot> {
        self.virtual_processor.pruning_point_overlay_snapshot()
    }

    fn palw_seat_duties_v2(
        &self,
        mine: Vec<kaspa_consensus_core::palw_state_v2::PalwBondKeyV2>,
    ) -> Vec<kaspa_consensus_core::palw_producer_v2::PalwSeatDutyV2> {
        self.virtual_processor.palw_seat_duties_v2_impl(&mine)
    }

    fn palw_tir_shard_watch_duties_v1(
        &self,
        watcher: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Vec<kaspa_consensus_core::palw_producer_v2::PalwSeatDutyV2> {
        self.virtual_processor.palw_tir_shard_watch_duties_v1_impl(&watcher)
    }

    fn palw_court_duties_v2(
        &self,
        mine: Vec<kaspa_consensus_core::palw_state_v2::PalwBondKeyV2>,
    ) -> Vec<kaspa_consensus_core::palw_producer_v2::PalwCourtDutyV2> {
        self.virtual_processor.palw_court_duties_v2_impl(&mine)
    }

    fn palw_held_pursuit_seeds_v1(
        &self,
        mine: Vec<kaspa_consensus_core::palw_state_v2::PalwBondKeyV2>,
    ) -> kaspa_consensus_core::palw_producer_v2::PalwHeldPursuitSeedsV1 {
        self.virtual_processor.palw_held_pursuit_seeds_v1_impl(&mine)
    }

    fn palw_da_duties_v2(
        &self,
        mine: Vec<kaspa_consensus_core::palw_state_v2::PalwBondKeyV2>,
    ) -> Vec<kaspa_consensus_core::palw_producer_v2::PalwDaDutyV2> {
        self.virtual_processor.palw_da_duties_v2_impl(&mine)
    }

    fn palw_disclosure_duties_v1(
        &self,
        mine: Vec<kaspa_consensus_core::palw_state_v2::PalwBondKeyV2>,
    ) -> kaspa_consensus_core::palw_producer_v2::PalwDisclosureDutiesV1 {
        self.virtual_processor.palw_disclosure_duties_v1_impl(&mine)
    }

    fn palw_provider_da_answer_current_v1(
        &self,
        duty: &kaspa_consensus_core::palw_producer_v2::PalwDisclosureDutyV1,
        roots: &kaspa_consensus_core::palw_evidence_v1::ClaimRoots,
        stage: kaspa_consensus_core::palw_producer_v2::PalwProviderDaAnswerStageV1,
    ) -> Result<Option<kaspa_consensus_core::palw_producer_v2::PalwProviderDaCurrentViewV1>, String> {
        self.virtual_processor.palw_provider_da_answer_current_v1(duty, roots, stage)
    }

    fn palw_provider_da_view_current_v1(&self, view: &kaspa_consensus_core::palw_producer_v2::PalwProviderDaCurrentViewV1) -> bool {
        self.virtual_processor.palw_provider_da_view_current_v1(view)
    }

    fn palw_da_accusation_check_v1(
        &self,
        claim: kaspa_consensus_core::Hash64,
        accuser: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Option<kaspa_consensus_core::palw_producer_v2::PalwDaAccusationCheckV1> {
        self.virtual_processor.palw_da_accusation_check_v1_impl(claim, accuser)
    }

    fn palw_staged_paid_authority_v1(
        &self,
        key: (kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2),
    ) -> Result<Option<kaspa_consensus_core::palw_staged_court_state_v1::PalwStagedPaidAuthorityV1>, String> {
        self.virtual_processor.palw_staged_paid_authority_v1_impl(key)
    }

    fn palw_staged_owned_context_v1(
        &self,
        key: (kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2),
    ) -> Result<
        Option<(
            kaspa_consensus_core::palw_step_leg::PalwStepBindingV2,
            kaspa_consensus_core::palw_freeprompt_v3::PalwFreePromptJobV3,
        )>,
        String,
    > {
        self.virtual_processor.palw_staged_owned_context_v1_impl(key)
    }

    fn palw_staged_owned_progress_v1(
        &self,
        key: (kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2),
    ) -> Result<Option<kaspa_consensus_core::palw_staged_court_state_v1::PalwStagedOwnedProgressV1>, String> {
        self.virtual_processor.palw_staged_owned_progress_v1_impl(key)
    }

    fn palw_staged_owned_seed_v1(
        &self,
        key: (kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2),
    ) -> Result<Option<kaspa_consensus_core::palw_constraint_stream_carriage_v1::PalwConstraintStreamSeedV1>, String> {
        self.virtual_processor.palw_staged_owned_seed_v1_impl(key)
    }

    fn palw_tokenizer_artifact_inventory_v1(
        &self,
        class: kaspa_consensus_core::Hash64,
        opener: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Result<Option<kaspa_consensus_core::palw_staged_court_state_v1::PalwTokenizerArtifactInventoryProgressV1>, String> {
        self.virtual_processor.palw_tokenizer_artifact_inventory_v1_impl(class, opener)
    }

    fn palw_staged_flat_source_v1(
        &self,
        key: (kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2),
    ) -> Result<Option<kaspa_consensus_core::palw_staged_court_state_v1::PalwStagedFlatProgressV1>, String> {
        self.virtual_processor.palw_staged_flat_source_v1_impl(key)
    }

    fn palw_staged_float_source_v1(
        &self,
        key: (kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2),
    ) -> Result<Option<kaspa_consensus_core::palw_staged_court_state_v1::PalwStagedFloatProgressV1>, String> {
        self.virtual_processor.palw_staged_float_source_v1_impl(key)
    }

    fn palw_staged_float_pin_v1(
        &self,
        key: (kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2),
        source: kaspa_consensus_core::Hash64,
        answerer: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Result<Option<kaspa_consensus_core::palw_float_constraint_source_v1::PalwFloatConstraintPinV1>, String> {
        self.virtual_processor.palw_staged_float_pin_v1_impl(key, source, answerer)
    }

    fn palw_staged_tir_view_v1(
        &self,
        claim: kaspa_consensus_core::Hash64,
        maximum_leaves: u64,
    ) -> Result<
        Option<(
            kaspa_consensus_core::palw_decode_view_v1::PalwDecodeViewV1,
            Box<kaspa_consensus_core::palw_public_binding_v1::PalwPublicTirBindingHeaderV1>,
        )>,
        String,
    > {
        self.virtual_processor.palw_staged_tir_view_v1_impl(claim, maximum_leaves)
    }

    fn palw_staged_owned_native_seed_v1(
        &self,
        key: (kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2),
    ) -> Result<Option<kaspa_consensus_core::palw_staged_bundle_v1::PalwStagedNativeSeedContextV1>, String> {
        self.virtual_processor.palw_staged_owned_native_seed_v1_impl(key)
    }

    fn palw_staged_tir_prefix_v1(
        &self,
        key: (kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2),
    ) -> Result<Option<kaspa_consensus_core::palw_staged_court_state_v1::PalwStagedTirPrefixProgressV1>, String> {
        self.virtual_processor.palw_staged_tir_prefix_v1_impl(key)
    }

    fn palw_tir_public_frame_v1(
        &self,
        claim: kaspa_consensus_core::Hash64,
    ) -> Result<Option<kaspa_consensus_core::palw_tir_public_claim_v1::PalwTirPublicFrameViewV1>, String> {
        self.virtual_processor.palw_tir_public_frame_v1_impl(claim)
    }

    fn palw_tir_public_conviction_preflight_v1(
        &self,
        filer: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        claim: kaspa_consensus_core::Hash64,
        evidence: kaspa_consensus_core::palw_tir_public_carriage_v1::PalwTirPublicConvictionEvidenceV1,
    ) -> Result<Option<Result<(), String>>, String> {
        self.virtual_processor.palw_tir_public_conviction_preflight_v1_impl(filer, claim, evidence)
    }

    fn palw_tir_public_staged_conviction_preflight_v2(
        &self,
        filer: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        claim: kaspa_consensus_core::Hash64,
        evidence: &kaspa_consensus_core::palw_tir_public_carriage_v1::PalwTirPublicConvictionEvidenceV1,
    ) -> Result<Option<Result<(), String>>, String> {
        self.virtual_processor.palw_tir_public_staged_conviction_preflight_v2_impl(filer, claim, evidence)
    }

    fn palw_tir_public_read_v1(
        &self,
        read: &mut dyn FnMut(&kaspa_consensus_core::palw_state_v2::PalwChainStateV2) -> Result<(), String>,
    ) -> Result<bool, String> {
        self.virtual_processor.palw_tir_public_read_v1_impl(read)
    }

    fn palw_tokenizer_registration_open_quote_v1(
        &self,
        open: kaspa_consensus_core::palw_tokenizer_registration_v1::TokenizerRegistrationOpenBodyV1,
    ) -> Result<
        Option<
            kaspa_consensus_core::api::TokenizerRegistrationReadSnapshotV1<
                Result<kaspa_consensus_core::palw_state_v2::TokenizerRegistrationOpenQuoteReadV1, String>,
            >,
        >,
        String,
    > {
        self.virtual_processor.tokenizer_registration_open_quote_read_v1(open)
    }

    fn palw_tokenizer_registration_status_v1(
        &self,
        open_id: kaspa_consensus_core::Hash64,
    ) -> Result<
        Option<
            kaspa_consensus_core::api::TokenizerRegistrationReadSnapshotV1<
                Option<
                    kaspa_consensus_core::palw_native_resource_v1::NativeRetainedV1<
                        kaspa_consensus_core::palw_state_v2::TokenizerRegistrationStatusReadV1,
                    >,
                >,
            >,
        >,
        String,
    > {
        self.virtual_processor.tokenizer_registration_status_read_v1(open_id)
    }

    fn palw_protected_original_quote_v1(
        &self,
        original: kaspa_consensus_core::palw_freeprompt_v3::PalwFreePromptCommitmentV3,
        header: kaspa_consensus_core::palw_public_binding_v1::PalwPublicTirBindingHeaderV1,
        material: kaspa_consensus_core::palw_protected_original_quote_v1::ProtectedOriginalQuoteMaterialV1,
    ) -> Result<Option<kaspa_consensus_core::palw_protected_original_quote_v1::ProtectedOriginalQuoteV1>, String> {
        self.virtual_processor.palw_protected_original_quote_v1_impl(original, header, material)
    }

    fn palw_tir_public_original_quote_v1(
        &self,
        original: kaspa_consensus_core::palw_freeprompt_v3::PalwFreePromptCommitmentV3,
        header: kaspa_consensus_core::palw_public_binding_v1::PalwPublicTirBindingHeaderV1,
    ) -> Result<Option<(u64, kaspa_consensus_core::palw_tir_public_allocation_v1::PalwTirPublicAllocationPlanV1)>, String> {
        self.virtual_processor.palw_tir_public_original_quote_v1_impl(original, header, None)
    }

    fn palw_tir_public_original_quote_with_diagnostics_v1(
        &self,
        original: kaspa_consensus_core::palw_freeprompt_v3::PalwFreePromptCommitmentV3,
        header: kaspa_consensus_core::palw_public_binding_v1::PalwPublicTirBindingHeaderV1,
        diagnostics: &mut Option<Box<kaspa_consensus_core::palw_tir_public_allocation_v1::PalwTirDoorDiagnosticsV1>>,
    ) -> Result<Option<(u64, kaspa_consensus_core::palw_tir_public_allocation_v1::PalwTirPublicAllocationPlanV1)>, String> {
        self.virtual_processor.palw_tir_public_original_quote_v1_impl(original, header, Some(diagnostics))
    }

    fn palw_staged_tir_prefix_leaf_index_v1(
        &self,
        key: (kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2),
        ordinal: u64,
        maximum_leaves: u64,
    ) -> Result<Option<u64>, String> {
        self.virtual_processor.palw_staged_tir_prefix_leaf_index_v1_impl(key, ordinal, maximum_leaves)
    }

    fn palw_staged_tir_layout_v1(
        &self,
        class_id: kaspa_consensus_core::Hash64,
    ) -> Option<kaspa_consensus_core::palw_tir_class_v1::PalwTirLayoutV1> {
        self.virtual_processor.palw_staged_tir_layout_v1_impl(class_id)
    }

    fn palw_staged_flat_pin_v1(
        &self,
        key: (kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2),
        source: kaspa_consensus_core::Hash64,
        answerer: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Result<Option<kaspa_consensus_core::palw_flat_constraint_stream_v1::PalwFlatConstraintPinV1>, String> {
        self.virtual_processor.palw_staged_flat_pin_v1_impl(key, source, answerer)
    }

    fn palw_staged_resolved_public_context_v1(
        &self,
        claim: kaspa_consensus_core::Hash64,
    ) -> Result<
        Option<(
            kaspa_consensus_core::palw_step_leg::PalwStepBindingV2,
            kaspa_consensus_core::palw_freeprompt_v3::PalwFreePromptJobV3,
        )>,
        String,
    > {
        self.virtual_processor.palw_staged_resolved_public_context_v1_impl(claim)
    }

    fn palw_staged_original_commitment_v1(
        &self,
        claim: kaspa_consensus_core::Hash64,
    ) -> Result<Option<kaspa_consensus_core::palw_freeprompt_v3::PalwFreePromptCommitmentV3>, String> {
        self.virtual_processor.palw_staged_original_commitment_v1_impl(claim)
    }

    fn palw_staged_history_recovery_v1(
        &self,
        key: (kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2),
        seed: kaspa_consensus_core::Hash64,
    ) -> Result<Option<kaspa_consensus_core::palw_staged_court_state_v1::PalwStagedHistoryRecoveryProgressV1>, String> {
        self.virtual_processor.palw_staged_history_recovery_v1_impl(key, seed)
    }

    fn palw_v2_accepted_daa_v1(&self) -> Option<u64> {
        self.virtual_processor.palw_v2_accepted_daa_v1_impl()
    }

    fn palw_staged_custody_delegations_to_v1(
        &self,
        custodian: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        after: Option<kaspa_consensus_core::Hash64>,
    ) -> Result<
        (
            Vec<(kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2)>,
            Option<kaspa_consensus_core::Hash64>,
        ),
        String,
    > {
        self.virtual_processor.palw_staged_custody_delegations_to_v1_impl(custodian, after)
    }

    fn palw_staged_history_grant_duty_v1(
        &self,
        claim: kaspa_consensus_core::Hash64,
        seat: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        receipt: kaspa_consensus_core::palw_panel_v2::PalwSeatReceiptV2,
    ) -> Result<Option<kaspa_consensus_core::palw_staged_court_state_v1::PalwHistoryGrantDutyV1>, String> {
        self.virtual_processor.palw_staged_history_grant_duty_v1_impl(claim, seat, receipt)
    }

    fn palw_history_response_duties_v1(
        &self,
        signer: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        after: Option<(
            u64,
            kaspa_consensus_core::Hash64,
            kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
            kaspa_consensus_core::Hash64,
        )>,
    ) -> Result<kaspa_consensus_core::palw_staged_court_state_v1::PalwStagedHistoryDutyPageV1, String> {
        self.virtual_processor.palw_history_response_duties_v1_impl(signer, after)
    }

    fn palw_staged_public_context_v1(
        &self,
        claim: kaspa_consensus_core::Hash64,
    ) -> Result<Option<kaspa_consensus_core::palw_staged_court_state_v1::PalwStagedPublicContextV1>, String> {
        self.virtual_processor.palw_staged_public_context_v1_impl(claim)
    }

    fn palw_staged_flat_duties_v1(
        &self,
        signer: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        after: Option<(u64, kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2)>,
    ) -> Result<
        (
            Vec<(kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2)>,
            Option<(u64, kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2)>,
        ),
        String,
    > {
        self.virtual_processor.palw_staged_flat_duties_v1_impl(signer, after)
    }

    fn palw_staged_selected_duties_v1(
        &self,
        signer: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        after: Option<(u64, kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2)>,
    ) -> Result<
        (
            Vec<(kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2)>,
            Option<(u64, kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2)>,
        ),
        String,
    > {
        self.virtual_processor.palw_staged_selected_duties_v1_impl(signer, after)
    }

    fn palw_staged_selected_events_v1(
        &self,
        key: (kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2),
    ) -> Result<Option<kaspa_consensus_core::palw_staged_court_state_v1::PalwStagedSelectedProgressV1>, String> {
        self.virtual_processor.palw_staged_selected_events_v1_impl(key)
    }

    fn palw_staged_bundle_plan_v1(
        &self,
        claim: kaspa_consensus_core::Hash64,
        actual_raw_cap: Option<u64>,
    ) -> Result<Option<kaspa_consensus_core::palw_staged_bundle_v1::PalwStagedBundlePlanV1>, String> {
        self.virtual_processor.palw_staged_bundle_plan_v1_impl(claim, actual_raw_cap)
    }

    fn palw_prefix_response_duties_v1(
        &self,
        signer: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        after: Option<(u64, kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2)>,
    ) -> Result<kaspa_consensus_core::palw_staged_court_state_v1::PalwPrefixResponsePageV1, String> {
        self.virtual_processor.palw_prefix_response_duties_v1_impl(signer, after)
    }

    fn palw_prefix_page_write_v1(
        &self,
        snapshot: kaspa_consensus_core::BlockHash,
        key: (kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_state_v2::PalwBondKeyV2),
        seed_id: kaspa_consensus_core::Hash64,
        opening: kaspa_consensus_core::palw_prefix_gdn_paged_v1::PalwGdnOwnedPageOpeningV1,
    ) -> Result<Vec<i32>, String> {
        self.virtual_processor.palw_prefix_page_write_v1_impl(snapshot, key, seed_id, opening)
    }

    fn palw_prefix_history_record_v1(
        &self,
        snapshot: kaspa_consensus_core::BlockHash,
        request: kaspa_consensus_core::palw_prefix_history_v1::PalwPrefixHistoryRequestV1,
    ) -> Result<Option<kaspa_consensus_core::palw_prefix_history_v1::PalwPrefixHistoryRecordV1>, String> {
        self.virtual_processor.palw_prefix_history_record_v1_impl(snapshot, request)
    }

    fn palw_prefix_history_record_current_v1(
        &self,
        request: kaspa_consensus_core::palw_prefix_history_v1::PalwPrefixHistoryRequestV1,
    ) -> Result<Option<kaspa_consensus_core::palw_prefix_history_v1::PalwPrefixHistoryRecordV1>, String> {
        self.virtual_processor.palw_prefix_history_record_current_v1_impl(request)
    }

    fn palw_staged_cache_gc_page_v1(
        &self,
        after: Option<(u64, kaspa_consensus_core::Hash64)>,
        limit: usize,
    ) -> Result<kaspa_consensus_core::palw_prefix_history_v1::PalwStagedCacheGcPageV1, String> {
        let (version, tip, _) = self.checked_sink_generation_v1().map_err(|e| e.to_string())?;
        let page = self.virtual_processor.palw_staged_cache_gc_page_v1_impl(after, limit)?;
        if !page.leases.is_empty() && self.config.params.isolated_gc2_profile().is_some() {
            self.check_material_finality(version, tip, page.pruning_block)?;
            if self.pruning_point_store.read().pruning_point().map_err(|e|e.to_string())? != page.pruning_block {
                return Err("material cache release point changed".into());
            }
        }
        Ok(page)
    }

    fn palw_staged_cache_gc_ack_v1(
        &self,
        lease: kaspa_consensus_core::palw_prefix_history_v1::PalwStagedCacheLeaseV1,
    ) -> Result<bool, String> {
        self.virtual_processor.palw_staged_cache_gc_ack_v1_impl(lease)
    }

    fn palw_shared_claim_cache_gc_page_v1(
        &self,
        after: Option<(u64, kaspa_consensus_core::Hash64)>,
        limit: usize,
    ) -> Result<kaspa_consensus_core::palw_prefix_history_v1::PalwSharedClaimCacheGcPageV1, String> {
        let (version, tip, _) = self.checked_sink_generation_v1().map_err(|e| e.to_string())?;
        let page = self.virtual_processor.palw_shared_claim_cache_gc_page_v1_impl(after, limit)?;
        if !page.leases.is_empty() && self.config.params.isolated_gc2_profile().is_some() {
            self.check_material_finality(version, tip, page.pruning_block)?;
            if self.pruning_point_store.read().pruning_point().map_err(|e|e.to_string())? != page.pruning_block {
                return Err("material cache release point changed".into());
            }
        }
        Ok(page)
    }

    fn palw_shared_claim_cache_gc_ack_v1(
        &self,
        lease: kaspa_consensus_core::palw_prefix_history_v1::PalwSharedClaimCacheLeaseV1,
    ) -> Result<bool, String> {
        self.virtual_processor.palw_shared_claim_cache_gc_ack_v1_impl(lease)
    }

    fn palw_rfc0016_report_v1(&self, class: Option<kaspa_consensus_core::Hash64>) -> Result<Option<(u64, bool, String)>, String> {
        self.virtual_processor.palw_rfc0016_report_v1_impl(class)
    }

    fn palw_status_view_v1(
        &self,
        view: kaspa_consensus_core::palw_user_status_v1::PalwStatusViewV1,
    ) -> std::io::Result<Option<(u64, Option<String>)>> {
        use kaspa_consensus_core::palw_user_status_v1::{self as views, PalwStatusViewV1};
        use kaspa_consensus_core::palw_bond_budget_v1::first_exec::Schedule;
        // Pin the allocation row, header/body evidence and post-state to one
        // publication, including an A -> B -> A reorg or a pruning import.
        let pinned = matches!(&view, PalwStatusViewV1::ModelAllocation(Some(_)))
            && matches!(self.config.params.first_exec_schedule(), Some(Schedule::Genesis(..)));
        let publication = pinned.then(|| self.pq_publication()).transpose()?;
        let response = self.virtual_processor.palw_user_view_typed(|state, params, clock, _| {
            if publication.is_some_and(|(_, _, tip, _)| state.last_point().map(|p| p.block) != Some(tip)) {
                return Err(std::io::Error::from(std::io::ErrorKind::WouldBlock));
            }
            if let PalwStatusViewV1::CapitalPreflight(request) = &view {
                let report = kaspa_consensus_core::palw_bond_budget_v1::preflight::inspect(
                    state, params, &self.config.params, clock.next_daa, request,
                ).map_err(|reason| std::io::Error::new(std::io::ErrorKind::InvalidInput, reason))?;
                return Ok(Some(serde_json::to_string(&report).map_err(std::io::Error::other)?));
            }
            if let PalwStatusViewV1::KernelClasses = view {
                return Ok(kaspa_consensus_core::palw_user_job_views_v1::palw_kernel_classes_with_network_v1(
                    state, params, clock, Some(&self.config.params),
                ).map(|doc| doc.to_string()));
            }
            if let PalwStatusViewV1::ModelAllocation(model) = view {
                use kaspa_consensus_core::palw_tb1::exec_close_carrier::{ExecCloseCarrier, carrier_transaction};
                let header = |id| {
                    let h = self.headers_store.get_header(id).ok()?;
                    (h.hash == id && kaspa_consensus_core::hashing::header::hash(&h) == id).then_some(h)
                };
                return Ok(views::palw_model_allocation_with_slots_v1(
                    state, params, model.as_ref(), clock.next_daa, Some(&self.config.params),
                    |id| header(id).map(|h| (h.daa_score, h.blue_score)),
                    |id, slot, reservation| {
                        let h = header(id)?;
                        let body = self.block_transactions_store.get(id).ok()?;
                        if h.hash_merkle_root != calc_hash_merkle_root(body.iter()) { return None; }
                        let carrier = carrier_transaction(body.as_slice()).ok()?;
                        ExecCloseCarrier::read_observed_slot(&h, &carrier.payload, slot, reservation).ok()
                    },
                    Some(&|tip, at, visit| self.virtual_processor.palw_read_schedule_with_successor_v2(tip, at, visit)),
                ).map(|doc| doc.to_string()));
            }
            let mut doc = views::palw_status_view_checked_with_fees_v1(
                state, params, view.clone(), clock, self.config.params.palw_current_protocol_cut(),
                self.config.params.moe3_burn_only_at(clock.next_daa),
            ).map_err(|reason| kaspa_consensus_core::palw_state_v2::moe3_award::SelectedStateError::attach(
                state.state_root(), std::io::Error::new(std::io::ErrorKind::InvalidData, reason.to_string())))?;
            // The model predicate can be false even on a legacy contract
            // where it does not gate production. Use this view's candidate DAA.
            if let PalwStatusViewV1::Mad2Admission(model) = view
                && let Some(doc) = doc.as_mut()
            {
                let params = &self.config.params;
                doc["commonAdmissionActive"] = params.palw_common_admission_active_at(clock.next_daa).into();
                if let Some(model) = model {
                    let receipt = state.effective_admission_receipt_at_cut(model, clock.next_daa, params.palw_current_protocol_cut());
                    doc["model"]["effectiveQuorum"] = receipt
                        .and_then(|(block, vote)| (vote.proposal.model == model).then_some(block))
                        .and_then(|block| state.mad2_retained_quorum(params, block)).unwrap_or_default();
                }
            }
            if let PalwStatusViewV1::Moe3Award(claim) = view
                && let Some(doc) = doc.as_mut()
                && let Some(contribution) = state.permanent_lp_observation(claim, &self.config.params)
                    .map_err(|error| kaspa_consensus_core::palw_state_v2::moe3_award::SelectedStateError::attach(state.state_root(), error))?
            {
                doc["permanentLp"] = contribution;
            }
            if let PalwStatusViewV1::Moe3Award(claim) = view
                && let Some(doc) = doc.as_mut()
                && let Some(custody) = state.moe3_deferred_award_status_checked(claim, |low, high| {
                    self.is_chain_ancestor_of(low, high).ok()
                }).map_err(|reason|
                    kaspa_consensus_core::palw_state_v2::moe3_award::SelectedStateError::attach(
                        state.state_root(), std::io::Error::new(std::io::ErrorKind::InvalidData, reason)))?
            {
                doc["deferredAward"] = custody;
            }
            if let PalwStatusViewV1::Moe3Award(claim) = view
                && let Some(doc) = doc.as_mut()
                && let Some(receipt) = state.moe3_award_receipt(claim)
                && state.moe3_issued_funding(claim).is_none()
            {
                let funding = self.historical_moe3_funding(claim, &receipt)
                    .map_err(|error| kaspa_consensus_core::palw_state_v2::moe3_award::SelectedStateError::attach(state.state_root(), error))?;
                doc["fundingEvidence"] = if funding.is_some() { "awardBlock" } else { "awardBlockUnavailable" }.into();
                doc["fundingOutput"] = funding.unwrap_or(serde_json::Value::Null);
            }
            Ok(doc.map(|doc| doc.to_string()))
        })?.map(|(daa, view)| view.map(|value| (daa, value))).transpose();
        if let Some(before) = publication && self.pq_publication()? != before {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        response
    }

    fn palw_claim_detail_v1(&self, claim: kaspa_consensus_core::Hash64) -> Result<Option<(u64, Option<String>)>, String> {
        self.virtual_processor.palw_user_view_v1_impl(|state, params, clock, anchor_delay| {
            let mut doc = kaspa_consensus_core::palw_user_views_v1::palw_claim_detail_json_v1(state, params, &claim, clock, anchor_delay)?;
            if let Some(lane) = self.config.params.palw_execution_lane_at(clock.next_daa)
                && let Some(seed) = kaspa_consensus_core::palw_user_views_v1::palw_g14_panel_seed_view_v1(
                    state, params, &claim, lane.schedule_span_daa_at(clock.next_daa), clock.next_daa,
                )
            {
                doc["g14PanelSeed"] = seed;
            }
            if let Some(slot) = self.virtual_processor.tfo3_draw_slot(state, params, claim) {
                doc["receiptDrawSlotDaa"] = slot.into();
                if let Some(draw) = self.virtual_processor.tfo3_draw_view(state, params, claim, slot, clock.next_daa) {
                    doc["receiptDraw"] = draw;
                }
            }
            Some(doc.to_string())
        })
    }

    fn palw_court_state_v1(
        &self,
        target: kaspa_consensus_core::palw_user_views_v1::PalwCourtTargetV1,
    ) -> std::io::Result<Option<(u64, Option<String>)>> {
        if let kaspa_consensus_core::palw_user_views_v1::PalwCourtTargetV1::ArchiveRelease { claim } = target {
            let (version,tip,_) = self.checked_sink_generation_v1().map_err(std::io::Error::other)?;
            let Some((anchor, _, finalized)) = self.palw_finalized_committed_archive_state(|_| Ok(())).map_err(std::io::Error::other)? else {
                return Ok(None);
            };
            let release = self.read_holder_state(tip, |state, _| {
                let point = state.last_point().ok_or(std::io::ErrorKind::WouldBlock)?;
                if state.fast_final_contract_exists(claim)? {
                    let current = state.fast_final_payload_release(claim)?;
                    let confirmed = finalized.fast_final_payload_release(claim)?;
                    let approved = match current {
                        Some(receipt) if Some(receipt) == confirmed
                            && receipt.released_block != kaspa_consensus_core::Hash64::default() => {
                            self.is_chain_ancestor_of(receipt.released_block, anchor).map_err(std::io::Error::other)?
                                && self.is_chain_ancestor_of(anchor, tip).map_err(std::io::Error::other)?
                        }
                        _ => false,
                    };
                    let release = current.filter(|_| approved);
                    let release_id = release.as_ref().map(|r| r.id()).transpose()?;
                    return Ok(Some((point.daa_score, Some(serde_json::json!({
                        "kind": "palwCourtArchiveRelease", "version": 3, "claimId": claim,
                        "genesis": self.config.params.genesis.hash, "selectedBlock": tip,
                        "selectedStateRoot": state.state_root(), "finalizedAnchor": anchor,
                        "finalizedStateRoot": finalized.state_root(), "release": approved,
                        "payloadRelease": release, "releaseId": release_id,
                        "rollbackFloor": release.map(|r| r.released_block),
                        "originalBlock": release.map(|r| r.original_block),
                        "courtTerminal": state.fast_final_court_terminal(claim)?,
                        "fastCourtWindow": state.fast_court_window(claim)?,
                        "publicRefutationWindow": state.fast_public_window(claim)?,
                        "payloadPins": state.fast_payload_pins(claim)?,
                    }).to_string()))));
                }
                let settled = finalized.qf1_archive_release_with_params(claim, Some(&self.config.params)).map_err(std::io::Error::other)?;
                let current = state.qf1_archive_release_with_params(claim, Some(&self.config.params)).map_err(std::io::Error::other)?;
                let retention = state.gc2_trace_retention(claim, point.daa_score)?;
                let confirmed_retention = finalized.last_point()
                    .map(|p| finalized.gc2_trace_retention(claim, p.daa_score)).transpose()?.flatten();
                let cache = state.gc2_trace_cache_release(claim).map_err(std::io::Error::other)?;
                let confirmed_cache = finalized.gc2_trace_cache_release(claim).map_err(std::io::Error::other)?;
                let cache_release = cache.filter(|_| cache == confirmed_cache && retention == confirmed_retention);
                let approved = settled.is_some() && current == settled && retention == confirmed_retention;
                Ok(Some((point.daa_score, Some(serde_json::json!({
                    "kind": "palwCourtArchiveRelease", "version": 1, "claimId": claim,
                    "genesis": self.config.params.genesis.hash, "selectedBlock": tip,
                    "finalizedAnchor": anchor, "release": approved,
                    "traceRetention": retention, "finalizedTraceRetention": confirmed_retention,
                    "ordinaryTraceCacheRelease": cache_release.is_some(), "cacheOriginalBlock": cache_release,
                    "originalBlock": settled.map(|(original, _)| original), "awardBlock": settled.map(|(_, award)| award),
                }).to_string()))))
            })?;
            self.check_material_publication(version).map_err(|error| std::io::Error::new(std::io::ErrorKind::WouldBlock,error))?;
            return Ok(release);
        }
        if let kaspa_consensus_core::palw_user_views_v1::PalwCourtTargetV1::BatchStop { claim } = target {
            return self.virtual_processor.palw_batch_stop_quote_v1_impl(claim).map_err(std::io::Error::other);
        }
        if let kaspa_consensus_core::palw_user_views_v1::PalwCourtTargetV1::BatchVerifyNumerical { claim } = target {
            return self.virtual_processor.palw_batch_numerical_verify_quote_v1_impl(claim).map_err(std::io::Error::other);
        }
        use kaspa_consensus_core::palw_user_views_v1::PalwCourtTargetV1 as Target;
        if matches!(
            &target,
            Target::BatchVerifyPlainOutputV2 { .. }
                | Target::BatchTerminalPlainOutputV2 { .. }
                | Target::BatchPlainOutputFullIdsOpenV2 { .. }
        ) {
            return self.virtual_processor.palw_batch_plain_output_quote_v2_impl(target).map_err(std::io::Error::other);
        }
        let fast_claim = match &target { Target::Claim(claim) => Some(*claim), _ => None };
        self.virtual_processor.palw_user_view_typed(|state, params, clock, _| {
            let declaration = self.config.params.palw_protected_planning_v3_at(clock.next_daa).map(|fence| fence.declaration);
            let mut doc = kaspa_consensus_core::palw_user_views_v1::palw_court_state_json_with_planning_v3(
                state, params, target, clock, declaration,
            )?;
            if let Some(claim) = fast_claim {
                // A corrupt native millisecond contract must not become a legacy view.
                if let Some(window) = state.fast_court_window(claim).ok()? {
                    doc["fastCourtWindow"] = serde_json::json!(window);
                }
            }
            if doc.get("winnerCourtContract").is_some() {
                let profile = &self.config.params;
                // These limits apply to new registrations at this point. An existing
                // Claim continues to use its signed contract and its reserved rate.
                let daa = clock.next_daa;
                doc["newRegistrationCapacity"] = serde_json::json!({
                    "evaluatedAtDaa": daa, "winnerRegistrationActive": profile.palw_ticket_qualified_panel_active_at(daa),
                    "serviceCapacityPerDaa": profile.palw_winner_service_capacity_at(daa),
                    "networkStockBytes": profile.palw_winner_material_stock_at(daa),
                    "postFinalPolicy": profile.palw_post_final_policy_at(daa),
                    "splitFilingPolicy": profile.palw_split_filing_policy_at(daa),
                });
            }
            Some(doc.to_string())
        })
    }

    fn palw_bond_detail_v1(
        &self,
        bond: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Result<Option<(u64, Option<String>)>, String> {
        self.virtual_processor.palw_user_view_v1_impl(|state, params, clock, _| {
            kaspa_consensus_core::palw_user_views_v1::palw_bond_detail_json_v1(state, params, &bond, clock).map(|doc| doc.to_string())
        })
    }

    fn palw_panel_da_disclosure_view_v1(&self, claim: kaspa_consensus_core::Hash64) -> Result<Option<(u64, Option<String>)>, String> {
        self.virtual_processor.palw_user_view_v1_impl(|state, _params, clock, _| {
            kaspa_consensus_core::palw_panel_da_disclosure_v1::palw_panel_da_disclosure_view_json_v1(state, &claim, clock)
                .map(|doc| doc.to_string())
        })
    }

    fn palw_memory_routing_outcome_v1(&self, block: BlockHash, claim: kaspa_consensus_core::Hash64) -> Result<Option<String>, String> {
        self.virtual_processor.palw_memory_routing_outcome_v1(block, claim)
    }

    fn palw_router_binding_v2(
        &self,
        class: kaspa_consensus_core::Hash64,
    ) -> Result<Option<(u64, bool, Option<(u64, Vec<u8>)>)>, String> {
        self.virtual_processor.palw_router_binding_v2_impl(class)
    }

    fn palw_staged_preclaim_quote_v1(
        &self,
        original: kaspa_consensus_core::palw_freeprompt_v3::PalwFreePromptCommitmentV3,
        header: kaspa_consensus_core::palw_public_binding_v1::PalwPublicExecutionBindingHeaderV1,
    ) -> Result<
        Option<(kaspa_consensus_core::BlockHash, u64, kaspa_consensus_core::palw_staged_preclaim_v1::PalwStagedPreclaimQuoteV1)>,
        String,
    > {
        self.virtual_processor.palw_staged_preclaim_quote_v1_impl(original, header)
    }

    fn palw_terminal_progress_v1(
        &self,
        key: kaspa_consensus_core::palw_terminal_carriage_v1::PalwTerminalKeyV1,
    ) -> Result<Option<kaspa_consensus_core::palw_terminal_carriage_v1::PalwTerminalProgressV1>, String> {
        self.virtual_processor.palw_terminal_progress_v1_impl(&key)
    }

    fn palw_legacy_answer_progress_v2(
        &self,
        key: kaspa_consensus_core::palw_legacy_answer_chunks_v2::PalwLegacyAnswerKeyV2,
    ) -> Result<Option<kaspa_consensus_core::palw_legacy_answer_chunks_v2::PalwLegacyAnswerProgressV2>, String> {
        self.virtual_processor.palw_legacy_answer_progress_v2_impl(&key)
    }

    fn palw_legacy_answer_history_v2(
        &self,
        block: kaspa_consensus_core::BlockHash,
        chunk: Box<kaspa_consensus_core::palw_legacy_answer_chunks_v2::PalwLegacyAnswerChunkV2>,
        maximum: u64,
    ) -> Result<Option<kaspa_consensus_core::palw_legacy_held_da_v2::PalwLegacyHeldAnswerCarriageV2>, String> {
        self.virtual_processor.palw_legacy_answer_history_v2_impl(block, &chunk, maximum)
    }

    fn palw_legacy_dispute_v1(
        &self,
        claim: kaspa_consensus_core::Hash64,
    ) -> Option<kaspa_consensus_core::palw_state_v2::PalwLegacyDisputeViewV1> {
        self.virtual_processor.palw_legacy_dispute_v1_impl(claim)
    }

    fn palw_fraud_filer_target_v1(
        &self,
        claim: kaspa_consensus_core::Hash64,
    ) -> Option<kaspa_consensus_core::palw_offence_attribution_v1::PalwOffenceTargetV1> {
        kaspa_consensus_core::palw_offence_attribution_v1::palw_offence_target_v1(self.palw_state_v2_tip()?.as_ref(), &claim)
    }

    fn palw_gdn_step_candidates_v1(
        &self,
        me: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        after: Option<(u64, kaspa_consensus_core::Hash64)>,
        limit: usize,
    ) -> Vec<kaspa_consensus_core::palw_state_v2::PalwGdnStepCandidateV1> {
        self.virtual_processor.palw_gdn_step_candidates_v1_impl(me, after, limit)
    }

    fn palw_gdn_step_candidate_v1(
        &self,
        me: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        claim: kaspa_consensus_core::Hash64,
    ) -> Option<kaspa_consensus_core::palw_state_v2::PalwGdnStepCandidateV1> {
        self.virtual_processor.palw_gdn_step_candidate_v1_impl(me, claim)
    }

    fn palw_gdn_court_limits_v2(
        &self,
        class_id: kaspa_consensus_core::Hash64,
    ) -> Option<kaspa_consensus_core::palw_gdn_court_v2::PalwGdnCourtLimitsV2> {
        self.virtual_processor.palw_gdn_court_limits_v2_impl(class_id)
    }

    fn palw_legacy_disputes_v1(
        &self,
        reserver: Option<kaspa_consensus_core::palw_state_v2::PalwBondKeyV2>,
        limit: usize,
    ) -> Vec<kaspa_consensus_core::Hash64> {
        self.virtual_processor.palw_legacy_disputes_v1_impl(reserver, limit)
    }

    fn palw_legacy_dispute_reservation_check_v1(
        &self,
        reservation: kaspa_consensus_core::palw_legacy_public_filer_v1::PalwDisputeReservationV1,
    ) -> Option<Result<u128, String>> {
        self.virtual_processor.palw_legacy_dispute_reservation_check_v1_impl(&reservation)
    }

    fn palw_fraud_filer_candidates_v1(
        &self,
        me: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Vec<kaspa_consensus_core::palw_state_v2::PalwFraudFilerCandidateV1> {
        self.virtual_processor.palw_fraud_filer_candidates_v1_impl(&me)
    }

    fn palw_fraud_filer_candidates_for_claims_v1(
        &self,
        me: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        claims: Vec<kaspa_consensus_core::Hash64>,
    ) -> Vec<kaspa_consensus_core::palw_state_v2::PalwFraudFilerCandidateV1> {
        self.virtual_processor.palw_fraud_filer_candidates_for_claims_v1_impl(&me, &claims)
    }

    fn palw_fraud_filer_status_v1(
        &self,
        bond: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Option<kaspa_consensus_core::palw_state_v2::PalwFraudFilerStatusV1> {
        self.virtual_processor.palw_fraud_filer_status_v1_impl(&bond)
    }

    fn palw_operator_da_candidates_v1(
        &self,
        operators: Vec<kaspa_consensus_core::palw_state_v2::PalwBondKeyV2>,
    ) -> Vec<kaspa_consensus_core::palw_operator_da_v1::PalwOperatorDaCandidateV1> {
        self.virtual_processor.palw_operator_da_candidates_v1_impl(&operators)
    }

    fn palw_operator_da_standing_v1(
        &self,
        bond: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Option<kaspa_consensus_core::palw_operator_da_v1::PalwOperatorDaStandingV1> {
        self.virtual_processor.palw_operator_da_standing_v1_impl(&bond)
    }

    fn palw_capacity_audit_candidates_v1(
        &self,
        me: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Vec<kaspa_consensus_core::palw_audit_door_v1::PalwAuditCandidateV1> {
        self.virtual_processor.palw_capacity_audit_candidates_v1_impl(&me)
    }

    fn palw_certification_duties_v1(
        &self,
        me: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        sink: BlockHash,
        daa: u64,
    ) -> Option<Vec<kaspa_consensus_core::palw_security_certification_v1::PalwCertificationDutyV1>> {
        self.virtual_processor.palw_certification_duties_v1_impl(&me, sink, daa)
    }

    fn fow1_certification_duties_v1(
        &self,
        me: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        sink: BlockHash,
    ) -> Option<Vec<kaspa_consensus_core::palw_security_certification_v1::Fow1CertificationDutyV1>> {
        self.virtual_processor.fow1_certification_duties_v1_impl(&me, sink)
    }

    fn palw_reporter_filing_read_v1(
        &self,
        offence_key: kaspa_consensus_core::Hash64,
        commitment: kaspa_consensus_core::Hash64,
        reporter: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        gated: Option<kaspa_consensus_core::palw_state_v2::PalwConsensusObjectV2>,
    ) -> Option<kaspa_consensus_core::palw_state_v2::PalwReporterFilingReadV1> {
        self.virtual_processor.palw_reporter_filing_read_v1_impl(offence_key, commitment, reporter, gated)
    }

    fn palw_da_step_leaf_demand_check_v1(
        &self,
        claim: kaspa_consensus_core::Hash64,
        accuser: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        leaf: u64,
    ) -> Option<kaspa_consensus_core::palw_producer_v2::PalwDaStepLeafDemandCheckV1> {
        self.virtual_processor.palw_da_step_leaf_demand_check_v1_impl(claim, accuser, leaf)
    }

    fn palw_object_rehearsal_v1(
        &self,
        object: &kaspa_consensus_core::palw_state_v2::PalwConsensusObjectV2,
    ) -> Option<kaspa_consensus_core::palw_producer_v2::PalwObjectRehearsalV1> {
        self.virtual_processor.palw_object_rehearsal_v1_impl(object)
    }

    fn palw_claim_deadlines_v1(&self, claims: Vec<kaspa_consensus_core::Hash64>) -> Vec<(kaspa_consensus_core::Hash64, Option<u64>)> {
        self.virtual_processor.palw_claim_deadlines_v1_impl(&claims)
    }

    fn palw_readiness_urgency_v1(
        &self,
        carriers: &[kaspa_consensus_core::palw_readiness_escalation_v1::PalwReadinessCarrierV1],
    ) -> Vec<Option<kaspa_consensus_core::palw_readiness_escalation_v1::PalwReadinessUrgencyV1>> {
        self.virtual_processor.palw_readiness_urgency_v1_impl(carriers)
    }

    fn native_carriage_snapshot_v22(&self) -> Option<kaspa_consensus_core::palw_native_carrier_index_v22::NativeCarriageSnapshotV22> {
        self.virtual_processor.native_carriage_snapshot_v22()
    }

    fn palw_h1_carrier_refusals_v1(&self, txs: &[Arc<Transaction>]) -> Vec<Option<String>> {
        self.virtual_processor.palw_h1_carrier_refusals_v1_impl(txs)
    }

    fn palw_market_carrier_refusals_v1(&self, txs: &[Arc<Transaction>]) -> Vec<Option<String>> {
        self.virtual_processor.palw_market_carrier_refusals_v1_impl(txs)
    }

    fn palw_claim_readers_v2(&self, claim: kaspa_consensus_core::Hash64) -> Vec<kaspa_consensus_core::palw_state_v2::PalwBondKeyV2> {
        self.virtual_processor.palw_claim_readers_v2_impl(claim)
    }

    fn palw_false_valid_filing_check_v1(
        &self,
        object: kaspa_consensus_core::palw_state_v2::PalwConsensusObjectV2,
    ) -> Option<kaspa_consensus_core::palw_false_valid_filing_v1::PalwFalseValidFilingCheckV1> {
        self.virtual_processor.palw_false_valid_filing_check_v1_impl(&object)
    }

    fn palw_false_valid_relied_receipts_v1(
        &self,
        receipts: Vec<kaspa_consensus_core::palw_offence_attribution_v1::PalwFalseValidReceiptV1>,
    ) -> Option<Vec<bool>> {
        self.virtual_processor.palw_false_valid_relied_receipts_v1_impl(&receipts)
    }

    fn palw_receipt_pool_facts_v1(
        &self,
        claims: Vec<kaspa_consensus_core::Hash64>,
        bonds: Vec<kaspa_consensus_core::palw_state_v2::PalwBondKeyV2>,
    ) -> Option<kaspa_consensus_core::palw_panel_v2::PalwReceiptPoolFactsV1> {
        self.virtual_processor.palw_receipt_pool_facts_v1_impl(&claims, &bonds)
    }

    fn palw_claim_roots_v2(
        &self,
        claim: kaspa_consensus_core::Hash64,
    ) -> Option<(kaspa_consensus_core::Hash64, kaspa_consensus_core::Hash64, u64)> {
        self.virtual_processor.palw_claim_roots_v2_impl(claim)
    }

    fn palw_protected_original_readback_v1(
        &self,
        claim: kaspa_consensus_core::Hash64,
    ) -> Result<Option<kaspa_consensus_core::palw_protected_original_readback_v1::ProtectedOriginalReadbackV1>, String> {
        self.virtual_processor.palw_protected_original_readback_v1_impl(claim)
    }

    fn palw_protected_full_replay_deadline_v1(&self, claim: kaspa_consensus_core::Hash64) -> Option<u64> {
        self.virtual_processor.palw_protected_full_replay_deadline_v1_impl(claim)
    }

    fn palw_protected_full_replay_digest_v1(
        &self,
        expected: kaspa_consensus_core::palw_protected_original_readback_v1::ProtectedReplayBindingV1,
        bond: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        key: &[u8],
    ) -> Option<[u8; 64]> {
        self.virtual_processor.palw_protected_full_replay_digest_v1_impl(expected, bond, key)
    }

    fn palw_protected_full_replay_payload_v1(
        &self,
        expected: kaspa_consensus_core::palw_protected_original_readback_v1::ProtectedReplayBindingV1,
        bond: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        key: &[u8],
        signature: &[u8],
    ) -> Option<Vec<u8>> {
        self.virtual_processor.palw_protected_full_replay_payload_v1_impl(expected, bond, key, signature)
    }

    fn palw_tir_shard_plans_v1(
        &self,
    ) -> Vec<(kaspa_consensus_core::Hash64, kaspa_consensus_core::palw_tir_shard_v1::PalwTirShardPlanV1)> {
        self.virtual_processor.palw_tir_shard_plans_v1_impl()
    }

    fn palw_bond_payout_payload_v2(
        &self,
        bond: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Option<kaspa_consensus_core::Hash64> {
        self.virtual_processor.palw_bond_payout_payload_v2_impl(&bond)
    }

    fn palw_checked_bond_payout_v2(
        &self,
        parent: BlockHash,
        bond: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> ConsensusResult<Option<kaspa_consensus_core::Hash64>> {
        self.virtual_processor.palw_checked_bond_payout_v2_impl(Some(parent), &bond)
    }

    fn palw_bond_of_pubkey_v2(
        &self,
        pubkey: &[u8],
    ) -> Option<(kaspa_consensus_core::palw_state_v2::PalwBondKeyV2, kaspa_consensus_core::palw_state_v2::PalwBondStatusV2)> {
        self.virtual_processor.palw_bond_of_pubkey_v2_impl(pubkey)
    }

    fn palw_claim_rows_v1(
        &self,
        bond: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        role: kaspa_consensus_core::palw_producer_v2::PalwClaimRoleV1,
        include_terminal: bool,
        limit: usize,
    ) -> Option<kaspa_consensus_core::palw_producer_v2::PalwBondClaimsV1> {
        self.virtual_processor.palw_claim_rows_v1_impl(bond, role, include_terminal, limit, false)
    }

    fn palw_claim_rows_with_vesting_v1(
        &self,
        bond: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        role: kaspa_consensus_core::palw_producer_v2::PalwClaimRoleV1,
        include_terminal: bool,
        limit: usize,
    ) -> Option<kaspa_consensus_core::palw_producer_v2::PalwBondClaimsV1> {
        self.virtual_processor.palw_claim_rows_v1_impl(bond, role, include_terminal, limit, true)
    }

    fn palw_vesting_v1(
        &self,
        query: kaspa_consensus_core::palw_vesting_read_v1::PalwVestingQueryV1,
        limit: usize,
        after: Option<(u64, kaspa_consensus_core::Hash64)>,
    ) -> Option<kaspa_consensus_core::palw_vesting_read_v1::PalwVestingReadV1> {
        self.virtual_processor.palw_vesting_v1_impl(query, limit, after)
    }

    fn palw_reward_vesting_v2(
        &self,
        query: kaspa_consensus_core::palw_vesting_read_v1::PalwVestingQueryV1,
        limit: usize,
        after: Option<(u64, kaspa_consensus_core::Hash64)>,
        exec_after: Option<kaspa_consensus_core::palw_reward_vesting_read_v2::PalwExecRewardCursorV2>,
    ) -> Option<kaspa_consensus_core::palw_reward_vesting_read_v2::PalwRewardVestingReadV2> {
        self.virtual_processor.palw_reward_vesting_v2_impl(query, limit, after, exec_after)
    }

    fn palw_capacity_shadow_v1(
        &self,
        options: kaspa_consensus_core::palw_capacity_shadow_v1::PalwCapacityShadowOptionsV1,
    ) -> Option<kaspa_consensus_core::palw_capacity_shadow_v1::PalwCapacityShadowV1> {
        self.virtual_processor.palw_capacity_shadow_v1_impl(options)
    }

    fn palw_panel_v3_observation_v1(
        &self,
        ids: Vec<kaspa_hashes::Hash64>,
        limit: usize,
    ) -> Option<kaspa_consensus_core::palw_permissionless_panel_v1::PanelV3ObservationV1> {
        self.virtual_processor.palw_panel_v3_observation_v1_impl(ids, limit)
    }

    fn palw_exec_v2_observation_v1(
        &self,
        roots: Vec<kaspa_hashes::Hash64>,
        block: Option<BlockHash>,
    ) -> Option<kaspa_consensus_core::palw_exec_v2_verify::PalwExecV2ObservationV1> {
        self.virtual_processor.palw_exec_v2_observation_v1_impl(roots, block)
    }

    fn palw_exec_v2_slice_statement_v1(
        &self,
        root: kaspa_hashes::Hash64,
        index: u32,
        claim: kaspa_hashes::Hash64,
        bond: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Result<kaspa_consensus_core::palw_exec_v2::PalwWorkSliceV1, String> {
        self.virtual_processor.palw_exec_v2_slice_statement_v1_impl(root, index, claim, bond)
    }

    fn palw_exec_v2_slice_relayable_v1(&self, slice: &kaspa_consensus_core::palw_exec_v2::PalwWorkSliceV1) -> bool {
        self.virtual_processor.palw_exec_v2_slice_relayable_v1_impl(slice)
    }

    fn palw_exec_v2_anchored_v1(&self, block: BlockHash) -> bool {
        self.virtual_processor.palw_exec_v2_anchored_v1_impl(block)
    }

    fn palw_v2_class_table(&self) -> Vec<kaspa_consensus_core::palw_state_v2::PalwClassRowV2> {
        self.virtual_processor.palw_v2_class_table_impl()
    }

    fn palw_class_census_v1(&self) -> Option<kaspa_consensus_core::palw_economic_compute_v1::PalwClassCensusReadV1> {
        self.virtual_processor.palw_class_census_v1_impl()
    }

    fn palw_claim_ledger_observations_v1(
        &self,
    ) -> Option<Vec<kaspa_consensus_core::palw_economics_ledger_v1::PalwClaimLedgerObservationV1>> {
        self.virtual_processor.palw_claim_ledger_observations_v1_impl()
    }

    fn palw_model_registry_v1(&self) -> Option<kaspa_consensus_core::palw_model_registry_v1::PalwModelRegistryReadV1> {
        self.virtual_processor.palw_model_registry_v1_impl()
    }

    fn palw_activation_pool_v1(
        &self,
        class_id: kaspa_hashes::Hash64,
    ) -> Option<kaspa_consensus_core::palw_activation_pool_v1::PalwActivationPoolReadV1> {
        self.virtual_processor.palw_activation_pool_v1_impl(class_id)
    }

    fn palw_panel_network_view_v1(&self) -> Option<kaspa_consensus_core::palw_panel_view_v1::PalwPanelNetworkViewV1> {
        self.virtual_processor.palw_panel_network_view_v1_impl()
    }

    fn palw_certified_families_v1(
        &self,
    ) -> Vec<(
        kaspa_consensus_core::palw_state_v2::PalwCertifiedLaneV1,
        kaspa_hashes::Hash64,
        kaspa_consensus_core::palw_state_v2::PalwCertifiedFamilyStateV2,
    )> {
        self.virtual_processor.palw_certified_families_v1_impl()
    }

    fn palw_v2_registration_terms(&self) -> Option<kaspa_consensus_core::palw_state_v2::PalwRegistrationTermsV2> {
        self.virtual_processor.palw_v2_registration_terms_impl()
    }

    fn palw_registered_class_carriage_v1(
        &self,
        class_id: kaspa_hashes::Hash64,
    ) -> Option<(kaspa_consensus_core::palw_step::PalwShapeProfileV3, kaspa_consensus_core::palw_v2::PalwJobContextV2)> {
        self.virtual_processor.palw_registered_class_carriage_v1_impl(class_id)
    }

    fn palw_tir_class_record_v1(
        &self,
        class_id: kaspa_hashes::Hash64,
    ) -> Option<kaspa_consensus_core::palw_tir_admission_v1::PalwTirClassRecordV1> {
        self.palw_state_v2_tip()?.tir_class_v1(&class_id).cloned()
    }

    fn palw_kernel_route_v1(&self) -> Option<kaspa_consensus_core::palw_kernel_route_v1::PalwKernelRouteStateV1> {
        self.palw_state_v2_tip()?.kernel_route().cloned()
    }

    fn palw_fp_accounting_winning_carrier_v1(
        &self,
        claim: kaspa_hashes::Hash64,
    ) -> Result<Option<kaspa_hashes::Hash64>, kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1<&'static str>> {
        use kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1 as E;
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return Err(E::Decode("accounting winning carrier requires ConsensusV2"));
        };
        let (_, state) = palw_fp_accounting_reader_result_v1(self.virtual_processor.palw_v2_reader_state(&bundle.state))?;
        // A materialized legacy state may legitimately have no route. Only
        // allocate a lookup key once that successful absence case is excluded.
        let Some(route) = state.kernel_route() else { return Ok(None) };
        // Pre-admit the one fixed-width owned key, keep its lease through row
        // decode, and perform a scoped O(log N) lookup without cloning the route.
        let _key_lease = kaspa_consensus_core::palw_native_resource_v1::reserve_native_requests_v1(64).map_err(E::Resource)?;
        let key = claim.as_byte_slice().to_vec();
        let bytes = route
            .aux
            .get(&(kaspa_consensus_core::palw_fp_answer_accounting_v1::PALW_FP_WINNING_CARRIER_TABLE_V1, key))
            .map(Vec::as_slice);
        palw_fp_accounting_winner_bytes_v1(bytes)
    }

    fn palw_onboarding_v1(
        &self,
        class_id: kaspa_hashes::Hash64,
    ) -> Option<kaspa_consensus_core::palw_onboarding_v1::OnboardingReadV1> {
        self.palw_state_v2_tip()?.onboarding_read_v1(&class_id, self.get_virtual_daa_score())
    }

    fn palw_conformance_evidence_v1(
        &self,
        class_id: kaspa_hashes::Hash64,
    ) -> Option<kaspa_consensus_core::palw_onboarding_v1::ConformanceEvidenceReadV1> {
        self.palw_state_v2_tip()?.conformance_evidence_read_v1(&class_id, self.get_virtual_daa_score())
    }

    fn palw_adopt_class_carriage_v1(&self, class_id: kaspa_hashes::Hash64, carriage: &[u8]) -> Result<(), String> {
        self.virtual_processor.palw_adopt_class_carriage_v1_impl(class_id, carriage)
    }

    fn palw_improvement_open_epochs_v1(&self) -> Vec<kaspa_consensus_core::palw_improve_state_v1::PalwImprovementEpochViewV1> {
        self.palw_state_v2_tip().map(|state| state.improvement_open_epoch_views_v1()).unwrap_or_default()
    }

    fn palw_improvement_eval_views_v1(&self) -> Vec<kaspa_consensus_core::palw_improve_node_v1::PalwImprovementEvalViewV1> {
        self.palw_state_v2_tip().map(|state| state.improvement_eval_views_v1()).unwrap_or_default()
    }

    fn palw_improvement_status_v1(&self) -> kaspa_consensus_core::palw_improve_node_v1::PalwImprovementStatusV1 {
        self.palw_state_v2_tip().map(|state| state.improvement_status_v1()).unwrap_or_default()
    }

    fn palw_class_carriages_for_sync_v1(&self) -> Vec<(kaspa_hashes::Hash64, Vec<u8>)> {
        self.virtual_processor.palw_class_carriages_for_sync_v1_impl()
    }

    fn palw_native_snapshot_inventory_v1(
        &self,
        point: BlockHash,
    ) -> Result<
        kaspa_consensus_core::palw_native_resource_v1::NativeSnapshotInventoryV1,
        kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1,
    > {
        self.virtual_processor.palw_native_snapshot_inventory_v1_impl(point)
    }

    fn palw_native_snapshot_resource_bound_v1(
        &self,
        point: BlockHash,
    ) -> Option<kaspa_consensus_core::palw_native_resource_v1::NativeSnapshotResourceBoundV1> {
        self.virtual_processor.palw_native_snapshot_inventory_v1_impl(point).ok()?.physical_bound_v1().ok()
    }

    fn pruning_point_palw_state_shared_v1(
        &self,
        point: BlockHash,
    ) -> Option<std::sync::Arc<kaspa_consensus_core::palw_native_resource_v1::NativeStateCarriageV1>> {
        self.virtual_processor.pruning_point_palw_state_shared_v1_impl(point)
    }

    fn try_pruning_point_palw_state_shared_v1(
        &self,
        point: BlockHash,
    ) -> Result<
        Option<std::sync::Arc<kaspa_consensus_core::palw_native_resource_v1::NativeStateCarriageV1>>,
        kaspa_consensus_core::errors::pruning::PruningSnapshotReadErrorV1,
    > {
        self.virtual_processor.try_pruning_point_palw_state_shared_v1_impl(point)
    }

    fn palw_class_carriages_for_snapshot_v1(
        &self,
        snapshot: &kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2,
        complete: bool,
    ) -> Result<Vec<(kaspa_hashes::Hash64, Vec<u8>)>, String> {
        self.virtual_processor.palw_class_carriages_for_snapshot_v1_impl(snapshot, complete)
    }

    fn palw_rooted_family_table_v1(
        &self,
        claim: kaspa_hashes::Hash64,
    ) -> Result<
        Option<
            kaspa_consensus_core::palw_native_resource_v1::NativeRetainedV1<
                kaspa_consensus_core::palw_court_rooted_semantic_v1::RootedSemanticTableV1,
            >,
        >,
        kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1<String>,
    > {
        self.virtual_processor.palw_rooted_family_table_v1_impl(claim)
    }

    fn palw_rooted_tokenizer_raw_v1(
        &self,
        claim: kaspa_hashes::Hash64,
    ) -> Result<
        Option<kaspa_consensus_core::palw_native_resource_v1::NativeRetainedV1<Vec<u8>>>,
        kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1<String>,
    > {
        self.virtual_processor.palw_rooted_tokenizer_raw_v1_impl(claim)
    }

    fn write_pruning_point_palw_row_generation_v1(
        &self,
        point: BlockHash,
        suffix: &mut dyn std::io::Read,
        suffix_len: u64,
        writer: &mut dyn std::io::Write,
    ) -> std::io::Result<Option<u64>> {
        self.virtual_processor.write_pruning_point_palw_row_generation_v1_impl(point, suffix, suffix_len, writer)
    }

    fn pruning_point_palw_row_witness_root_v1(&self, point: BlockHash) -> Option<kaspa_hashes::Hash64> {
        self.virtual_processor.pruning_point_palw_row_witness_root_v1_impl(point)
    }

    fn palw_validate_row_stream_snapshot_v1(
        &self,
        point: BlockHash,
        snapshot: &kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2,
        inventory: &kaspa_consensus_core::palw_row_stream_v1::PalwRowInventoryV1,
    ) -> Result<(), kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1<String>> {
        self.virtual_processor.palw_validate_row_stream_snapshot_v1_impl(point, snapshot, inventory)
    }

    fn palw_class_carriages_for_snapshot_bounded_v1(
        &self,
        snapshot: &kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2,
        complete: bool,
        max_declaration_bytes: u64,
    ) -> Result<Vec<(kaspa_hashes::Hash64, Vec<u8>)>, String> {
        self.virtual_processor.palw_class_carriages_for_snapshot_bounded_v1_impl(snapshot, complete, max_declaration_bytes)
    }

    fn palw_validate_snapshot_declarations_v1(
        &self,
        snapshot: &kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2,
        declarations: &[(kaspa_hashes::Hash64, Vec<u8>)],
        complete: bool,
    ) -> Result<(), String> {
        self.virtual_processor.palw_validate_snapshot_declarations_v1_impl(snapshot, declarations, complete)
    }

    fn palw_v2_pending_vertex_equivocations_v1(&self) -> Vec<kaspa_consensus_core::palw_vertex_v1::PalwVertexEquivocationV1> {
        self.virtual_processor.palw_v2_pending_vertex_equivocations_impl()
    }

    fn palw_v2_vertex_status_v1(
        &self,
        seat: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
        from_round: u64,
    ) -> kaspa_consensus_core::palw_vertex_v1::PalwVertexStatusV1 {
        let state_params = match &self.config.params.palw_consensus_mode {
            kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) => &bundle.state,
            _ => return Default::default(),
        };
        self.palw_state_v2_tip().map(|state| state.vertex_status_v1(state_params, &seat, from_round)).unwrap_or_default()
    }

    fn palw_v2_mesh_status_v1(
        &self,
        seat: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> kaspa_consensus_core::palw_mesh_v1::PalwMeshStatusV1 {
        let state_params = match &self.config.params.palw_consensus_mode {
            kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) => &bundle.state,
            _ => return Default::default(),
        };
        self.palw_state_v2_tip().map(|state| state.mesh_status_v1(state_params, &seat)).unwrap_or_default()
    }

    fn palw_v2_mesh_audit_duties_v1(
        &self,
        seat: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2,
    ) -> Vec<kaspa_consensus_core::palw_mesh_v1::PalwMeshAuditDutyV1> {
        let daa = self.get_virtual_daa_score();
        self.palw_state_v2_tip().map(|state| state.mesh_audit_duties_v1(&seat, daa)).unwrap_or_default()
    }

    fn palw_v2_mesh_audit_window_v1(&self, claim: kaspa_hashes::Hash64) -> Option<(u64, u64)> {
        self.palw_state_v2_tip().and_then(|state| state.mesh_audit_window_v1(&claim))
    }

    fn palw_disputable_claims_v2(
        &self,
        mine: Vec<kaspa_consensus_core::palw_state_v2::PalwBondKeyV2>,
    ) -> Vec<kaspa_consensus_core::palw_producer_v2::PalwDisputableClaimV2> {
        self.virtual_processor.palw_disputable_claims_v2_impl(&mine)
    }

    fn palw_court_close_verdict_v2(
        &self,
        session_id: &kaspa_consensus_core::Hash64,
        proof: &kaspa_consensus_core::palw_court_v2::PalwCourtVerdictProofV2,
    ) -> Option<kaspa_consensus_core::palw_state_v2::PalwCourtVerdictV2> {
        self.virtual_processor.palw_court_close_verdict_v2_impl(session_id, proof)
    }

    fn palw_v2_receipt_quorum_assemble(
        &self,
        claim: kaspa_hashes::Hash64,
        candidates: Vec<kaspa_consensus_core::palw_panel_v2::PalwSeatReceiptV2>,
    ) -> Option<kaspa_consensus_core::palw_state_v2::PalwConsensusObjectV2> {
        self.virtual_processor.palw_v2_receipt_quorum_assemble_impl(claim, &candidates)
    }

    fn palw_v2_receipt_coverage_assemble(
        &self,
        claim: kaspa_hashes::Hash64,
        candidates: Vec<kaspa_consensus_core::palw_panel_v2::PalwSeatReceiptV3>,
    ) -> Option<kaspa_consensus_core::palw_state_v2::PalwConsensusObjectV2> {
        self.virtual_processor.palw_v2_receipt_coverage_assemble_impl(claim, &candidates)
    }

    fn palw_v2_batch_licence_assemble(
        &self,
        windows: Vec<kaspa_consensus_core::palw_batch_licence_v1::PalwSeatWindowV1>,
        due: Vec<kaspa_hashes::Hash64>,
        max_bytes: usize,
    ) -> Option<kaspa_consensus_core::palw_state_v2::PalwConsensusObjectV2> {
        self.virtual_processor.palw_v2_batch_licence_assemble_impl(&windows, &due, max_bytes)
    }

    fn palw_v2_tir_shard_part_assemble(
        &self,
        claim: kaspa_hashes::Hash64,
        candidates: Vec<kaspa_consensus_core::palw_tir_shard_v1::PalwSeatReceiptV4>,
    ) -> Option<kaspa_consensus_core::palw_state_v2::PalwConsensusObjectV2> {
        self.virtual_processor.palw_v2_tir_shard_part_assemble_impl(claim, &candidates)
    }

    fn palw_v2_optimistic_assemble(
        &self,
        claim: kaspa_hashes::Hash64,
        candidates: Vec<kaspa_consensus_core::palw_panel_v2::PalwSeatReceiptV3>,
    ) -> Option<kaspa_consensus_core::palw_state_v2::PalwConsensusObjectV2> {
        self.virtual_processor.palw_v2_optimistic_assemble_impl(claim, &candidates)
    }

    fn palw_v2_supplementary_receipt_assemble(
        &self,
        claim: kaspa_hashes::Hash64,
        mine: Vec<kaspa_consensus_core::palw_panel_v2::PalwSeatReceiptV2>,
    ) -> Option<kaspa_consensus_core::palw_state_v2::PalwConsensusObjectV2> {
        self.virtual_processor.palw_v2_supplementary_receipt_assemble_impl(claim, &mine)
    }

    fn palw_v2_supplementary_assemble(
        &self,
        claim: kaspa_hashes::Hash64,
        v3_candidates: Vec<kaspa_consensus_core::palw_panel_v2::PalwSeatReceiptV3>,
        v2_candidates: Vec<kaspa_consensus_core::palw_panel_v2::PalwSeatReceiptV2>,
    ) -> Option<kaspa_consensus_core::palw_state_v2::PalwSupplementaryOfferV1> {
        self.virtual_processor.palw_v2_supplementary_assemble_impl(claim, &v3_candidates, &v2_candidates)
    }

    fn import_pruning_point_palw_state(
        &self,
        pruning_point: BlockHash,
        carriage: kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2,
    ) -> PruningImportResult<()> {
        self.virtual_processor
            .with_pruning_import_session(None, |_| self.virtual_processor.import_pruning_point_palw_state(pruning_point, carriage))
    }

    fn pruning_point_palw_state(&self, pruning_point: BlockHash) -> Option<kaspa_consensus_core::palw_state_v2::PalwStateCarriageV2> {
        self.virtual_processor.pruning_point_palw_state(pruning_point)
    }

    fn palw_state_proof_v1(
        &self,
        block: BlockHash,
        collection: &[u8],
    ) -> Result<(kaspa_consensus_core::header::Header, kaspa_consensus_core::palw_state_proof_v1::PalwFactProofV1), String> {
        self.virtual_processor.palw_state_proof_v1_impl(block, collection)
    }

    fn palw_native_execution_audit_v32(
        &self,
        block: BlockHash,
        job: [u8; 64],
    ) -> Result<
        (kaspa_consensus_core::header::Header, kaspa_consensus_core::palw_native_audit_v27::CheckedNativeExecutionAuditViewV27),
        String,
    > {
        self.virtual_processor.palw_native_execution_audit_v32(block, job)
    }

    fn palw_native_coinbase_proof_v33(
        &self,
        block: BlockHash,
    ) -> Result<(kaspa_consensus_core::header::Header, kaspa_consensus_core::palw_native_redemption_v33::NativeCoinbaseProofV33), String>
    {
        self.virtual_processor.palw_native_coinbase_proof_v33(block)
    }

    fn palw_fork_choice_openings_v1(
        &self,
        blocks: &[BlockHash],
    ) -> Result<kaspa_consensus_core::palw_fork_choice_commitment_v1::PalwForkChoiceServedV1, String> {
        let sink = self.get_sink();
        let mut tips = self.get_tips();
        tips.sort();
        self.virtual_processor.palw_fork_choice_openings_v1_impl(blocks, sink, tips, &Default::default())
    }

    fn palw_fork_choice_openings_v2(
        &self,
        blocks: &[BlockHash],
        extras: &kaspa_consensus_core::palw_fork_choice_commitment_v1::PalwForkChoiceExtrasRequestV2,
    ) -> Result<kaspa_consensus_core::palw_fork_choice_commitment_v1::PalwForkChoiceServedV1, String> {
        let sink = self.get_sink();
        let mut tips = self.get_tips();
        tips.sort();
        self.virtual_processor.palw_fork_choice_openings_v1_impl(blocks, sink, tips, extras)
    }

    fn import_pruning_point_overlay_snapshot(
        &self,
        pruning_point: BlockHash,
        snapshot: kaspa_consensus_core::dns_finality::OverlaySnapshot,
    ) -> PruningImportResult<()> {
        self.virtual_processor.with_pruning_import_session(None, |_| {
            self.virtual_processor.import_pruning_point_overlay_snapshot(pruning_point, snapshot)
        })
    }

    fn validate_pruning_points(&self, syncer_virtual_selected_parent: BlockHash) -> ConsensusResult<()> {
        let hst = self.storage.headers_selected_tip_store.read().get().unwrap().hash;
        let (synced_pruning_point, synced_pp_index) = self.pruning_point_store.read().pruning_point_and_index().unwrap();
        if !self.services.pruning_point_manager.is_valid_pruning_point(synced_pruning_point, hst) {
            return Err(ConsensusError::General("pruning point does not coincide with the synced header selected tip"));
        }
        if !self.services.pruning_point_manager.is_valid_pruning_point(synced_pruning_point, syncer_virtual_selected_parent) {
            return Err(ConsensusError::General("pruning point does not coincide with the syncer's sink (virtual selected parent)"));
        }
        self.services
            .pruning_point_manager
            .are_pruning_points_in_valid_chain(synced_pruning_point, synced_pp_index, syncer_virtual_selected_parent)
            .map_err(|e| ConsensusError::GeneralOwned(format!("past pruning points do not form a valid chain: {}", e)))
    }

    fn pruning_proof_chain_contains_checkpoint(
        &self,
        point: BlockHash,
        checkpoint: BlockHash,
        daa_score: u64,
    ) -> PruningImportResult<bool> {
        let _guard = self.pruning_lock.blocking_read();
        self.services.pruning_proof_manager.chain_contains_checkpoint(point, checkpoint, daa_score)
    }

    fn chain_ancestor_slice_v1(
        &self, low: BlockHash, high: BlockHash, expected: Option<kaspa_consensus_core::api::ChainHistoryScopeV1>,
    ) -> ConsensusResult<kaspa_consensus_core::api::ChainAncestorSliceV1> {
        let _guard = self.pruning_lock.blocking_read();
        self.validate_block_exists(low)?;
        self.validate_block_exists(high)?;
        self.virtual_processor.p2p_chain_ancestor_slice_v1(low, high, expected)
            .map_err(VirtualStateProcessor::history_read_error_v1)
    }

    fn is_chain_ancestor_of(&self, low: BlockHash, high: BlockHash) -> ConsensusResult<bool> {
        let _guard = self.pruning_lock.blocking_read();
        self.validate_block_exists(low)?;
        self.validate_block_exists(high)?;
        self.virtual_processor.gc2_is_chain_ancestor_checked_v1(low, high)
            .map_err(VirtualStateProcessor::history_read_error_v1)
    }

    // max_blocks has to be greater than the merge set size limit
    fn get_hashes_between(&self, low: BlockHash, high: BlockHash, max_blocks: usize) -> ConsensusResult<(Vec<BlockHash>, BlockHash)> {
        let _guard = self.pruning_lock.blocking_read();
        assert!(max_blocks as u64 > self.services.sync_manager.mergeset_capacity_for(high));
        self.validate_block_exists(low)?;
        self.validate_block_exists(high)?;

        Ok(self.services.sync_manager.antipast_hashes_between(low, high, Some(max_blocks)))
    }

    fn get_header(&self, hash: BlockHash) -> ConsensusResult<Arc<Header>> {
        self.headers_store
            .get_header(hash)
            .optional()
            .map_err(reader_store_io_error).map_err(VirtualStateProcessor::history_read_error_v1)?
            .ok_or(ConsensusError::HeaderNotFound(hash))
    }

    fn get_header_download_hint(&self) -> BlockHash {
        self.headers_selected_tip_store.read().get().unwrap().hash
    }

    /// Unit D, site 2: the order of this consensus's own virtual sink — the chain it would
    /// actually keep, not the chain it happened to download.
    ///
    /// **Except where there is no virtual sink at all**, which is every STAGING consensus and
    /// therefore every headers-proof IBD. Staging is built `skip_adding_genesis`, so `get_sink()`
    /// answers the all-zero hash and this returned `None` — which
    /// `validate_staging_palw_order` turns into a hard `ProtocolError`, refusing the sync against
    /// every peer forever. `palw_weighing_point_v2` supplies the answer that IS available there:
    /// the pruning point whose PALW carriage the flow imported and root-verified one line earlier.
    fn get_palw_candidate_order_v2(&self) -> Option<kaspa_consensus_core::palw_fork_choice::PalwCandidateOrderV1> {
        self.get_palw_candidate_order_v2_checked().ok().flatten()
    }

    fn get_palw_candidate_order_v2_checked(
        &self,
    ) -> Result<
        Option<kaspa_consensus_core::palw_fork_choice::PalwCandidateOrderV1>,
        kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1,
    > {
        let Some(point) = self.virtual_processor.palw_weighing_point_v2_checked(self.get_sink())? else { return Ok(None) };
        self.virtual_processor.palw_candidate_order_v2_checked(point)
    }

    /// Same authenticated weighing point for the IBD exclusive-claim comparison.
    fn get_palw_rule_e_weighing_v1(&self) -> Option<kaspa_consensus_core::palw_fork_choice_rule_e_v1::PalwRuleEWeighingV1> {
        self.get_palw_rule_e_weighing_v1_checked().ok().flatten()
    }

    fn get_palw_rule_e_weighing_v1_checked(
        &self,
    ) -> Result<
        Option<kaspa_consensus_core::palw_fork_choice_rule_e_v1::PalwRuleEWeighingV1>,
        kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1,
    > {
        let Some(point) = self.virtual_processor.palw_weighing_point_v2_checked(self.get_sink())? else { return Ok(None) };
        let Some(state) = self.virtual_processor.palw_candidate_state_for_selection_v2(point)? else { return Ok(None) };
        let Ok(daa_score) = self.headers_store.get_daa_score(point) else { return Ok(None) };
        Ok(Some(kaspa_consensus_core::palw_fork_choice_rule_e_v1::PalwRuleEWeighingV1 { state, block: point, daa_score }))
    }

    fn get_antipast_from_pov(
        &self,
        hash: BlockHash,
        context: BlockHash,
        max_traversal_allowed: Option<u64>,
    ) -> ConsensusResult<Vec<BlockHash>> {
        let _guard = self.pruning_lock.blocking_read();
        self.validate_block_exists(hash)?;
        self.validate_block_exists(context)?;
        Ok(self.services.dag_traversal_manager.antipast(hash, std::iter::once(context), max_traversal_allowed)?)
    }

    fn get_anticone(&self, hash: BlockHash) -> ConsensusResult<Vec<BlockHash>> {
        let _guard = self.pruning_lock.blocking_read();
        self.validate_block_exists(hash)?;
        let virtual_state = self.lkg_virtual_state.load();
        Ok(self.services.dag_traversal_manager.anticone(hash, virtual_state.parents.iter().copied(), None)?)
    }

    fn get_pruning_point_proof(&self) -> Arc<PruningPointProof> {
        // PRUNE SAFETY: proof is cached before the prune op begins and the
        // pruning point cannot move during the prune so the cache remains valid
        self.services.pruning_proof_manager.get_pruning_point_proof()
    }

    fn try_get_pruning_point_proof(&self) -> PruningImportResult<Arc<PruningPointProof>> {
        self.services.pruning_proof_manager.try_get_pruning_point_proof()
    }

    fn create_virtual_selected_chain_block_locator(
        &self,
        low: Option<BlockHash>,
        high: Option<BlockHash>,
    ) -> ConsensusResult<Vec<BlockHash>> {
        let _guard = self.pruning_lock.blocking_read();
        if let Some(low) = low {
            self.validate_block_exists(low)?;
        }

        if let Some(high) = high {
            self.validate_block_exists(high)?;
        }

        Ok(self.services.sync_manager.create_virtual_selected_chain_block_locator(low, high)?)
    }

    fn pruning_point_headers(&self) -> Vec<Arc<Header>> {
        // PRUNE SAFETY: index is monotonic and past pruning point headers are expected permanently
        let (pruning_point, pruning_index) = self.pruning_point_store.read().pruning_point_and_index().unwrap();
        (0..pruning_index)
            .map(|index| self.past_pruning_points_store.get(index).unwrap())
            .chain(once(pruning_point))
            .map(|hash| self.headers_store.get_header(hash).unwrap())
            .collect_vec()
    }

    fn get_pruning_point_anticone_and_trusted_data(&self) -> ConsensusResult<Arc<PruningPointTrustedData>> {
        // PRUNE SAFETY: anticone and trusted data are cached before the prune op begins and the
        // pruning point cannot move during the prune so the cache remains valid
        self.services.pruning_proof_manager.get_pruning_point_anticone_and_trusted_data()
    }

    fn get_block(&self, hash: BlockHash) -> ConsensusResult<Block> {
        let unavailable = |error| VirtualStateProcessor::history_read_error_v1(reader_store_io_error(error));
        if match self.statuses_store.read().get(hash).optional().map_err(unavailable)? {
            Some(status) => !status.has_block_body(),
            None => true,
        } {
            return Err(ConsensusError::BlockNotFound(hash));
        }

        Ok(Block {
            header: self.headers_store.get_header(hash).optional().map_err(unavailable)?.ok_or(ConsensusError::BlockNotFound(hash))?,
            transactions: self.block_transactions_store.get(hash).optional().map_err(unavailable)?.ok_or(ConsensusError::BlockNotFound(hash))?,
            // kaspa-pq EVM Lane v0.4 (§3.1): the block's own payload (absent
            // store row = the empty payload) — getBlock RPC and the IBD
            // full-block server must serve the bytes `evm_payload_hash`
            // commits to, or a served v2 block fails the receiver's body rule.
            evm_payload: Arc::new(self.get_block_evm_payload(hash)?),
        })
    }

    fn get_block_transactions(
        &self,
        hash: BlockHash,
        indices: Option<Vec<TransactionIndexType>>,
    ) -> ConsensusResult<Vec<Transaction>> {
        let transactions = self.block_transactions_store.get(hash).optional().map_err(reader_store_io_error).map_err(VirtualStateProcessor::history_read_error_v1)?.ok_or(ConsensusError::BlockNotFound(hash))?;
        let tx_len = transactions.len();

        if let Some(indices) = indices {
            if tx_len < indices.len() {
                return Err(ConsensusError::TransactionQueryTooLarge(indices.len(), hash, transactions.len()));
            }

            let mut indices = indices;
            indices.sort_unstable();
            if let Some(&last) = indices.last() {
                if last as usize >= tx_len || indices.windows(2).any(|w| w[0] == w[1]) {
                    return Err(ConsensusError::TransactionIndexOutOfBounds(last, tx_len, hash));
                }
            }
            Ok(indices.into_iter().map(|i| transactions[i as usize].clone()).collect())
        } else {
            Ok(transactions.as_ref().clone())
        }
    }

    fn get_block_body(&self, hash: BlockHash) -> ConsensusResult<kaspa_consensus_core::block::BlockTransactionsV3> {
        if match self.statuses_store.read().get(hash).optional().map_err(reader_store_io_error).map_err(VirtualStateProcessor::history_read_error_v1)? {
            Some(status) => !status.has_block_body(),
            None => true,
        } {
            return Err(ConsensusError::BlockNotFound(hash));
        }

        self.block_transactions_store.get(hash).optional().map_err(reader_store_io_error).map_err(VirtualStateProcessor::history_read_error_v1)?.ok_or(ConsensusError::BlockNotFound(hash))
    }

    fn get_evm_tx_locations(&self, tx_hash: kaspa_hashes::EvmH256) -> ConsensusResult<kaspa_consensus_core::evm::EvmTxLocations> {
        self.storage
            .evm_tx_index_store
            .get_or_default(tx_hash)
            .map_err(|e| ConsensusError::GeneralOwned(format!("EVM transaction locations read: {e}")))
    }

    fn get_evm_tx_receipt(
        &self,
        tx_hash: kaspa_hashes::EvmH256,
    ) -> ConsensusResult<Option<kaspa_consensus_core::evm::EvmTxReceiptView>> {
        use crate::model::stores::evm::{EvmHeaderStoreReader, EvmReceiptsStoreReader};
        let unavailable = |e| ConsensusError::GeneralOwned(format!("EVM receipt read: {e}"));
        let row = self.storage.evm_tx_index_store.get_or_default(tx_hash).map_err(unavailable)?;
        for (accepting, receipt_index) in row.accepted_in.iter().rev() {
            // Canonical resolution: only an acceptance on the CURRENT selected
            // chain counts (§16 — orphaned receipts read as null at `latest`).
            match self.is_chain_block(*accepting) {
                Ok(true) => {}
                Ok(false) | Err(ConsensusError::HeaderNotFound(_)) => continue,
                Err(error) => return Err(error),
            }
            let receipts = self.storage.evm_receipts_store.get(*accepting).optional().map_err(unavailable)?.unwrap_or_default();
            let idx = *receipt_index as usize;
            if idx >= receipts.receipts.len() || receipts.tx_hashes.get(idx) != Some(&tx_hash) {
                continue; // defensive: index row out of sync with the receipts row
            }
            let evm_number = self
                .storage
                .evm_header_store
                .get(*accepting)
                .optional()
                .map_err(unavailable)?
                .map(|h| h.evm_number)
                .unwrap_or_default();
            // Block-global offset of this receipt's first log (audit H-05): the
            // count of all logs in the receipts before this one in the block.
            let log_index_offset: u32 = receipts.receipts[..idx].iter().map(|r| r.logs.len() as u32).sum();
            return Ok(Some(kaspa_consensus_core::evm::EvmTxReceiptView {
                accepting_block: *accepting,
                evm_number,
                receipt_index: *receipt_index,
                log_index_offset,
                receipt: receipts.receipts[idx].clone(),
            }));
        }
        Ok(None)
    }

    fn get_evm_head_header(&self) -> ConsensusResult<Option<kaspa_consensus_core::evm::EvmExecutionHeader>> {
        use crate::model::stores::evm::EvmHeaderStoreReader;
        Ok(self.storage.evm_header_store.get(self.get_sink()).optional().unwrap())
    }

    fn get_evm_header_of(&self, block: BlockHash) -> ConsensusResult<Option<kaspa_consensus_core::evm::EvmExecutionHeader>> {
        use crate::model::stores::evm::EvmHeaderStoreReader;
        self.storage
            .evm_header_store
            .get(block)
            .optional()
            .map_err(|e| ConsensusError::GeneralOwned(format!("EVM execution header read: {e}")))
    }

    fn get_native_settlement_snapshot(
        &self,
    ) -> ConsensusResult<Option<kaspa_consensus_core::palw_native_settlement_v1::NativeSettlementSnapshotV1>> {
        if self.config.params.isolated_gc2_profile_at(self.lkg_virtual_state.load().daa_score).is_some(){return Ok(None);}
        let sink = self.get_sink();
        if !self.pruning_meta_stores.read().pruning_utxoset_stable_flag() {
            return Err(ConsensusError::General("pruning import is incomplete; native settlement is unavailable"));
        }
        let Some(retirement) =
            self.config.params.palw_dns_retirement.filter(|r| r.activation.is_active(self.get_sink_daa_score_timestamp().daa_score))
        else {
            return Ok(None);
        };
        self.virtual_processor.native_finalized_publication().map_err(|()| {
            ConsensusError::General("native finalized publication is incompatible or unreadable; reconstruct or resync")
        })?;
        let snapshot = self
            .storage
            .evm_heads_store
            .read()
            .native_snapshot()
            .optional()
            .map_err(|e| ConsensusError::GeneralOwned(format!("native settlement snapshot: {e}")))?
            .flatten();
        if let Some(s) = &snapshot {
            if s.version != 1
                || s.generation != sink
                || s.policy_id != retirement.settlement.id()
                || !self.virtual_processor.native_snapshot_ruleset_matches(s)
                || s.retirement_daa != retirement.activation.daa_score()
            {
                return Err(ConsensusError::General("native settlement generation/ruleset mismatch; reconstruct or resync"));
            }
            // The public evidence API and ETH tags share the same root/provenance checks.
            use crate::model::stores::evm::EvmHeaderStoreReader;
            for block in [s.latest, s.safe, s.finalized].into_iter().flatten() {
                let execution = self.storage.evm_header_store.get(block).map_err(|_| ConsensusError::MissingData(block))?;
                let header = self.headers_store.get_header(block).map_err(|_| ConsensusError::MissingData(block))?;
                if header.evm_commitment_root != execution.commitment_root()
                    || !self.services.reachability_service.try_is_chain_ancestor_of(block, sink).unwrap_or(false)
                {
                    return Err(ConsensusError::General("native settlement lacks a canonical, root-verified result"));
                }
            }
            if s.safe.is_some_and(|safe| {
                s.latest
                    .is_none_or(|latest| !self.services.reachability_service.try_is_chain_ancestor_of(safe, latest).unwrap_or(false))
            }) || s.finalized.is_some_and(|finalized| {
                s.safe
                    .is_none_or(|safe| !self.services.reachability_service.try_is_chain_ancestor_of(finalized, safe).unwrap_or(false))
            }) {
                return Err(ConsensusError::General("native settlement heads are not an ordered executed prefix"));
            }
        }
        Ok(snapshot)
    }

    fn get_native_safe_readiness(
        &self,
    ) -> ConsensusResult<Option<kaspa_consensus_core::palw_native_readiness_v1::NativeSafeReadinessV1>> {
        if self.config.params.isolated_gc2_profile_at(self.lkg_virtual_state.load().daa_score).is_some(){return Ok(None);}
        // The same gate as the snapshot: nothing before the retirement fence is active at the sink.
        if self
            .config
            .params
            .palw_dns_retirement
            .is_none_or(|r| !r.activation.is_active(self.get_sink_daa_score_timestamp().daa_score))
        {
            return Ok(None);
        }
        Ok(self.virtual_processor.native_safe_readiness(self.get_sink()))
    }

    fn get_evm_canonical_heads(&self) -> ConsensusResult<Option<kaspa_consensus_core::evm::CanonicalEvmHeads>> {
        let (generation, state) = self.lkg_virtual_state.load_versioned();
        if let Some(profile)=self.config.params.isolated_gc2_profile_at(state.daa_score){
            return self.read_external_publication(generation, ||
                self.virtual_processor.gc2_checked_publication_v1(profile).map(|(_,heads)|heads))
                .map_err(|why|ConsensusError::GeneralOwned(format!("checked GC2 EVM publication: {why}")));
        }

        use crate::model::stores::evm::{EvmCanonicalHeadsStoreReader, EvmHeaderStoreReader};
        if !self.pruning_meta_stores.read().pruning_utxoset_stable_flag() {
            return Err(ConsensusError::General("pruning import is incomplete; canonical EVM heads are unavailable"));
        }
        let mut heads = self
            .storage
            .evm_heads_store
            .read()
            .get()
            .optional()
            .map_err(|e| ConsensusError::GeneralOwned(format!("EVM canonical heads: {e}")))?;
        if self.config.params.palw_dns_retired_at(self.get_sink_daa_score_timestamp().daa_score) {
            let snapshot = self.get_native_settlement_snapshot()?;
            if let Some(h) = &mut heads {
                match snapshot {
                    None => {
                        h.safe = BlockHash::default();
                        h.finalized = BlockHash::default();
                    }
                    Some(s) if h.latest_head() == s.latest && h.safe_head() == s.safe && h.finalized_head() == s.finalized => {}
                    Some(_) => {
                        return Err(ConsensusError::General(
                            "EVM heads and native settlement snapshot disagree; reconstruct or resync",
                        ));
                    }
                }
                let sink = self.get_sink();
                for block in [h.latest_head(), h.safe_head(), h.finalized_head()].into_iter().flatten() {
                    let execution = self.storage.evm_header_store.get(block).map_err(|_| ConsensusError::MissingData(block))?;
                    let header = self.headers_store.get_header(block).map_err(|_| ConsensusError::MissingData(block))?;
                    if header.evm_commitment_root != execution.commitment_root()
                        || !self.services.reachability_service.try_is_chain_ancestor_of(block, sink).unwrap_or(false)
                    {
                        return Err(ConsensusError::General("EVM settlement head lacks a canonical, root-verified result"));
                    }
                }
                if h.safe_head().is_some_and(|safe| {
                    h.latest_head().is_none_or(|latest| {
                        !self.services.reachability_service.try_is_chain_ancestor_of(safe, latest).unwrap_or(false)
                    })
                }) || h.finalized_head().is_some_and(|finalized| {
                    h.safe_head().is_none_or(|safe| {
                        !self.services.reachability_service.try_is_chain_ancestor_of(finalized, safe).unwrap_or(false)
                    })
                }) {
                    return Err(ConsensusError::General("EVM finalized/safe/latest are not an ordered executed prefix"));
                }
            }
        }
        Ok(heads)
    }

    fn get_evm_state_snapshot_of(&self, block: BlockHash) -> ConsensusResult<Option<kaspa_consensus_core::evm::EvmStateSnapshot>> {
        use crate::model::stores::evm::EvmStateStoreReader;
        // Hot path: the per-block 206 snapshot (present on every node that persists it — the default).
        if let Some(snapshot) = self
            .storage
            .evm_state_store
            .get(block)
            .optional()
            .map_err(|e| ConsensusError::GeneralOwned(format!("EVM hot snapshot read: {e}")))?
        {
            return Ok(Some(snapshot));
        }
        // C-01 S9b: 206 was retired (--evm-retire-206) or this block was committed while retired. Serve
        // the state from the flat backend instead — materialize it directly when `block` is the flat
        // canonical head (exact, O(state)), else §12-reconstruct (root-verified). This keeps eth_call /
        // trace / account reads working without the 206 store. Read-path only; behavior-preserving when
        // 206 is present (returned above) and on inert/non-EVM nets (no flat head ⇒ reconstruct ⇒ None).
        #[cfg(feature = "evm")]
        if let Some(ptr) = self
            .storage
            .evm_latest_state_ptr_store
            .read()
            .get()
            .map_err(|e| ConsensusError::GeneralOwned(format!("EVM flat state pointer read: {e}")))?
            && ptr.canonical_head == block
        {
            let snap = crate::processes::evm::materialize_snapshot(&self.storage.evm_flat_account_store, &self.storage.evm_code_store)
                .map_err(|e| kaspa_consensus_core::errors::consensus::ConsensusError::GeneralOwned(e.to_string()))?;
            return Ok(Some(snap));
        }
        self.reconstruct_evm_state_at(block)
    }

    fn get_evm_trace_replay_body(&self, block: BlockHash) -> ConsensusResult<Option<kaspa_consensus_core::evm::EvmTraceReplayBodyV1>> {
        use crate::model::stores::evm::EvmTraceReplayStoreReader;
        // The store's `get` already maps an absent key to `Ok(None)`. A real store
        // fault (RocksDB I/O / borsh corruption) surfaces as a clean consensus error
        // the RPC layer turns into a JSON-RPC error — never a serving-task panic.
        self.storage
            .evm_trace_store
            .get(block)
            .map_err(|e| kaspa_consensus_core::errors::consensus::ConsensusError::GeneralOwned(e.to_string()))
    }

    fn evm_activation_fences(&self) -> (u64, u64, u64, u64) {
        (
            self.config.params.evm_gas_pool_v2_activation_daa_score,
            self.config.params.evm_f002_withdraw_cap_activation_daa_score,
            self.config.params.evm_bridge_ledger_activation_daa_score,
            self.config.params.evm_f003_mldsa_verify_activation_daa_score,
        )
    }

    fn reconstruct_evm_state_at(&self, block: BlockHash) -> ConsensusResult<Option<kaspa_consensus_core::evm::EvmStateSnapshot>> {
        use crate::model::stores::evm::EvmHeaderStoreReader;
        use kaspa_consensus_core::errors::consensus::ConsensusError;

        // Not an EVM block (no committed header) ⇒ None — distinct from "EVM block
        // whose state history this node doesn't retain", which is an Err below.
        let Some(target_header) = self
            .storage
            .evm_header_store
            .get(block)
            .optional()
            .map_err(|e| ConsensusError::GeneralOwned(format!("EVM reconstruction target header read: {e}")))?
        else {
            return Ok(None);
        };

        #[cfg(feature = "evm")]
        {
            use crate::model::stores::evm::{EvmStateCheckpointStoreReader, EvmStateDiffStoreReader};
            let oops = |m: String| ConsensusError::GeneralOwned(m);

            // Walk `block`'s selected-parent chain backward (design §12.4) to the
            // nearest checkpoint (its full state) or the pre-activation genesis,
            // collecting the forward diffs to replay. Pure store-walk. Pre-activation
            // is judged by the L1 DAA score vs the activation score — never by EVM-row
            // presence, which pruning erases (the t10 empty-seed bug).
            let (seed, forward_diffs) = crate::processes::evm::gather_reconstruction_inputs(
                block,
                |b| self.storage.evm_state_checkpoint_store.get(b),
                |b| self.storage.evm_state_diff_store.get(b),
                |b| {
                    self.storage
                        .headers_store
                        .get_compact_header_data(b)
                        .map(|c| c.daa_score < self.config.params.evm_activation_daa_score)
                },
            )
            .map_err(|e| oops(e.to_string()))?;

            // Reconstruct + verify the keccak-MPT root against the committed state root.
            let snapshot = kaspa_evm::reconstruct::reconstruct_evm_state(
                &seed,
                &forward_diffs,
                |h| {
                    use crate::model::stores::evm::EvmCodeStoreReader;
                    self.storage.evm_code_store.get(*h).ok().flatten()
                },
                target_header.state_root,
            )
            .map_err(|e| oops(format!("EVM reconstruction of {block}: {e}")))?;
            Ok(Some(snapshot))
        }
        #[cfg(not(feature = "evm"))]
        {
            let _ = target_header;
            Err(ConsensusError::GeneralOwned("EVM historical state reconstruction requires an evm-feature node (revm)".into()))
        }
    }

    fn get_evm_flat_account_at_head(
        &self,
        address: kaspa_consensus_core::evm::EvmAddress,
    ) -> ConsensusResult<kaspa_consensus_core::evm::FlatHeadAccount> {
        self.flat_account_at_head(address, None)
    }

    fn get_evm_block_by_l1_hash(&self, l1_hash: BlockHash) -> ConsensusResult<Option<kaspa_consensus_core::evm::EvmBlockResponse>> {
        use crate::model::stores::evm::{EvmHeaderStoreReader, EvmRawTxStoreReader, EvmReceiptsStoreReader};
        let unavailable = |e| ConsensusError::GeneralOwned(format!("EVM block read: {e}"));
        let Some(header) = self.storage.evm_header_store.get(l1_hash).optional().map_err(unavailable)? else { return Ok(None) };
        let tx_hashes =
            self.storage.evm_receipts_store.get(l1_hash).optional().map_err(unavailable)?.map(|r| r.tx_hashes).unwrap_or_default();
        // RPC §7.3 size: absent immutable raw rows retain their existing zero contribution.
        let mut encoded_size = 0;
        for h in &tx_hashes {
            encoded_size += self.storage.evm_raw_tx_store.get(*h).map_err(unavailable)?.map(|r| r.raw.len() as u64).unwrap_or(0);
        }
        Ok(Some(kaspa_consensus_core::evm::EvmBlockResponse { header, l1_hash, tx_hashes, encoded_size }))
    }

    fn get_evm_parent_l1_hash(&self, l1_hash: BlockHash) -> ConsensusResult<Option<BlockHash>> {
        use crate::model::stores::evm::EvmHeaderStoreReader;
        use kaspa_consensus_core::evm::EVM_GENESIS_STATE_ROOT;
        let unavailable = |e| ConsensusError::GeneralOwned(format!("EVM exact parent read: {e}"));
        let child =
            self.storage.evm_header_store.get(l1_hash).optional().map_err(unavailable)?.ok_or(ConsensusError::MissingData(l1_hash))?;
        if child.evm_number == 0 {
            return Ok(None);
        }
        let parent = self.ghostdag_store.get_selected_parent(l1_hash).map_err(unavailable)?;
        if let Some(header) = self.storage.evm_header_store.get(parent).optional().map_err(unavailable)? {
            if header.evm_number.checked_add(1) != Some(child.evm_number) || header.state_root != child.parent_state_root {
                return Err(ConsensusError::General("immutable EVM parent number/state-root mismatch"));
            }
            return Ok(Some(parent));
        }
        // The first execution has no preceding EVM header, only the native
        // genesis or pre-activation selected parent. Missing post-activation
        // history must not masquerade as that boundary or a zero parentHash.
        let first = parent == self.config.params.genesis.hash
            || self.headers_store.get_daa_score(parent).map_err(unavailable)? < self.config.params.evm_activation_daa_score;
        if first && child.evm_number == 1 && child.parent_state_root == EVM_GENESIS_STATE_ROOT {
            Ok(None)
        } else {
            Err(ConsensusError::MissingData(parent))
        }
    }

    fn get_evm_block_logs(&self, l1_hash: BlockHash) -> ConsensusResult<Vec<kaspa_consensus_core::evm::EvmLogEntry>> {
        use crate::model::stores::evm::{EvmHeaderStoreReader, EvmReceiptsStoreReader};
        let unavailable = |e| ConsensusError::GeneralOwned(format!("EVM immutable logs read: {e}"));
        // Read by L1 hash from the IMMUTABLE header + receipts stores (never the
        // reorg-mutable number map): the §9 logs reorg pump emits detached blocks,
        // which are no longer canonical but whose receipts are still stored. No
        // canonical filter here — the pump tags removed=true/false itself.
        let Some(header) = self.storage.evm_header_store.get(l1_hash).optional().map_err(unavailable)? else { return Ok(Vec::new()) };
        let receipts = self.storage.evm_receipts_store.get(l1_hash).optional().map_err(unavailable)?.unwrap_or_default();
        let mut out = Vec::new();
        let mut log_index: u32 = 0;
        for (rcpt_idx, receipt) in receipts.receipts.iter().enumerate() {
            let tx_hash = receipts.tx_hashes.get(rcpt_idx).copied().unwrap_or_default();
            for log in &receipt.logs {
                out.push(kaspa_consensus_core::evm::EvmLogEntry {
                    address: log.address,
                    topics: log.topics.clone(),
                    data: log.data.clone(),
                    block_number: header.evm_number,
                    block_l1_hash: l1_hash,
                    tx_hash,
                    tx_index: rcpt_idx as u32,
                    log_index,
                });
                log_index += 1;
            }
        }
        Ok(out)
    }

    fn get_evm_block_logs_by_rpc_hash(
        &self,
        rpc_hash: kaspa_hashes::EvmH256,
    ) -> ConsensusResult<Option<Vec<kaspa_consensus_core::evm::EvmLogEntry>>> {
        use crate::model::stores::evm::{EvmBlockHashMapStoreReader, EvmHeaderStoreReader};
        let unavailable = |e| ConsensusError::GeneralOwned(format!("EVM hash logs read: {e}"));
        let Some(block) = self.storage.evm_block_hash_map_store.get(rpc_hash).map_err(unavailable)? else { return Ok(None) };
        if block.as_bytes()[..32] != rpc_hash.as_bytes()[..] {
            return Err(ConsensusError::GeneralOwned("EVM RPC hash index names a different block hash".into()));
        }
        if self.storage.evm_header_store.get(block).optional().map_err(unavailable)?.is_none() {
            return Ok(None);
        }
        // Exact immutable identity, intentionally not the reorg-mutable number
        // index or canonical-only range reader. EIP-234 includes retained forks.
        self.get_evm_block_logs(block).map(Some)
    }

    fn get_evm_raw_tx(&self, tx_hash: kaspa_hashes::EvmH256) -> ConsensusResult<Option<Vec<u8>>> {
        use crate::model::stores::evm::EvmRawTxStoreReader;
        self.storage
            .evm_raw_tx_store
            .get(tx_hash)
            .map(|row| row.map(|r| r.raw))
            .map_err(|e| ConsensusError::GeneralOwned(format!("EVM raw transaction read: {e}")))
    }

    fn get_evm_block_by_number(&self, evm_number: u64) -> ConsensusResult<Option<kaspa_consensus_core::evm::EvmBlockResponse>> {
        use crate::model::stores::evm::{EvmHeaderStoreReader, EvmNumberStoreReader};
        let unavailable = |e| ConsensusError::GeneralOwned(format!("EVM block selector read: {e}"));
        // Resolve the (upsert) number index, then re-validate canonicality: the
        // candidate must still be a selected-chain block AND its header's
        // evm_number must match (a reorg-orphaned row reads as absent — the same
        // canonical-resolution guard as `get_evm_tx_receipt`).
        let Some(l1_hash) = self.storage.evm_number_store.get(evm_number).map_err(unavailable)? else { return Ok(None) };
        if !self.is_chain_block(l1_hash)? {
            return Ok(None);
        }
        match self.storage.evm_header_store.get(l1_hash).optional().map_err(unavailable)? {
            Some(h) if h.evm_number == evm_number => self.get_evm_block_by_l1_hash(l1_hash),
            _ => Ok(None),
        }
    }

    fn get_evm_block_by_rpc_hash(
        &self,
        rpc_hash: kaspa_hashes::EvmH256,
    ) -> ConsensusResult<Option<kaspa_consensus_core::evm::EvmBlockResponse>> {
        use crate::model::stores::evm::EvmBlockHashMapStoreReader;
        let Some(l1_hash) = self
            .storage
            .evm_block_hash_map_store
            .get(rpc_hash)
            .map_err(|e| ConsensusError::GeneralOwned(format!("EVM RPC hash read: {e}")))?
        else {
            return Ok(None);
        };
        self.get_evm_block_by_l1_hash(l1_hash)
    }

    fn get_evm_logs(
        &self,
        from_number: u64,
        to_number: u64,
        addresses: Vec<kaspa_consensus_core::evm::EvmAddress>,
        topics: Vec<Vec<kaspa_hashes::EvmH256>>,
    ) -> ConsensusResult<Vec<kaspa_consensus_core::evm::EvmLogEntry>> {
        use crate::model::stores::evm::{EvmHeaderStoreReader, EvmNumberStoreReader, EvmReceiptsStoreReader};
        let unavailable = |e| ConsensusError::GeneralOwned(format!("EVM range logs read: {e}"));
        let canonical = |block| match self.is_chain_block(block) {
            Ok(value) => Ok(value),
            Err(ConsensusError::HeaderNotFound(_)) => Ok(false),
            Err(error) => Err(error),
        };
        // DoS bound: cap the result set (the crate caps the block range upstream).
        // Exceeding the cap is an ERROR, not a silent truncation (audit H-05): a
        // truncated array indistinguishable from a complete one makes indexers
        // drop Transfer/Mint logs and misreport ownership/supply. Callers must
        // narrow the range or filters (EIP-1474 "query returned more than N").
        const MAX_LOGS: usize = 10_000;
        if to_number < from_number {
            return Ok(Vec::new());
        }
        // `topics[i]` non-empty ⇒ the log's i-th topic must be one of them; empty ⇒ wildcard.
        let topic_match = |log_topics: &[kaspa_hashes::EvmH256]| -> bool {
            for (i, allowed) in topics.iter().enumerate() {
                if allowed.is_empty() {
                    continue;
                }
                match log_topics.get(i) {
                    Some(t) if allowed.contains(t) => {}
                    _ => return false,
                }
            }
            true
        };

        // §8 fast path: when the query filters by address AND the posting index is
        // known complete for the range (`from_number >= indexed_floor`), seed from
        // the address posting index instead of scanning every block. The floor gate
        // prevents silently missing logs from blocks indexed before the writer was
        // deployed (a backfill lowers the floor — design §14).
        let indexed_floor =
            if addresses.is_empty() { None } else { self.storage.evm_log_index_store.try_indexed_floor().map_err(unavailable)? };
        if indexed_floor.is_some_and(|f| from_number >= f) {
            let mut out: Vec<kaspa_consensus_core::evm::EvmLogEntry> = Vec::new();
            let mut seen: std::collections::HashSet<[u8; 20]> = std::collections::HashSet::new();
            for addr in addresses.iter().copied() {
                if !seen.insert(addr.as_bytes()) {
                    continue; // a log has one address — dedup duplicate seeds
                }
                // Collect this address's in-range postings (ascending block order),
                // then resolve each (the iterator borrows the store).
                let mut locs = Vec::new();
                for loc in self
                    .storage
                    .evm_log_index_store
                    .try_bucket_locs(kaspa_consensus_core::evm::LogPostingKind::Address, &addr.as_bytes())
                {
                    let loc = loc.map_err(unavailable)?;
                    if loc.evm_number < from_number {
                        continue;
                    }
                    if loc.evm_number > to_number {
                        break;
                    }
                    locs.push(loc);
                }
                for loc in locs {
                    // Canonical-resolve the posting (drop side-branch entries) — the
                    // same backstop get_evm_block_by_number uses.
                    if !canonical(loc.l1_hash)? {
                        continue;
                    }
                    let Some(header) = self.storage.evm_header_store.get(loc.l1_hash).optional().map_err(unavailable)? else {
                        continue;
                    };
                    if header.evm_number != loc.evm_number {
                        continue;
                    }
                    let receipts =
                        self.storage.evm_receipts_store.get(loc.l1_hash).optional().map_err(unavailable)?.unwrap_or_default();
                    let Some(receipt) = receipts.receipts.get(loc.tx_index as usize) else { continue };
                    let Some(log) = receipt.logs.get(loc.in_receipt_log_index as usize) else { continue };
                    if log.address != addr {
                        continue;
                    }
                    if !topic_match(&log.topics) {
                        continue;
                    }
                    // Block-global logIndex = logs in earlier receipts + in-receipt index.
                    let prior: u32 = receipts.receipts[..loc.tx_index as usize].iter().map(|r| r.logs.len() as u32).sum();
                    let tx_hash = receipts.tx_hashes.get(loc.tx_index as usize).copied().unwrap_or_default();
                    out.push(kaspa_consensus_core::evm::EvmLogEntry {
                        address: log.address,
                        topics: log.topics.clone(),
                        data: log.data.clone(),
                        block_number: loc.evm_number,
                        block_l1_hash: loc.l1_hash,
                        tx_hash,
                        tx_index: loc.tx_index,
                        log_index: prior + loc.in_receipt_log_index,
                    });
                    if out.len() > MAX_LOGS {
                        return Err(ConsensusError::GeneralOwned(format!(
                            "eth_getLogs: query matched more than {MAX_LOGS} logs in block range [{from_number},{to_number}]; narrow the range or filters"
                        )));
                    }
                }
            }
            // Address buckets interleave by block → sort to canonical order.
            out.sort_by_key(|e| (e.block_number, e.tx_index, e.log_index));
            return Ok(out);
        }

        let mut out = Vec::new();
        for n in from_number..=to_number {
            let Some(l1_hash) = self.storage.evm_number_store.get(n).map_err(unavailable)? else { continue };
            // Reorg-validate the (upsert) number index before trusting the row.
            if !canonical(l1_hash)? {
                continue;
            }
            let Some(header) = self.storage.evm_header_store.get(l1_hash).optional().map_err(unavailable)? else { continue };
            if header.evm_number != n {
                continue;
            }
            let receipts = self.storage.evm_receipts_store.get(l1_hash).optional().map_err(unavailable)?.unwrap_or_default();
            let mut log_index: u32 = 0;
            for (rcpt_idx, receipt) in receipts.receipts.iter().enumerate() {
                let tx_hash = receipts.tx_hashes.get(rcpt_idx).cloned().unwrap_or_default();
                for log in &receipt.logs {
                    let li = log_index;
                    log_index += 1;
                    if !addresses.is_empty() && !addresses.contains(&log.address) {
                        continue;
                    }
                    if !topic_match(&log.topics) {
                        continue;
                    }
                    out.push(kaspa_consensus_core::evm::EvmLogEntry {
                        address: log.address,
                        topics: log.topics.clone(),
                        data: log.data.clone(),
                        block_number: n,
                        block_l1_hash: l1_hash,
                        tx_hash,
                        tx_index: rcpt_idx as u32,
                        log_index: li,
                    });
                    if out.len() > MAX_LOGS {
                        return Err(ConsensusError::GeneralOwned(format!(
                            "eth_getLogs: query matched more than {MAX_LOGS} logs in block range [{from_number},{to_number}]; narrow the range or filters"
                        )));
                    }
                }
            }
        }
        Ok(out)
    }

    fn get_block_evm_payload(&self, hash: BlockHash) -> ConsensusResult<kaspa_consensus_core::evm::EvmExecutionPayload> {
        // kaspa-pq EVM Lane v0.4 (§3.1): the payload store only holds rows for
        // non-empty payloads (commit_body persists them), so absence is the
        // empty payload — every pre-activation block and every v2 block whose
        // producer carried no EVM data.
        use crate::model::stores::evm::EvmPayloadStoreReader;
        Ok(self.storage.evm_payload_store.get(hash).optional()
            .map_err(reader_store_io_error).map_err(VirtualStateProcessor::history_read_error_v1)?
            .unwrap_or_default())
    }

    fn get_block_rpc_projection_v1(&self, hash: BlockHash) -> ConsensusResult<kaspa_consensus_core::block::RpcBlockProjectionV1> {
        use kaspa_consensus_core::block::{RetainedTransactionIdsV1, RpcBlockProjectionV1};
        let _guard = self.pruning_lock.blocking_read();
        let unavailable = |error| ConsensusError::GeneralOwned(format!("RPC block source: {error}"));
        let status = self
            .statuses_store
            .read()
            .get(hash)
            .optional()
            .map_err(unavailable)?
            .filter(|status| status.has_block_header())
            .ok_or(ConsensusError::HeaderNotFound(hash))?;
        let ids = if status.is_header_only() {
            RetainedTransactionIdsV1::default()
        } else {
            self.block_transactions_store.rpc_transaction_ids_v1(hash).optional().map_err(unavailable)?.unwrap_or_default()
        };
        let header =
            self.headers_store.get_header(hash).optional().map_err(unavailable)?.ok_or(ConsensusError::HeaderNotFound(hash))?;
        // Keep the IDs' owner intact across fallible/uncovered source reads.
        let block = Block { header, transactions: Default::default(), evm_payload: Arc::new(self.get_block_evm_payload(hash)?) };
        Ok(RpcBlockProjectionV1 { block, transaction_ids: ids })
    }

    fn get_block_even_if_header_only(&self, hash: BlockHash) -> ConsensusResult<Block> {
        let Some(status) = self.statuses_store.read().get(hash).optional().unwrap().filter(|&status| status.has_block_header()) else {
            return Err(ConsensusError::HeaderNotFound(hash));
        };
        Ok(Block {
            header: self.headers_store.get_header(hash).optional().unwrap().ok_or(ConsensusError::HeaderNotFound(hash))?,
            transactions: if status.is_header_only() {
                Default::default()
            } else {
                self.block_transactions_store.get(hash).optional()
                    .map_err(|e| ConsensusError::GeneralOwned(format!("reading stored block body for {hash}: {e}")))?
                    .unwrap_or_default()
            },
            // kaspa-pq EVM Lane v0.4 (§3.1): a header-only block has no body and
            // therefore no payload row — `get_block_evm_payload` maps the absent
            // row to the empty payload, mirroring the tolerant transactions read.
            evm_payload: Arc::new(self.get_block_evm_payload(hash)?),
        })
    }

    fn get_selected_parent_hash(&self, hash: BlockHash) -> ConsensusResult<BlockHash> {
        let _guard = self.pruning_lock.blocking_read();
        self.validate_block_exists(hash)?;
        self.virtual_processor.gc2_security_parent_checked_v1(hash)
            .map_err(VirtualStateProcessor::history_read_error_v1)
    }

    fn get_ghostdag_data(&self, hash: BlockHash) -> ConsensusResult<ExternalGhostdagData> {
        match self.statuses_store.read().get(hash).optional()
            .map_err(|e| ConsensusError::GeneralOwned(format!("reading block status {hash}: {e}")))? {
            None => return Err(ConsensusError::HeaderNotFound(hash)),
            Some(BlockStatus::StatusInvalid) => return Err(ConsensusError::InvalidBlock(hash)),
            _ => {}
        };
        let ghostdag = self.ghostdag_store.get_data(hash).optional()
            .map_err(|e| ConsensusError::GeneralOwned(format!("reading GHOSTDAG data {hash}: {e}")))?
            .ok_or(ConsensusError::MissingData(hash))?;
        Ok((&*ghostdag).into())
    }

    fn get_block_children(&self, hash: BlockHash) -> Option<Vec<BlockHash>> {
        self.services
            .relations_service
            .get_children(hash)
            .optional()
            .unwrap()
            .map(|children| children.read().iter().copied().collect_vec())
    }

    fn get_block_parents(&self, hash: BlockHash) -> Option<Arc<Vec<BlockHash>>> {
        self.services.relations_service.get_parents(hash).optional().unwrap()
    }

    fn get_block_status_checked_v1(&self, hash: BlockHash) -> ConsensusResult<Option<BlockStatus>> {
        self.statuses_store.read().get(hash).map(Some)
            .map_err(reader_store_io_error).map_err(VirtualStateProcessor::history_read_error_v1)
    }

    fn ibd_block_status_v1(&self, hash: BlockHash) -> ConsensusResult<Option<BlockStatus>> {
        self.statuses_store.read().get(hash).optional()
            .map_err(reader_store_io_error).map_err(VirtualStateProcessor::history_read_error_v1)
    }

    fn get_block_status(&self, hash: BlockHash) -> Option<BlockStatus> {
        self.statuses_store.read().get(hash).optional().unwrap()
    }

    fn get_block_acceptance_data(&self, hash: BlockHash) -> ConsensusResult<Arc<AcceptanceData>> {
        self.virtual_processor.accepted_data_for_read_v1(hash).map_err(|e| {
            if matches!(e.get_ref().and_then(|err| err.downcast_ref::<kaspa_database::prelude::StoreError>()),
                Some(kaspa_database::prelude::StoreError::KeyNotFound(_))) {
                ConsensusError::MissingData(hash)
            } else {
                VirtualStateProcessor::history_read_error_v1(e)
            }
        })
    }

    fn palw_gc2_read_parent_state_v1(&self,tip:BlockHash,child:BlockHash,
        visit:&mut dyn FnMut(&kaspa_consensus_core::palw_state_v2::PalwChainStateV2)->std::io::Result<()>) -> std::io::Result<()> {
        self.virtual_processor.gc2_read_parent_state_v1(tip,child,visit)
    }
    fn palw_gc2_check_panel_origin_v2(&self, tip: BlockHash,
        origin: &kaspa_consensus_core::palw_state_v2::gc2_panel_v2::PanelEnrollmentOriginV2) -> std::io::Result<()> {
        self.virtual_processor.gc2_check_panel_origin_v2(tip, origin)
    }
    fn palw_gc2_checked_ancestor_v1(&self, low: BlockHash, high: BlockHash) -> std::io::Result<bool> {
        self.virtual_processor.gc2_is_chain_ancestor_checked_v1(low, high)
    }
    fn palw_with_gc2_acceptance_v1(
        &self,
        accepting: BlockHash,
        limits: kaspa_consensus_core::palw_gc2::profile::HistoryLimits,
        visit: &mut dyn FnMut(&AcceptanceData) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        self.virtual_processor.with_gc2_payment_acceptance_v1(accepting, limits, |data| visit(data))
    }

    fn get_blocks_acceptance_data(
        &self,
        hashes: &[BlockHash],
        merged_blocks_limit: Option<usize>,
    ) -> ConsensusResult<Vec<Arc<AcceptanceData>>> {
        // Note: merged_blocks_limit will limit after the sum of merged blocks is breached along the supplied hash's acceptance data
        // and not limit the acceptance data within a queried hash. i.e. It has mergeset_size_limit granularity, this is to guarantee full acceptance data coverage.
        if merged_blocks_limit.is_none() {
            return hashes
                .iter()
                .copied()
                .map(|hash| self.get_block_acceptance_data(hash))
                .collect::<ConsensusResult<Vec<_>>>();
        }
        let merged_blocks_limit = merged_blocks_limit.unwrap(); // we handle `is_none`, so may unwrap.
        let mut num_of_merged_blocks = 0usize;

        hashes
            .iter()
            .copied()
            .map_while(|hash| {
                let entry = self.get_block_acceptance_data(hash);
                num_of_merged_blocks += entry.as_ref().map_or(0, |entry| entry.len());
                if num_of_merged_blocks > merged_blocks_limit { None } else { Some(entry) }
            })
            .collect::<ConsensusResult<Vec<_>>>()
    }

    fn is_chain_block(&self, hash: BlockHash) -> ConsensusResult<bool> {
        self.is_chain_ancestor_of(hash, self.get_checked_sink_v1()?)
    }

    fn get_missing_block_body_hashes(&self, high: BlockHash) -> ConsensusResult<Vec<BlockHash>> {
        let _guard = self.pruning_lock.blocking_read();
        self.validate_block_exists(high)?;
        Ok(self.services.sync_manager.get_missing_block_body_hashes(high)?)
    }
    /// Returns the set of blocks in the anticone of the current pruning point
    /// which (may) lack a block body due to being in a transitional state
    /// If not in a transitional state this list is supposed to be empty
    fn get_body_missing_anticone(&self) -> Vec<BlockHash> {
        self.pruning_meta_stores.read().get_body_missing_anticone()
    }

    fn pending_anticone_v1(&self) -> ConsensusResult<(PruningImportSessionV1, Vec<BlockHash>)> {
        let _mutation = self.virtual_processor.pruning_import_session_lock.lock();
        let point = self.pruning_point_store.read();
        let meta = self.pruning_meta_stores.read();
        let fault = |e| VirtualStateProcessor::history_read_error_v1(reader_store_io_error(e));
        let owner = PruningImportSessionV1 {
            point: point.pruning_point().map_err(fault)?,
            epoch: meta.import_session().map_err(fault)?.epoch,
        };
        Ok((owner, meta.pending_anticone().map_err(fault)?))
    }

    fn acknowledge_anticone_v1(&self, owner: PruningImportSessionV1, expected: &[BlockHash]) -> ConsensusResult<()> {
        use kaspa_consensus_core::errors::consensus::HistoryReadV1 as H;
        let _mutation = self.virtual_processor.pruning_import_session_lock.lock();
        let point = self.pruning_point_store.read();
        let mut meta = self.pruning_meta_stores.write();
        let fault = |e| VirtualStateProcessor::history_read_error_v1(reader_store_io_error(e));
        let changed = || ConsensusError::History(H::GenerationChanged, "anticone import changed during download".into());
        if point.pruning_point().map_err(fault)? != owner.point || meta.import_session().map_err(fault)?.epoch != owner.epoch {
            return Err(changed());
        }
        // Do not wait in reverse lock order. Keep the statuses pinned until
        // the marker is durable, checking actual body presence without cache.
        let statuses = self.statuses_store.try_read()
            .ok_or_else(|| ConsensusError::History(H::Unavailable, "anticone statuses busy".into()))?;
        for &id in expected {
            if self.is_consensus_exiting.load(Ordering::Relaxed) {
                return Err(ConsensusError::History(H::Interrupted, "stopping anticone import".into()));
            }
            if !statuses.get(id).optional().map_err(fault)?.is_some_and(|s| s.has_block_body()) ||
                !self.block_transactions_store.verify_stored_body_v1(id).map_err(fault)?
            {
                return Err(ConsensusError::History(H::Source, format!("missing trusted body {id}")));
            }
        }
        let mut options = rocksdb::WriteOptions::default();
        options.set_sync(true);
        if !meta.acknowledge_anticone(expected, |batch| Ok(self.db.write_opt(batch, &options)?)).map_err(fault)? {
            return Err(changed());
        }
        Ok(())
    }

    fn clear_body_missing_anticone_set(&self) {
        if let Err(error) = self.pending_anticone_v1().and_then(|(owner, ids)| self.acknowledge_anticone_v1(owner, &ids)) {
            warn!("Retaining pending anticone on failed completion: {error}");
        }
    }

    fn checked_pruning_import_v1(&self) -> ConsensusResult<(PruningImportSessionStateV1, bool, bool)> {
        self.gc2_import_observation_v1().map_err(VirtualStateProcessor::history_read_error_v1)
    }

    fn checked_pruning_point_v1(&self) -> ConsensusResult<BlockHash> {
        self.pruning_point_store.read().pruning_point().map_err(reader_store_io_error).map_err(VirtualStateProcessor::history_read_error_v1)
    }

    fn pruning_point(&self) -> BlockHash {
        self.pruning_point_store.read().pruning_point().unwrap()
    }

    fn create_block_locator_from_pruning_point(&self, high: BlockHash, limit: usize) -> ConsensusResult<Vec<BlockHash>> {
        let _guard = self.pruning_lock.blocking_read();
        self.validate_block_exists(high)?;
        // Keep the pruning point read guard throughout building the locator
        let pruning_point_read = self.pruning_point_store.read();
        let pruning_point = pruning_point_read.pruning_point().unwrap();
        Ok(self.services.sync_manager.create_block_locator_from_pruning_point(high, pruning_point, Some(limit))?)
    }

    fn estimate_network_hashes_per_second(&self, start_hash: Option<BlockHash>, window_size: usize) -> ConsensusResult<u64> {
        let _guard = self.pruning_lock.blocking_read();
        match start_hash {
            Some(hash) => {
                self.validate_block_exists(hash)?;
                let ghostdag_data = self.ghostdag_store.get_data(hash).unwrap();
                // The selected parent header is used within to check for sampling activation, so we verify its existence first
                if !self.headers_store.has(ghostdag_data.selected_parent).unwrap() {
                    return Err(ConsensusError::DifficultyError(DifficultyError::InsufficientWindowData(0)));
                }
                self.estimate_network_hashes_per_second_impl(&ghostdag_data, window_size)
            }
            None => {
                let virtual_state = self.lkg_virtual_state.load();
                self.estimate_network_hashes_per_second_impl(&virtual_state.ghostdag_data, window_size)
            }
        }
    }

    fn are_pruning_points_violating_finality(&self, pp_list: PruningPointsList) -> bool {
        self.virtual_processor.are_pruning_points_violating_finality(pp_list)
    }

    fn creation_timestamp(&self) -> u64 {
        self.creation_timestamp
    }

    fn finality_point(&self) -> BlockHash {
        self.virtual_processor.virtual_finality_point(&self.lkg_virtual_state.load().ghostdag_data, self.pruning_point())
    }

    /// The utxoset is an additive structure,
    /// to make room for the gradual aggregation of a new utxoset,
    /// first the old one must be cleared.
    /// Likewise, clearing the old utxoset is also a gradual process.
    /// The utxo stable flag guarantees that a full utxoset is never mistaken for
    /// an incomplete or partially deleted one.
    fn clear_pruning_utxo_set(&self) -> PruningImportResult<()> {
        self.virtual_processor.with_pruning_import_session(None, |_| self.virtual_processor.clear_pruning_import_utxos(None))
    }

    fn clear_pruning_utxo_set_for_session(&self, session: PruningImportSessionV1) -> PruningImportResult<()> {
        self.virtual_processor.with_pruning_import_session(Some(session), |state| {
            if state.utxos_started || state.utxos_imported {
                return Err(PruningImportError::PruningImportSessionRefused {
                    point: session.point,
                    epoch: session.epoch,
                    reason: "the UTXO stream has already started; begin a new session to retry".into(),
                });
            }
            let mut state = state.clone();
            state.utxos_started = true;
            self.virtual_processor.clear_pruning_import_utxos(Some(&state))
        })
    }

    /// The usual flow consists of the pruning point naturally updating during pruning, and hence maintains consistency by default
    /// During pruning catchup, we need to manually update the pruning point and
    /// make sure that consensus looks "as if" it has just moved to a new pruning point.
    fn intrusive_pruning_point_update(&self, new_pruning_point: BlockHash, syncer_sink: BlockHash) -> ConsensusResult<()> {
        let (previous, pruning_points_to_add) = self.get_and_verify_path_to_new_pruning_point(new_pruning_point, syncer_sink)?;

        // If all has gone well, we can finally update pruning point and other stores.
        self.commit_intrusive_pruning_point(previous, new_pruning_point, syncer_sink, pruning_points_to_add)
    }

    fn complete_pruning_point_import(&self, point: BlockHash) -> PruningImportResult<()> {
        self.virtual_processor.with_pruning_import_session(None, |_| self.virtual_processor.complete_pruning_point_import(point))
    }

    fn complete_pruning_point_import_for_session(&self, session: PruningImportSessionV1) -> PruningImportResult<()> {
        self.virtual_processor.with_pruning_import_session(Some(session), |state| {
            if !state.utxos_started || !state.utxos_imported {
                return Err(PruningImportError::PruningImportSessionRefused {
                    point: session.point,
                    epoch: session.epoch,
                    reason: "UTXO stream has not finalized".into(),
                });
            }
            self.virtual_processor.complete_pruning_point_import(session.point)
        })
    }

    fn set_pruning_utxoset_stable_flag(&self, val: bool) -> PruningImportResult<()> {
        self.virtual_processor.with_pruning_import_session(None, |_| {
            let mut meta = self.pruning_meta_stores.write();
            meta.persist_import_markers(&self.db, None, Some(val), None)
                .map_err(|e| PruningImportError::PruningPointImportContextUnavailable(BlockHash::default(), e.to_string()))
        })
    }

    fn is_pruning_utxoset_stable(&self) -> bool {
        let pruning_meta_read = self.pruning_meta_stores.read();
        pruning_meta_read.try_pruning_utxoset_stable_flag().unwrap_or(false)
    }

    fn is_pruning_point_anticone_fully_synced(&self) -> bool {
        let pruning_meta_read = self.pruning_meta_stores.read();
        pruning_meta_read.try_is_anticone_fully_synced().unwrap_or(false)
    }

    fn is_consensus_in_transitional_ibd_state(&self) -> bool {
        // A recent cached tip does not make an unstarted pipeline ready. Cold
        // pruning recovery can take minutes before any block worker exists.
        // Existing producer/panel preflights and RPC sync reporting use this door.
        if !self.processors_started.load(Ordering::Acquire) || self.is_consensus_exiting.load(Ordering::Acquire) {
            return true;
        }
        let pruning_meta_read = self.pruning_meta_stores.read();
        !pruning_meta_read.try_is_anticone_fully_synced().unwrap_or(false)
            || !pruning_meta_read.try_pruning_utxoset_stable_flag().unwrap_or(false)
    }

    fn ibd_recent_pruning_points_v1(&self, expected: BlockHash, n: usize) -> ConsensusResult<Vec<BlockHash>> {
        use kaspa_consensus_core::errors::consensus::HistoryReadV1;
        let store = self.pruning_point_store.read();
        let (point, index) = store.pruning_point_and_index()
            .map_err(reader_store_io_error).map_err(VirtualStateProcessor::history_read_error_v1)?;
        if point != expected {
            return Err(ConsensusError::History(HistoryReadV1::GenerationChanged, "pruning point changed during IBD".into()));
        }
        let points = (0..=index).rev().take(n).map(|i| {
            self.past_pruning_points_store.get(i).map_err(reader_store_io_error).map_err(VirtualStateProcessor::history_read_error_v1)
        }).collect::<ConsensusResult<Vec<_>>>()?;
        if n > 0 && points.first() != Some(&point) {
            return Err(ConsensusError::History(HistoryReadV1::InvalidData, "pruning index does not name its point".into()));
        }
        Ok(points)
    }

    fn get_n_last_pruning_points(&self, n: usize) -> Vec<BlockHash> {
        let (_pruning_point, pruning_index) = self.pruning_point_store.read().pruning_point_and_index().unwrap();
        (0..=pruning_index).rev().take(n).map(|ind| self.past_pruning_points_store.get(ind).unwrap()).collect_vec()
    }
}

/// **ADR-0078 Decision 5: what a consumer may read off the chain about one claim's derivations.**
///
/// The arithmetic behind [`ConsensusApi::palw_derived_artifacts_v1`], separated from the tip read
/// so the acceptance test can ask a folded state the same question the RPC asks a materialized
/// one. Three answers in one, because a derivation is only checkable next to the claim it names:
///
/// * the claim, for the `output_root` X6 recomputes against, the phase (a derivation of a claim
///   that later voided is a derivation of a voided claim, "and says so when read"), and the block
///   that accepted the claim;
/// * the executor's registered bond key — what the object's `executor_pubkey` had to equal to be
///   accepted, so a reader learns whose name is on the provenance without a second lookup. Empty
///   for a claim whose bond has since retired: the claim outlives the bond record, and an empty
///   key is the honest statement of that rather than a refusal to answer;
/// * the derived rows under this claim, in transformer-id order (the table's own order), each
///   still paired with its key so `transformer_id` — which the row does not repeat — is on the
///   wire.
///
/// `None` only when the chain does not have the claim. What it never does is resolve
/// `grammar_id`, `transformer_id` or `kind`: consensus holds no registry (see
/// `check_derived_shape_v1`'s note on SA-5), and a read that pretended otherwise would be
/// inventing meaning the transition never checked.
#[allow(clippy::type_complexity)]
pub fn palw_derived_claim_view_v1(
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    claim_id: kaspa_hashes::Hash64,
) -> Option<(
    kaspa_consensus_core::palw_state_v2::PalwClaimStateV2,
    Vec<u8>,
    Vec<(kaspa_consensus_core::palw_derived_v1::PalwDerivedKeyV1, kaspa_consensus_core::palw_derived_v1::PalwDerivedRowV1)>,
)> {
    let claim = state.claim(&claim_id)?.clone();
    let executor_pubkey = state.bond(&claim.bond).map(|b| b.pubkey.clone()).unwrap_or_default();
    let rows = state.derived_artifacts_of(claim_id).map(|(key, row)| (*key, row.clone())).collect();
    Some((claim, executor_pubkey, rows))
}

impl Consensus {
    /// Missing reserve rows encode zero only for a retained, UTXO-validated
    /// block (or genesis). A matching imported snapshot also establishes the
    /// balance. Unknown/pruned history remains unknown; storage errors remain
    /// errors for the checked acceptance reader.
    fn dns_reserve_balance_checked_v1(&self, block: BlockHash) -> ConsensusResult<Option<u64>> {
        use crate::model::stores::pruning_overlay_snapshot::PruningPointOverlaySnapshotStoreReader;
        let unavailable = |e| ConsensusError::GeneralOwned(format!("DNS reserve read: {e}"));
        // Candidate commit stages acceptance/reserve cache writes before the DB
        // batch is durable. Its status write guard stays exclusive through that
        // commit; acquire it first so staged rows cannot establish a post-state.
        let statuses = self.statuses_store.read();
        if statuses.get(block).optional().map_err(unavailable)? == Some(BlockStatus::StatusUTXOValid) {
            if let Some(balance) = self.storage.reserve_balance_store.get(block).optional().map_err(unavailable)? {
                return Ok(Some(balance));
            }
            if block == self.config.params.genesis.hash
                || self.acceptance_data_store.get(block).optional().map_err(unavailable)?.is_some()
            {
                return Ok(Some(0));
            }
        }
        drop(statuses);
        Ok(self
            .storage
            .pruning_overlay_snapshot_store
            .read()
            .get()
            .optional()
            .map_err(unavailable)?
            .filter(|snapshot| snapshot.pruning_point == block)
            .map(|snapshot| snapshot.snapshot.reserve_balance))
    }

    fn palw_finalized_material_recovery_state_v2(
        &self,
    ) -> Result<Option<gc2_material_finality::Finalized>, String> {
        if self.config.params.palw_material_release_recovery_v2.is_none() {
            return Ok(None);
        }
        self.palw_finalized_committed_archive_state(|state| {
            let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
            else { return Err("terminal receipt requires ConsensusV2".into()); };
            state.assert_material_release_recovery_consistency_v2(&bundle.state).map_err(|e| e.to_string())
        })
    }

    fn palw_finalized_committed_archive_state(
        &self, validate: impl FnOnce(&kaspa_consensus_core::palw_state_v2::PalwChainStateV2) -> Result<(), String>,
    ) -> Result<Option<gc2_material_finality::Finalized>, String> {
        let (version, tip, before) = self.checked_sink_generation_v1().map_err(|e| e.to_string())?;
        let (generation, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable || generation.active.is_some() {
            return Err("terminal receipt import is incomplete".into());
        }
        let finality = self.virtual_processor.virtual_finality_point(&before.ghostdag_data, self.pruning_point());
        // Genesis commits no finalized parent state. Reading ORIGIN here would
        // turn a normal startup boundary into an authority read failure; None
        // still authorizes neither GC nor ACK/enrollment retirement.
        if finality == self.config.params.genesis.hash {
            return Ok(None);
        }
        if !self.services.reachability_service.has_reachability_data(finality)
            || !self.services.reachability_service.is_chain_ancestor_of(finality, before.ghostdag_data.selected_parent)
        {
            return Err("terminal receipt finalized anchor is unavailable".into());
        }
        self.check_material_finality(version, tip, finality)?;
        // Finality still comes from the ordinary DAG. Its committed
        // parent is the accepted SecurityParent on active GC2 history.
        let parent = if self.config.params.isolated_gc2_profile().is_some() {
            self.virtual_processor.gc2_security_parent_checked_v1(finality).map_err(|e|e.to_string())?
        } else {
            self.ghostdag_store.get_data(finality).map_err(|e| e.to_string())?.selected_parent
        };
        let state = self.material_ledger_state(parent)?;
        let header = self.headers_store.get_header(finality).map_err(|e| e.to_string())?;
        kaspa_consensus_core::palw_state_proof_v1::state_root_of_pinned_header_v1(&header, finality).map_err(|e| e.to_string())?;
        if self.virtual_processor.palw_committed_root_v1(&state) != header.palw_state_root {
            return Err("terminal receipt reconstructed finalized state disagrees with header".into());
        }
        validate(&state)?;
        self.check_material_publication(version)?;
        let (after_version, after_tip, after) = self.checked_sink_generation_v1().map_err(|e| e.to_string())?;
        let (generation_after, stable_after) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if !stable_after
            || generation_after.active.is_some()
            || generation.epoch != generation_after.epoch
            || before.ghostdag_data.selected_parent != after.ghostdag_data.selected_parent
            || version != after_version || tip != after_tip
        {
            return Err("terminal receipt changed finalized snapshot/import generation".into());
        }
        Ok(Some((finality, parent, state)))
    }
}

#[cfg(test)]
mod evm_reader_fault_tests;

#[cfg(test)]
mod native_header_fault_tests;

#[cfg(test)]
mod canonicality_fault_tests;

#[cfg(all(test, feature = "evm"))]
mod evm_state_fault_tests;

#[cfg(test)]
mod evm_receipt_fault_tests;

#[cfg(test)]
mod evm_transaction_fault_tests;

#[cfg(test)]
mod evm_logs_fault_tests;

#[cfg(test)]
mod evm_parent_fault_tests;

/// Storage does not retain the original NativeCoverage value, but preserves its
/// local-resource category. Reconstitute that category with the actual store
/// reason, following the existing typed native-reader convention.
fn palw_fp_accounting_reader_result_v1<T>(
    read: kaspa_database::prelude::StoreResult<Option<T>>,
) -> Result<T, kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1<&'static str>> {
    use kaspa_consensus_core::palw_native_resource_v1::{NativeChainStateV1, NativeCoverageV1, NativeDecodeErrorV1 as E};
    match read {
        Ok(Some(state)) => Ok(state),
        Ok(None) => Err(E::Decode("accounting winning carrier state unavailable")),
        Err(kaspa_database::prelude::StoreError::LocalResourceUnavailable(reason)) => {
            Err(E::Resource(NativeCoverageV1::unsupported::<NativeChainStateV1>("accounting winning carrier state", &reason)))
        }
        Err(_) => Err(E::Decode("accounting winning carrier state unreadable")),
    }
}
fn palw_fp_accounting_winner_bytes_v1(
    bytes: Option<&[u8]>,
) -> Result<Option<kaspa_hashes::Hash64>, kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1<&'static str>> {
    bytes
        .map(|bytes| {
            kaspa_hashes::Hash64::try_from(bytes).map_err(|_| {
                kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Decode(
                    "malformed accounting winning carrier index",
                )
            })
        })
        .transpose()
}
#[cfg(test)]
mod accounting_winner_reader_fault_tests {
    use super::*;
    use kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1 as E;
    #[test]
    fn rfc0038_checked_winner_reader_missing_and_failed_state_never_become_absence() {
        assert!(matches!(palw_fp_accounting_reader_result_v1::<()>(Ok(None)), Err(E::Decode(_))));
        for why in [
            kaspa_database::prelude::StoreError::DataInconsistency("corrupt checkpoint".into()),
            kaspa_database::prelude::StoreError::DeserializationError(Box::new(bincode::ErrorKind::Custom(
                "corrupt checkpoint bytes".into(),
            ))),
        ] {
            assert!(matches!(palw_fp_accounting_reader_result_v1::<()>(Err(why)), Err(E::Decode(_))));
        }
        assert!(matches!(
            palw_fp_accounting_reader_result_v1::<()>(Err(kaspa_database::prelude::StoreError::LocalResourceUnavailable(
                "reader native lease refused".into()
            ))),
            Err(E::Resource(_))
        ));
        assert_eq!(palw_fp_accounting_reader_result_v1(Ok(Some(87u64))).unwrap(), 87);
        assert_eq!(palw_fp_accounting_winner_bytes_v1(None).unwrap(), None);
        let winner = kaspa_hashes::Hash64::from_u64_word(87);
        assert_eq!(palw_fp_accounting_winner_bytes_v1(Some(winner.as_byte_slice())).unwrap(), Some(winner));
        for len in [0, 63, 65, 128] {
            assert!(matches!(palw_fp_accounting_winner_bytes_v1(Some(&vec![0; len])), Err(E::Decode(_))));
        }
    }
}

#[cfg(test)]
mod startup_readiness_tests;

#[cfg(test)]
#[test]
fn gc2_sync_missing_active_sidecar_requires_stable_publication_in_both_modes() {
    use crate::model::stores::gc2_bootstrap::recovery::checked_publication;
    use kaspa_consensus_core::errors::consensus::HistoryReadV1 as H;
    for pinned in [false, true] {
        let missing = |importing, paused| gc2_sync_phase_v1(
            Ok(()), paused, importing, true, true,
            || checked_publication(Some(()), None::<BlockHash>, |_, tip| Ok(tip)),
            || if pinned { Err(std::io::ErrorKind::WouldBlock.into()) } else { Ok(()) },
        );
        assert_eq!(missing(true, false).phase, "importing");
        assert_eq!(missing(false, true).phase, "storageHold");
        assert_eq!(missing(false, false).history, Some(H::InvalidData));
        let changed = gc2_sync_observation_guard_v1(7, 8, || Ok(true)).unwrap_err();
        assert_eq!(VirtualStateProcessor::history_read_kind_v1(&changed), H::GenerationChanged);
    }
}
