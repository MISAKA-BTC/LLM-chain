//! Compare a proposed pre-share context against independently selected history.
//! These openings belong to the versioned header/registration adapter. Neither
//! the candidate nor an unversioned close by itself authenticates them.
use super::WorkContext;
use crate::{
    Hash64,
    api::ConsensusApi,
    block::Block,
    blockstatus::BlockStatus,
    config::params::Params,
    hashing::header::hash as header_hash,
    palw_bond_budget_v1::{PalwBudgetClaimRowV1, PalwBudgetVectorV1},
    palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2,
    palw_model_market_v1::moe2::settlement::Moe2ExecSlot,
    palw_state_proof_v1::{PalwProofErrorV1, state_root_of_pinned_header_v1},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::exec_close_carrier::{ExecCloseCarrier, carrier_transaction},
};

pub struct ExecutionAnchorOpening {
    pub block: Hash64,
    pub effective_state: Hash64,
    pub effective_order: Hash64,
}

pub struct PreShareRegistrationOpening {
    pub context_id: Hash64,
    pub registration: Hash64,
    pub slot_key: Hash64,
    pub slot: u64,
    pub reservation: Hash64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AnchorMismatch {
    Anchor,
    Registration,
    Context,
    NativeState,
    /// Required native header or selected-chain/UTXO read is unavailable.
    HistoryUnavailable,
    ViewChanged,
    /// This link cannot be used for the local pre-share decision. It does
    /// not decide eligibility for credit on any other branch.
    NotOnLocalPreShareBranch,
    HeaderIdentity,
    UncommittedChildRoot,
    Reservation,
}

impl ExecutionAnchorOpening {
    fn check_identity(&self, terms: &PreShareRegistrationOpening, work: &WorkContext) -> Result<(), AnchorMismatch> {
        if (work.execution_anchor, work.execution_anchor_state, work.execution_anchor_order)
            != (self.block, self.effective_state, self.effective_order)
        {
            return Err(AnchorMismatch::Anchor);
        }
        if (work.registration_id, work.registration_slot_key, work.exec_slot) != (terms.registration, terms.slot_key, terms.slot) {
            return Err(AnchorMismatch::Registration);
        }
        if work.execution_context_id().ok() != Some(terms.context_id) {
            return Err(AnchorMismatch::Context);
        }
        Ok(())
    }

