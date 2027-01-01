//! Strict execution-history owner. Raw GHOSTDAG remains available to difficulty
//! and timing; version-three semantic history is read only from real accepted
//! folds. Absence/capacity faults are pending, never legacy-parent fallbacks.
mod tb1_acceptance;

use super::*;
use crate::model::stores::gc2_ledger::{DbGc2LedgerStore, Gc2VirtualPublication};
use kaspa_consensus_core::{
    palw_gc2::{
        header::{Gc2AcceptedLink, PinnedGc2Header, SecurityParentFold},
        order::EffectiveAcceptanceOrder,
        profile::Gc2Profile,
    },
    palw_native_resource_v1::{NativeCoverageV1, NativeDemandLeaseV1},
};

fn pending(why: impl AsRef<str>) -> NativeCoverageV1 {
    NativeCoverageV1::unsupported::<VirtualStateProcessor>("GC2 execution history", why.as_ref())
}

// Disqualified bodies retain their normal revalidation path. A prior
// accepted status, missing body or invalid block never grants a new fold.
pub(super) fn may_execute_without_delta(status: kaspa_consensus_core::blockstatus::BlockStatus) -> bool {
    use kaspa_consensus_core::blockstatus::BlockStatus::*;
    matches!(status, StatusUTXOPendingVerification | StatusDisqualifiedFromChain)
}

#[cfg(test)]
#[test]
fn missing_gc2_utxo_history_cannot_reenter_payment_execution() {
    use kaspa_consensus_core::blockstatus::BlockStatus::*;
    for status in [StatusUTXOValid, StatusInvalid, StatusHeaderOnly] {
        assert!(!may_execute_without_delta(status));
    }
    assert!(may_execute_without_delta(StatusUTXOPendingVerification));
    assert!(may_execute_without_delta(StatusDisqualifiedFromChain));
}

pub(super) struct LedgerChainPathV1 {
    pub(super) path: ChainPath,
    pub(super) _owner: Option<NativeDemandLeaseV1>,
}
impl LedgerChainPathV1 {
    pub(super) fn into_limited_path(mut self, added_limit: Option<usize>) -> ChainPath {
        if let Some(limit) = added_limit {
            self.path.added.truncate(limit);
        }
        self.path
    }
}
impl std::ops::Deref for LedgerChainPathV1 {
    type Target = ChainPath;
    fn deref(&self) -> &Self::Target {
        &self.path
    }
}

impl VirtualStateProcessor {
    // Only a missing physical row permits reconstruction. A decode or
    // storage failure remains a local fault. None is first execution on
    // the forward leg and is never returned for an accepted GC2 step.
    pub(super) fn walk_utxo_step_v1(
        &self, stores: &VirtualStores, overlay: &UtxoDiff, current: BlockHash, reverse: bool,
    ) -> Result<Option<(Arc<UtxoDiff>, Option<NativeDemandLeaseV1>)>, PalwLocalTransitionFaultV1> {
        let missing = match self.utxo_diffs_store.get(current) {
            Ok(step) => return Ok(Some((step, None))),
            Err(error @ StoreError::KeyNotFound(_)) => error,
            Err(error) => return Err(self.gc2_wake.read_fault(error)),
        };
        let status = self.statuses_store.read().get(current).map_err(|e| self.gc2_wake.read_fault(e))?;
        if !reverse && may_execute_without_delta(status) {
            return Ok(None);
        }
        let header = self.headers_store.get_header(current).map_err(|e| self.gc2_wake.read_fault(e))?;
        if self.native_redemption_params_v33.isolated_gc2_profile_at(header.daa_score).is_none() {
            if !reverse && header.version != kaspa_consensus_core::header::GC2_HEADER_VERSION {
                return Ok(None);
            }
        } else if status == StatusUTXOValid {
            let recovered = self.replay_gc2_walk_step_v1(&stores.utxo_set, overlay, current, reverse)
                .map_err(|e| self.gc2_wake.history_fault(e))?;
            if recovered.is_some() {
                return Ok(recovered);
            }
        }
        Err(self.gc2_wake.read_fault(missing))
    }

    pub(super) fn prepare_gc2_accepted_link_v1(
        &self, header: &Header, ctx: &UtxoProcessingContext<'_>,
        parent: Option<&kaspa_consensus_core::palw_native_resource_v1::NativeChainStateV1>,
        selected_utxos: &impl UtxoView,
        next: Option<&kaspa_consensus_core::palw_state_v2::PalwChainStateV2>,
    ) -> Result<Option<crate::model::stores::gc2_ledger::PreparedGc2AcceptedLinkV2>, RuleError> {
        use crate::model::stores::gc2_ledger::PreparedGc2AcceptedLinkV2;
        let profile = self.native_redemption_params_v33.isolated_gc2_profile_at(header.daa_score);
        ctx.require_gc2_order_v1(profile.map(|p| p.id())).map_err(RuleError::LocalNativeCapacityUnavailable)?;
        let Some(profile) = profile else { return Ok(None) };
        let order = ctx.gc2_order().ok_or_else(|| RuleError::LocalNativeCapacityUnavailable(pending("actual fold lost GC2 order")))?;
        let adoption=self.gc2_verified_bootstrap_v1(profile).map_err(|e|RuleError::LocalNativeCapacityUnavailable(pending(e.to_string())))?;
        if adoption.profile_id()!=profile.id() || adoption.commitments()!=&profile.manifest().bootstrap{
            return Err(RuleError::LocalNativeCapacityUnavailable(pending("GC2 verified native adoption differs from manifest")));
        }
        if !self.gc2_is_chain_ancestor_inner_checked_v1(adoption.commitments().block,order.security_parent())
            .map_err(|why|RuleError::LocalNativeCapacityUnavailable(pending(why.to_string())))?{
            return Err(RuleError::InvalidGc2Header("GC2 SecurityParent does not descend from adopted checkpoint".into()));
        }
        let parent = parent.ok_or_else(|| RuleError::LocalNativeCapacityUnavailable(pending("actual fold lost native parent")))?;
        if parent.last_point().map(|p| p.block) != Some(order.security_parent()) {
            return Err(RuleError::LocalNativeCapacityUnavailable(pending("actual fold parent and SecurityParent differ")));
        }
        parent.check_gc2_configured_state(&self.native_redemption_params_v33)
            .map_err(|e| RuleError::LocalNativeCapacityUnavailable(pending(e.to_string())))?;
        if header.pow_algo_id == kaspa_consensus_core::pow_layer0::POW_ALGO_ID_TB1_CONTROL_V1 {
            use kaspa_consensus_core::palw_tb1::carriage_block;
            let txs = self.block_transactions_store.get(header.hash)
                .map_err(|e| RuleError::LocalNativeCapacityUnavailable(pending(e.to_string())))?;
            let history = super::super::private_tb1_close::CloseHistory(self, Some(parent));
            let params = &self.native_redemption_params_v33;
            carriage_block::prepare(params, parent, &history, header, &txs, |p|selected_utxos.get(p))
                .and_then(|candidate|candidate.verify_fold(params, candidate.authority(), header, &SecurityParentFold {
                    order, parent_palw_commitment: self.palw_committed_root_v1(parent),
                    utxo_commitment: ctx.multiset_hash.clone().finalize(), acceptance: &ctx.mergeset_acceptance_data,
                }))
                .map_err(|e|match e.kind(){
                    std::io::ErrorKind::InvalidData => RuleError::InvalidGc2Header(e.to_string()),
                    _=>RuleError::LocalNativeCapacityUnavailable(pending(e.to_string())),
                })?;
        }
        let pinned = PinnedGc2Header::read(profile, header, header.hash).map_err(|e| RuleError::InvalidGc2Header(format!("{e:?}")))?;
        let link = pinned.bind_accepted_fold(&SecurityParentFold {
            order, parent_palw_commitment: self.palw_committed_root_v1(parent),
            utxo_commitment: ctx.multiset_hash.clone().finalize(), acceptance: &ctx.mergeset_acceptance_data,
        }).map_err(|e| RuleError::InvalidGc2Header(format!("actual GC2 acceptance differs: {e:?}")))?;
        if self.native_redemption_params_v33.palw_tb1_carriage.is_some_and(|r| r.per_edge()) {
            self.check_tb1_parent_acceptance_v1(header, link, &ctx.mergeset_acceptance_data, parent, selected_utxos, next)?;
        }
        PreparedGc2AcceptedLinkV2::from_actual_fold(&link, parent, &self.native_redemption_params_v33)
            .map(Some).map_err(|e| RuleError::LocalNativeCapacityUnavailable(pending(e.to_string())))
    }