    /// Check the local holder's pre-share view using a UTXO-valid direct
    /// child of the anchor on the node's current native selected chain.
    /// The selected-parent API may describe legacy GHOSTDAG. It supplies
    /// no evidence that this edge is a GC2 SecurityParent link.
    ///
    /// The caller independently authenticates the versioned registration
    /// opening, effective state/order, and freeze chronology. Credit
    /// verification instead requires branch-relative GC2 header and fold
    /// authority, regardless of whether the branch is the current sink's
    /// ancestor. It must not depend on this local check.
    #[allow(clippy::too_many_arguments)]
    pub fn check_paid_slot_for_local_pre_share(
        &self,
        native: &dyn ConsensusApi,
        selected_child: Hash64,
        terms: &PreShareRegistrationOpening,
        work: &WorkContext,
        params: &Params,
        state: &PalwChainStateV2,
        close: &Block,
    ) -> Result<(), AnchorMismatch> {
        self.check_identity(terms, work)?;
        if work.genesis_hash != params.genesis.hash {
            return Err(AnchorMismatch::Context);
        }
        let opening = LocalPreShareAnchorState::read(native, self.block, selected_child)?;
        // Agreement between the proposed WorkContext and its opening is not
        // authentication. Bind both to the post-anchor root committed by the
        // independently validated child before releasing any EXEC share.
        if self.effective_state != opening.commitment {
            return Err(AnchorMismatch::Anchor);
        }
        let point = opening.verify_state(params, state)?;
        if crate::hashing::header::hash(&close.header) != close.hash() {
            return Err(AnchorMismatch::Registration);
        }
        let merkle = if params.crescendo_activation.is_active(close.header.daa_score) {
            crate::merkle::calc_hash_merkle_root(close.transactions.iter())
        } else {
            crate::merkle::calc_hash_merkle_root_pre_crescendo(close.transactions.iter())
        };
        if merkle != close.header.hash_merkle_root {
            return Err(AnchorMismatch::Registration);
        }
        let receipt = state.tb1_exec_close_receipt(close.hash()).ok_or(AnchorMismatch::Registration)?;
        let (_, registration, _) =
            ExecCloseCarrier::read_accepted_registration(close, &receipt, terms.slot).map_err(|_| AnchorMismatch::Registration)?;
        if registration.key != terms.registration.as_bytes() || registration.target != work.ticket_target {
            return Err(AnchorMismatch::Registration);
        }
        let carrier = carrier_transaction(&close.transactions).map_err(|_| AnchorMismatch::Reservation)?;
        let (_, bound) = ExecCloseCarrier::read_reserved_slot(&close.header, &carrier.payload, terms.slot, terms.reservation)
            .map_err(|_| AnchorMismatch::Reservation)?;
        let row = state.bond_budget().and_then(|budget| budget.claim_row(&terms.reservation)).ok_or(AnchorMismatch::Reservation)?;
        if state.moe3_consumed_slot(terms.reservation).map_err(|_| AnchorMismatch::Reservation)?.is_some() {
            return Err(AnchorMismatch::Reservation);
        }
        check_reserved_claim(terms.reservation, &bound, row, point.daa_score)?;
        opening.view.confirm(native)
    }
}

/// A WorkContext whose registration, reservation and execution anchor were
/// read from the exact accepted GC2 close. This authenticates the anchor;
/// the ordinary admission owner still checks the registered numerical model
/// and the replay subject against these immutable terms.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AnchoredWorkContext {
    work: WorkContext,
    reservation: Hash64,
}
impl AnchoredWorkContext {
    #[allow(clippy::too_many_arguments)]
    pub fn read(
        profile: super::profile::Gc2Profile,
        params: &Params,
        state_after_close: &PalwChainStateV2,
        close: &Block,
        slot: u64,
        reservation: Hash64,
        accepted_child: &super::header::Gc2AcceptedLink,
    ) -> Result<Self, AnchorMismatch> {
        if accepted_child.profile() != profile.id()
            || accepted_child.parent() != close.hash()
            || accepted_child.block() == close.hash()
            || params.genesis.hash != profile.manifest().genesis
        {
            return Err(AnchorMismatch::Anchor);
        }
        let pinned =
            super::header::PinnedGc2Header::read(profile, &close.header, close.hash()).map_err(|_| AnchorMismatch::HeaderIdentity)?;
        let point = state_after_close.last_point().filter(|point| point.block == close.hash()).ok_or(AnchorMismatch::NativeState)?;
        if point.daa_score != close.header.daa_score
            || PalwCommittedOpeningV2::of(state_after_close, params)
                .is_none_or(|opening| opening.committed_root() != accepted_child.parent_palw_commitment())
        {
            return Err(AnchorMismatch::NativeState);
        }
        let merkle = if params.crescendo_activation.is_active(close.header.daa_score) {
            crate::merkle::calc_hash_merkle_root(close.transactions.iter())
        } else {
            crate::merkle::calc_hash_merkle_root_pre_crescendo(close.transactions.iter())
        };
        if merkle != close.header.hash_merkle_root {
            return Err(AnchorMismatch::Registration);
        }
        let receipt = state_after_close.tb1_exec_close_receipt(close.hash()).ok_or(AnchorMismatch::Registration)?;
        let (_, registration, funding) =
            ExecCloseCarrier::read_accepted_registration(close, &receipt, slot).map_err(|_| AnchorMismatch::Registration)?;
        let terms = registration.gc2_terms.ok_or(AnchorMismatch::Registration)?;
        terms.check_profile(profile, &registration).map_err(|_| AnchorMismatch::Registration)?;
        let slot_key = Moe2ExecSlot::consent_ref(registration.key, slot);
        if funding != slot_key {
            return Err(AnchorMismatch::Reservation);
        }
        let carrier = carrier_transaction(&close.transactions).map_err(|_| AnchorMismatch::Reservation)?;
        let (_, bound) = ExecCloseCarrier::read_reserved_slot(&close.header, &carrier.payload, slot, reservation)
            .map_err(|_| AnchorMismatch::Reservation)?;
        let row =
            state_after_close.bond_budget().and_then(|budget| budget.claim_row(&reservation)).ok_or(AnchorMismatch::Reservation)?;
        if state_after_close.moe3_consumed_slot(reservation).map_err(|_| AnchorMismatch::Reservation)?.is_some() {
            return Err(AnchorMismatch::Reservation);
        }
        check_reserved_claim(reservation, &bound, row, point.daa_score)?;
        let work = WorkContext {
            network_id: profile.manifest().network,
            genesis_hash: profile.manifest().genesis,
            protocol_profile: profile.id(),
            original_contract: terms.original_contract,
            registration_id: Hash64::from_bytes(registration.key),
            registration_slot_key: Hash64::from_bytes(slot_key),
            execution_anchor: close.hash(),
            execution_anchor_state: accepted_child.parent_palw_commitment(),
            execution_anchor_order: pinned.effective_order(),
            model_artifact: registration.model_root,
            model_descriptor: terms.model_descriptor,
            rule: terms.rule,
            decoder: terms.decoder,
            runtime_semantics: terms.runtime_semantics,
            input_generator: terms.input_generator,
            prompt: terms.prompt,
            exec_round: registration.preparation,
            exec_slot: slot,
            exec_entropy_commitment: registration.qualified_rounds,
            ticket_target: registration.target,
            resource_envelope: terms.resource_envelope,
            expiry_policy: terms.expiry_policy,
        };
        work.execution_context_id().map_err(|_| AnchorMismatch::Context)?;
        Ok(Self { work, reservation })
    }
    pub fn work(&self) -> &WorkContext {
        &self.work
    }
    pub fn reservation(&self) -> Hash64 {
        self.reservation
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct LocalPreShareView {
    tip: Hash64,
    import_epoch: u64,
}

impl LocalPreShareView {
    fn read(native: &dyn ConsensusApi) -> Result<Self, AnchorMismatch> {
        let (import, stable) = native.pruning_import_status().map_err(|_| AnchorMismatch::HistoryUnavailable)?;
        if !stable || import.active.is_some() || import.utxos_started || import.utxos_imported {
            return Err(AnchorMismatch::HistoryUnavailable);
        }
        Ok(Self { tip: native.get_sink(), import_epoch: import.epoch })
    }

    fn confirm(self, native: &dyn ConsensusApi) -> Result<(), AnchorMismatch> {
        if Self::read(native)? != self {
            return Err(AnchorMismatch::ViewChanged);
        }
        Ok(())
    }
}

/// Root obtained using the current native selected chain for a local
/// holder decision. Keep private so it cannot serve as GC2 credit evidence.
struct LocalPreShareAnchorState {
    anchor: Hash64,
    commitment: Hash64,
    view: LocalPreShareView,
}

impl LocalPreShareAnchorState {
    fn read(native: &dyn ConsensusApi, anchor: Hash64, child: Hash64) -> Result<Self, AnchorMismatch> {
        let view = LocalPreShareView::read(native)?;
        let result = Self::read_at(native, anchor, child, view);
        view.confirm(native)?;
        result
    }

    fn read_at(native: &dyn ConsensusApi, anchor: Hash64, child: Hash64, view: LocalPreShareView) -> Result<Self, AnchorMismatch> {
        for hash in [anchor, child] {
            match native.get_block_status(hash) {
                Some(BlockStatus::StatusUTXOValid) => (),
                Some(BlockStatus::StatusInvalid | BlockStatus::StatusDisqualifiedFromChain) => {
                    return Err(AnchorMismatch::NotOnLocalPreShareBranch);
                }
                _ => return Err(AnchorMismatch::HistoryUnavailable),
            }
        }
        // This is the local node's existing selected-parent relation. It
        // is not a statement about GC2 SecurityParent election.
        if anchor == child
            || native.get_selected_parent_hash(child).map_err(|_| AnchorMismatch::HistoryUnavailable)? != anchor
            || !native.is_chain_ancestor_of(child, view.tip).map_err(|_| AnchorMismatch::HistoryUnavailable)?
        {
            return Err(AnchorMismatch::NotOnLocalPreShareBranch);
        }
        let anchor_header = native.get_header(anchor).map_err(|_| AnchorMismatch::HistoryUnavailable)?;
        let child_header = native.get_header(child).map_err(|_| AnchorMismatch::HistoryUnavailable)?;
        if anchor_header.hash != anchor || header_hash(&anchor_header) != anchor || child_header.hash != child {
            return Err(AnchorMismatch::HeaderIdentity);
        }
        let commitment = state_root_of_pinned_header_v1(&child_header, child).map_err(|error| match error {
            PalwProofErrorV1::HeaderCommitsNoState => AnchorMismatch::UncommittedChildRoot,
            _ => AnchorMismatch::HeaderIdentity,
        })?;
        Ok(Self { anchor, commitment, view })
    }

    fn verify_state<'a>(
        &self,
        params: &Params,
        state: &'a PalwChainStateV2,
    ) -> Result<&'a crate::palw_state_v2::PalwBlockContextV2, AnchorMismatch> {
        let point = state.last_point().filter(|point| point.block == self.anchor).ok_or(AnchorMismatch::NativeState)?;
        if PalwCommittedOpeningV2::of(state, params).is_none_or(|opening| opening.committed_root() != self.commitment) {
            return Err(AnchorMismatch::NativeState);
        }
        Ok(point)
    }
}