    pub(crate) fn gc2_effective_order(
        &self,
        profile: Gc2Profile,
        security_parent: BlockHash,
        raw_parents: &[BlockHash],
    ) -> Result<EffectiveAcceptanceOrder, NativeCoverageV1> {
        self.gc2_effective_order_inner_checked_v1(profile, security_parent, raw_parents).map_err(|error| pending(error.to_string()))
    }

    fn gc2_palw_inner_root_at_v1(&self, block: BlockHash) -> Result<Hash64, NativeCoverageV1> {
        self.gc2_palw_inner_root_checked_v1(block).map_err(|error| pending(error.to_string()))
    }

    pub(crate) fn gc2_accepted_link_at_v1(&self, block: BlockHash) -> Result<Gc2AcceptedLink, NativeCoverageV1> {
        self.gc2_accepted_link_inner_checked_v1(block).map_err(|error| pending(error.to_string()))
    }

    /// Historical legacy blocks use their original rule explicitly. A v3
    /// header cannot reach this branch merely because its sidecar is absent.
    pub(crate) fn gc2_security_parent_at_v1(&self, block: BlockHash) -> Result<BlockHash, NativeCoverageV1> {
        self.gc2_security_parent_inner_checked_v1(block).map_err(|error| pending(error.to_string()))
    }

    pub(crate) fn gc2_is_chain_ancestor_of_v1(&self, low: BlockHash, high: BlockHash) -> Result<bool, NativeCoverageV1> {
        self.gc2_is_chain_ancestor_inner_checked_v1(low, high).map_err(|error| pending(error.to_string()))
    }

    /// One bounded semantic path for UTXO, PALW journals, EVM heads and retained
    /// history. Returned arrays retain their allocation reservation.
    pub(super) fn ledger_chain_path_v1(&self, from: BlockHash, to: BlockHash) -> Result<LedgerChainPathV1, NativeCoverageV1> {
        self.gc2_chain_path_inner_v1(from, to, false)
    }

    /// Tip repair, templates and snapshot fallback must not evict the
    /// canonical transition's journal (or each other's suspended walk).
    pub(super) fn gc2_repair_path_v1(&self, from: BlockHash, to: BlockHash) -> Result<LedgerChainPathV1, NativeCoverageV1> {
        if self.native_redemption_params_v33.isolated_gc2_profile().is_none() {
            return self.ledger_chain_path_v1(from, to);
        }
        self.gc2_reader_delta_v1(None, from, to, None).map_err(|e| {
            if e.get_ref().is_some_and(|x| x.is::<super::gc2_history_checked_v1::HistoricalPathTooLong>()) {
                self.request_gc2_resolution();
            }
            pending(e.to_string())
        })
    }

    /// A candidate declaration only plans forward validation. It does not
    /// create an accepted link, state or credit. Every right-hand block must
    /// pass the actual ordinary UTXO/PALW fold before publication.
    pub(super) fn gc2_validation_chain_path_v1(&self, from: BlockHash, to: BlockHash) -> Result<LedgerChainPathV1, NativeCoverageV1> {
        self.gc2_chain_path_inner_v1(from, to, true)
    }

    pub(super) fn gc2_declared_parent_v1(&self, block: BlockHash) -> Result<BlockHash, NativeCoverageV1> {
        self.gc2_declared_parent_inner_checked_v1(block).map_err(|error| pending(error.to_string()))
    }

    fn gc2_chain_path_inner_v1(&self, from: BlockHash, to: BlockHash, candidate: bool) -> Result<LedgerChainPathV1, NativeCoverageV1> {
        self.gc2_transition_path_v1(from,to,candidate).map_err(|error| pending(error.to_string()))
    }

    /// Storage-only resolution avoids recursively entering the PALW reader.
    /// The full template entry below also authenticates the same native state.
    pub(super) fn gc2_virtual_ledger_tip_v1(&self, state: &VirtualState) -> Result<BlockHash, NativeCoverageV1> {
        self.gc2_virtual_ledger_tip_store_v1(state).map_err(|e| pending(e.to_string()))
    }

    pub(super) fn gc2_virtual_ledger_tip_store_v1(
        &self, state: &VirtualState,
    ) -> kaspa_database::prelude::StoreResult<BlockHash> {
        let invalid = |why: &str| kaspa_database::prelude::StoreError::DataInconsistency(why.into());
        let store = DbGc2LedgerStore::new(self.db.clone());
        let row = store.virtual_record()?;
        let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile_at(state.daa_score) else {
            if row.is_some() {
                return Err(invalid("GC2 sidecar exists without an active local profile"));
            }
            return Ok(state.ghostdag_data.selected_parent);
        };
        let row = row.ok_or_else(|| invalid("active GC2 virtual has no execution sidecar"))?;
        row.check_view(profile, state)?;
        let actual = self.utxo_multisets_store.get(row.ledger_tip)?.finalize();
        if actual != row.parent_utxo_commitment {
            return Err(invalid("GC2 virtual parent UTXO commitment mismatch"));
        }
        let parent_header = self.headers_store.get_header(row.ledger_tip)?;
        super::gc2_history_checked_v1::check_history_header_v1(&parent_header, row.ledger_tip)
            .map_err(|e| kaspa_database::prelude::StoreError::DataInconsistency(e.to_string()))?;
        if parent_header.utxo_commitment != actual {
            return Err(invalid("GC2 virtual parent multiset differs from the selected header"));
        }
        let evm = if row.ledger_tip != self.genesis.hash && parent_header.daa_score >= self.evm_activation_daa_score {
            let execution = self.evm_header_store.get(row.ledger_tip)?;
            let root = execution.commitment_root();
            if root != parent_header.evm_commitment_root {
                return Err(invalid("GC2 parent EVM header differs from executed result"));
            }
            root
        } else {
            Hash64::default()
        };
        if evm != row.parent_evm_commitment {
            return Err(invalid("GC2 virtual parent EVM commitment mismatch"));
        }
        Ok(row.ledger_tip)
    }

    pub(crate) fn gc2_template_security_parent(&self, state: &VirtualState) -> Result<BlockHash, NativeCoverageV1> {
        if self.gc2_replay_pending_v1() {
            return Err(pending("GC2 template awaits reopened publication history"));
        }
        let parent = self.gc2_virtual_ledger_tip_v1(state)?;
        let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile_at(state.daa_score) else { return Ok(parent) };
        let params = self.palw_state_params_v2.as_ref().ok_or_else(|| pending("GC2 has no native state params"))?;
        let (point, native) = self
            .palw_v2_reader_state(params)
            .map_err(|e| pending(e.to_string()))?
            .ok_or_else(|| pending("GC2 selected native state is missing"))?;
        let row = DbGc2LedgerStore::new(self.db.clone())
            .virtual_record()
            .map_err(|e| pending(e.to_string()))?
            .ok_or_else(|| pending("GC2 virtual sidecar disappeared"))?;
        if point != parent
            || native.last_point().map(|p| p.block) != Some(parent)
            || self.palw_committed_root_v1(&native) != row.parent_palw_commitment
        {
            return Err(pending("GC2 virtual, native state and parent roots are not the same point"));
        }
        native.check_gc2_configured_state(&self.native_redemption_params_v33).map_err(|e| pending(e.to_string()))?;
        Ok(parent)
    }

    pub(super) fn gc2_virtual_sidecar_v1(&self) -> Result<Option<Gc2VirtualPublication>, NativeCoverageV1> {
        DbGc2LedgerStore::new(self.db.clone()).virtual_record().map_err(|e| pending(e.to_string()))
    }
}