fn check_reserved_claim(
    reservation: Hash64,
    bound: &Moe2ExecSlot,
    row: &PalwBudgetClaimRowV1,
    daa: u64,
) -> Result<(), AnchorMismatch> {
    if bound.reservation_key() != reservation
        || row.origin != bound.budget_origin().map_err(|_| AnchorMismatch::Reservation)?
        || row.bond != bound.quote.funding_bond
        || row.model.map(|m| m.0) != Some(bound.quote.model)
        || row.accepted_daa != bound.close_daa
        || !(row.accepted_daa..=bound.quote.deadline).contains(&daa)
        || !row.live
        || !row.open
        || row.consumed != PalwBudgetVectorV1::ZERO
        || row.reserved.claims != 1
    {
        return Err(AnchorMismatch::Reservation);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_model_market_v1::moe2::{Moe2PriceLimits, Moe2QuantityLimits, Moe2WorkerPlan, settlement::Moe2PreDrawQuote},
        palw_state_v2::PalwBondKeyV2,
        tx::TransactionOutpoint,
    };

    use crate::{
        errors::{
            consensus::{ConsensusError, ConsensusResult},
            pruning::PruningImportResult,
        },
        header::Header,
        palw_state_v2::PalwBlockContextV2,
        pruning::PruningImportSessionStateV1,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };

    struct NativeHistory {
        anchor: Header,
        child: Header,
        selected_parent: Hash64,
        child_status: BlockStatus,
        selected_child: bool,
        epoch: AtomicU64,
        reimport_on_child_read: bool,
    }

    impl ConsensusApi for NativeHistory {
        fn get_sink(&self) -> Hash64 {
            Hash64::from_u64_word(8)
        }

        fn pruning_import_status(&self) -> PruningImportResult<(PruningImportSessionStateV1, bool)> {
            Ok((PruningImportSessionStateV1 { epoch: self.epoch.load(Ordering::Relaxed), ..Default::default() }, true))
        }

        fn get_block_status(&self, hash: Hash64) -> Option<BlockStatus> {
            if hash == self.anchor.hash {
                Some(BlockStatus::StatusUTXOValid)
            } else if hash == self.child.hash {
                Some(self.child_status)
            } else {
                None
            }
        }

        fn get_selected_parent_hash(&self, hash: Hash64) -> ConsensusResult<Hash64> {
            (hash == self.child.hash).then_some(self.selected_parent).ok_or(ConsensusError::MissingData(hash))
        }

        fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> ConsensusResult<bool> {
            Ok(self.selected_child && low == self.child.hash && high == self.get_sink())
        }

        fn get_header(&self, hash: Hash64) -> ConsensusResult<Arc<Header>> {
            if hash == self.anchor.hash {
                Ok(Arc::new(self.anchor.clone()))
            } else if hash == self.child.hash {
                if self.reimport_on_child_read {
                    self.epoch.fetch_add(1, Ordering::Relaxed);
                }
                Ok(Arc::new(self.child.clone()))
            } else {
                Err(ConsensusError::MissingData(hash))
            }
        }
    }

    fn anchor_fixture() -> (NativeHistory, Params, PalwChainStateV2) {
        let params = crate::config::params::palw_t12_shipped_params();
        let mut anchor = Header::from_precomputed_hash(Hash64::default(), vec![Hash64::from_u64_word(1)]);
        anchor.daa_score = 4;
        anchor.blue_score = 5;
        anchor.finalize();
        let mut state = PalwChainStateV2::genesis();
        state.set_last_point_for_tests(Some(PalwBlockContextV2 {
            block: anchor.hash,
            daa_score: anchor.daa_score,
            blue_score: anchor.blue_score,
            subsidy: 0,
        }));
        let root = PalwCommittedOpeningV2::of(&state, &params).unwrap().committed_root();
        // An anchor among the raw parents must still be the actual selected parent.
        let mut child = Header::from_precomputed_hash(Hash64::default(), vec![anchor.hash, Hash64::from_u64_word(3)]);
        child.pow_algo_id = crate::palw_heartbeat_v1::PALW_HEARTBEAT_ALGO_ID;
        child.palw_state_root = root;
        child.finalize();
        let history = NativeHistory {
            selected_parent: anchor.hash,
            anchor,
            child,
            selected_child: true,
            child_status: BlockStatus::StatusUTXOValid,
            epoch: AtomicU64::new(1),
            reimport_on_child_read: false,
        };
        (history, params, state)
    }

    #[test]
    fn local_pre_share_anchor_binds_header_identity_and_exact_post_anchor_state() {
        let (mut native, params, state) = anchor_fixture();
        let read = |native: &NativeHistory| LocalPreShareAnchorState::read(native, native.anchor.hash, native.child.hash);
        let opened = read(&native).unwrap();
        assert_eq!(opened.verify_state(&params, &state).unwrap().block, native.anchor.hash);
        native.child.palw_state_root = Hash64::from_u64_word(99);
        assert!(matches!(read(&native), Err(AnchorMismatch::HeaderIdentity)));
        native.child.finalize();
        let opened = read(&native).unwrap();
        assert!(matches!(opened.verify_state(&params, &state), Err(AnchorMismatch::NativeState)));
        native.child.pow_algo_id = crate::pow_layer0::POW_ALGO_ID_KHEAVYHASH;
        native.child.finalize();
        // Its nonzero PALW field is hash-invisible on this algo.
        assert!(matches!(read(&native), Err(AnchorMismatch::UncommittedChildRoot)));
        let hash_without_commitment = native.child.hash;
        native.child.palw_state_root = Hash64::from_u64_word(100);
        native.child.finalize();
        assert_eq!(native.child.hash, hash_without_commitment);
    }

    #[test]
    fn local_pre_share_rejects_a_self_consistent_but_uncommitted_context_root() {
        let (native, params, state) = anchor_fixture();
        let h = Hash64::from_u64_word;
        let mut target = [0; 33];
        target[0] = 1;
        let work = WorkContext {
            network_id: h(1),
            genesis_hash: params.genesis.hash,
            protocol_profile: h(3),
            original_contract: h(4),
            registration_id: h(5),
            registration_slot_key: h(6),
            execution_anchor: native.anchor.hash,
            execution_anchor_state: native.child.palw_state_root,
            execution_anchor_order: h(9),
            model_artifact: h(10),
            model_descriptor: h(11),
            rule: h(12),
            decoder: h(13),
            runtime_semantics: h(14),
            input_generator: h(15),
            prompt: h(16),
            exec_round: h(17),
            exec_slot: 0,
            exec_entropy_commitment: h(18),
            ticket_target: target,
            resource_envelope: h(19),
            expiry_policy: h(20),
        };
        // No registration is installed: a matching authenticated root passes
        // the anchor checks and reaches the separate registration boundary.
        let close = Block::from_header(native.child.clone());
        let check = |work: &WorkContext| {
            let anchor = ExecutionAnchorOpening {
                block: work.execution_anchor,
                effective_state: work.execution_anchor_state,
                effective_order: work.execution_anchor_order,
            };
            let terms = PreShareRegistrationOpening {
                context_id: work.execution_context_id().unwrap(),
                registration: work.registration_id,
                slot_key: work.registration_slot_key,
                slot: work.exec_slot,
                reservation: h(22),
            };
            assert_eq!(anchor.check_identity(&terms, work), Ok(()));
            anchor.check_paid_slot_for_local_pre_share(&native, native.child.hash, &terms, work, &params, &state, &close)
        };
        assert_eq!(check(&work), Err(AnchorMismatch::Registration));
        let changed = WorkContext { execution_anchor_state: h(99), ..work };
        assert_ne!(changed.execution_anchor_state, native.child.palw_state_root);
        assert_eq!(check(&changed), Err(AnchorMismatch::Anchor));
    }

    #[test]
    fn local_pre_share_anchor_requires_the_utxo_valid_native_selected_child() {
        let (mut native, _, _) = anchor_fixture();
        let read = |native: &NativeHistory| LocalPreShareAnchorState::read(native, native.anchor.hash, native.child.hash);
        native.selected_parent = native.child.direct_parents()[1];
        assert!(native.child.direct_parents().contains(&native.anchor.hash));
        assert!(matches!(read(&native), Err(AnchorMismatch::NotOnLocalPreShareBranch)));
        native.selected_parent = native.anchor.hash;
        native.selected_child = false;
        assert!(matches!(read(&native), Err(AnchorMismatch::NotOnLocalPreShareBranch)));
        // The same bytes still open the pinned child. A future GC2 branch
        // verifier needs its own authenticated SecurityParent edge.
        assert_eq!(state_root_of_pinned_header_v1(&native.child, native.child.hash), Ok(native.child.palw_state_root));
        native.selected_child = true;
        native.child_status = BlockStatus::StatusUTXOPendingVerification;
        assert!(matches!(read(&native), Err(AnchorMismatch::HistoryUnavailable)));
        native.child_status = BlockStatus::StatusUTXOValid;
        native.reimport_on_child_read = true;
        assert!(matches!(read(&native), Err(AnchorMismatch::ViewChanged)));
    }

    #[test]
    fn pre_share_context_requires_the_same_anchor_order_and_contract() {
        let h = Hash64::from_u64_word;
        let mut target = [0; 33];
        target[0] = 1;
        let work = WorkContext {
            network_id: h(1),
            genesis_hash: h(2),
            protocol_profile: h(3),
            original_contract: h(4),
            registration_id: h(5),
            registration_slot_key: h(6),
            execution_anchor: h(7),
            execution_anchor_state: h(8),
            execution_anchor_order: h(9),
            model_artifact: h(10),
            model_descriptor: h(11),
            rule: h(12),
            decoder: h(13),
            runtime_semantics: h(14),
            input_generator: h(15),
            prompt: h(16),
            exec_round: h(17),
            exec_slot: 0,
            exec_entropy_commitment: h(18),
            ticket_target: target,
            resource_envelope: h(19),
            expiry_policy: h(20),
        };
        let anchor = ExecutionAnchorOpening { block: h(7), effective_state: h(8), effective_order: h(9) };
        let terms = PreShareRegistrationOpening {
            context_id: work.execution_context_id().unwrap(),
            registration: h(5),
            slot_key: h(6),
            slot: 0,
            reservation: h(22),
        };
        assert_eq!(anchor.check_identity(&terms, &work), Ok(()));
        for changed in [
            WorkContext { execution_anchor: h(99), ..work },
            WorkContext { execution_anchor_state: h(99), ..work },
            WorkContext { execution_anchor_order: h(99), ..work },
        ] {
            assert_eq!(anchor.check_identity(&terms, &changed), Err(AnchorMismatch::Anchor));
        }
        assert_eq!(
            anchor.check_identity(&terms, &WorkContext { registration_slot_key: h(99), ..work }),
            Err(AnchorMismatch::Registration)
        );
        assert_eq!(anchor.check_identity(&terms, &WorkContext { runtime_semantics: h(99), ..work }), Err(AnchorMismatch::Context));
    }

    #[test]
    fn pre_share_reservation_must_remain_live_at_the_execution_anchor() {
        let h = Hash64::from_u64_word;
        let quote = Moe2PreDrawQuote {
            funding_bond: PalwBondKeyV2(TransactionOutpoint::new(h(1), 0)),
            model: h(2),
            artifact_root: h(3),
            policy: h(4),
            quote_anchor: h(5),
            valid_from: 5,
            deadline: 15,
            limits: Moe2QuantityLimits {
                max_reward: 10,
                max_purchase_sompi: 3,
                min_out: 1,
                max_purchase_units: 4,
                max_lp_sompi: 2,
                max_lp_units: 2,
            },
            plan: Moe2WorkerPlan::Moe3Atoms,
            price_limits: Moe2PriceLimits { max_output_slippage_bps: 10, max_purchase_impact_bps: 10 },
        };
        let bound = Moe2ExecSlot { registration: h(6).as_bytes(), slot: 1, close: h(7), close_daa: 10, quote };
        let key = bound.reservation_key();
        let row = PalwBudgetClaimRowV1 {
            bond: quote.funding_bond,
            model: Some((quote.model, 1)),
            accepted_daa: 10,
            reuse_not_before: 16,
            reserved: PalwBudgetVectorV1 { claims: 1, ..PalwBudgetVectorV1::ZERO },
            consumed: PalwBudgetVectorV1::ZERO,
            open: true,
            in_window: true,
            live: true,
            origin: bound.budget_origin().unwrap(),
            liability_sompi: 5,
        };
        assert_eq!(check_reserved_claim(key, &bound, &row, 15), Ok(()));
        let other = Moe2ExecSlot { close: h(99), ..bound };
        assert_eq!(check_reserved_claim(other.reservation_key(), &bound, &row, 10), Err(AnchorMismatch::Reservation));
        assert_eq!(check_reserved_claim(other.reservation_key(), &other, &row, 10), Err(AnchorMismatch::Reservation));
        assert_eq!(check_reserved_claim(key, &bound, &row, 16), Err(AnchorMismatch::Reservation));
        assert_eq!(
            check_reserved_claim(key, &bound, &PalwBudgetClaimRowV1 { open: false, ..row }, 10),
            Err(AnchorMismatch::Reservation)
        );
    }
}
