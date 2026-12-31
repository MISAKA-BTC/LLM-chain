//! Branch-owned TB1 preparation, close and certificate admission. Private publications without a native
//! preparation remain readable by the legacy off-chain observer.
use super::{VirtualStateProcessor, processor::PalwLocalTransitionFaultV1};
use crate::{
    errors::RuleError,
    model::{
        services::reachability::ReachabilityService,
        stores::{acceptance_data::AcceptanceDataStoreReader, ghostdag::GhostdagStoreReader, headers::HeaderStoreReader},
    },
};
use kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::observed_joint;
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    block::Block,
    coinbase::{coinbase_payload_extra_data, palw_coinbase_marker},
    errors::consensus::{ConsensusError, ConsensusResult},
    header::Header,
    palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, Qf1TerminalUpdate},
    palw_tb1::{
        exec_close_carrier::ExecCloseCarrier,
        freeze::Tb1MiningPurpose,
        moe2_exec_close::{VerifiedMoe2ExecClose, verify_exec_close_with_rules},
        publication::{
            BranchPublicationGate, ExecCertificateReference, PanelCertificateReference, PreparedMiningRound, PublicationLimits,
            PublicationView, SelectedHolderFreeze, verify_prepared_exec_certificate, verify_retained_panel_certificate,
        },
        qualification::QualifiedExecPanel,
    },
    trusted::ExternalGhostdagData,
};
use std::sync::Arc;

struct CloseHistory<'a>(&'a VirtualStateProcessor, Option<&'a PalwChainStateV2>);

fn history_store_error(block: Hash64, error: kaspa_database::prelude::StoreError, missing: ConsensusError) -> ConsensusError {
    match error {
        kaspa_database::prelude::StoreError::KeyNotFound(_) => missing,
        other => ConsensusError::GeneralOwned(format!("reading TB1 history at {block}: {other}")),
    }
}

// Read immutable rows at exactly one block hash. Keep the serial
// precedence (including a pruned header) even if the body arrives first.
// Do not install into another pool while holding a caller's history view.
fn history_pair<H: Send, B: Send, E: Send>(
    pool: &rayon::ThreadPool,
    header: impl FnOnce() -> Result<H, E> + Send,
    body: impl FnOnce() -> Result<B, E> + Send,
) -> Result<(H, B), E> {
    if pool.current_num_threads() < 2 || pool.current_thread_index().is_none() {
        return Ok((header()?, body()?));
    }
    let (h, b) = rayon::join(header, body);
    Ok((h?, b?))
}

impl CloseHistory<'_> {
    fn retained_body(&self, block: Hash64) -> ConsensusResult<Block> {
        let state = self.1.ok_or(ConsensusError::BlockNotFound(block))?;
        state
            .qf1_retained_source_body(block)
            .map_err(|e| ConsensusError::GeneralOwned(e.to_string()))?
            .ok_or(ConsensusError::BlockNotFound(block))
    }
}

impl ConsensusApi for CloseHistory<'_> {
    fn palw_tb1_batch_parent_stable(
        &self,
        tip: Hash64,
        parent: Hash64,
        close: Hash64,
        purpose: kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose,
    ) -> std::io::Result<bool> {
        use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose;
        let state = self
            .1
            .filter(|s| s.last_point().is_some_and(|p| p.block == tip))
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "unbound TB1 history parent"))?;
        if !self.0.gc2_is_chain_ancestor_checked_v1(parent, tip)? {
            return Ok(false);
        }
        match purpose {
            RecoveryPurpose::Role => self.0.tb1_recovery_anchor_at_parent(parent, close).map(|(_, stable)| stable),
            RecoveryPurpose::Exec | RecoveryPurpose::Panel => self.0.tb1_mining_batch_parent_stable(state, parent, close),
        }
    }

    fn palw_tb1_read_schedule_state(
        &self,
        tip: Hash64,
        block: Hash64,
        visit: &mut dyn FnMut(&PalwChainStateV2) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        self.0.palw_read_schedule_state_checked_v2(tip, block, visit)
    }

    fn palw_gc2_visit_shared_vss_payments(
        &self,
        tip: Hash64,
        slot: Hash64,
        terms: &kaspa_consensus_core::palw_state_v2::gc2_dealer_funding::FundingTerms,
        visit: &mut dyn FnMut(kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::Gc2StagePayment) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let params = &self.0.native_redemption_params_v33;
        if let Some(state) = self.1
            && state.last_point().is_some_and(|p| p.block == tip)
        {
            return state.visit_shared_vss_payments(params, tip, slot, terms, visit);
        }
        let owner = self.0.palw_historical_state_checked_v1(tip)?;
        let result = owner.state().visit_shared_vss_payments(params, tip, slot, terms, visit);
        self.0.check_palw_historical_state_v1(&owner)?;
        result
    }
    fn palw_gc2_paid_vss_action_v1(
        &self,
        tip: Hash64,
        accepting: Hash64,
        source: Hash64,
        tx: Hash64,
        slot: Hash64,
        reservation: Hash64,
        phase: u8,
    ) -> std::io::Result<bool> {
        if let Some(state) = self.1
            && state.last_point().is_some_and(|p| p.block == tip)
        {
            return kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::paid_vss_action(
                state,
                accepting,
                source,
                tx,
                slot,
                reservation,
                phase,
            );
        }
        let owner = self.0.palw_historical_state_checked_v1(tip)?;
        let result = kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::paid_vss_action(
            owner.state(),
            accepting,
            source,
            tx,
            slot,
            reservation,
            phase,
        );
        self.0.check_palw_historical_state_v1(&owner)?;
        result
    }
    fn palw_gc2_read_parent_state_v1(
        &self,
        tip: Hash64,
        child: Hash64,
        visit: &mut dyn FnMut(&kaspa_consensus_core::palw_state_v2::PalwChainStateV2) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        self.0.gc2_read_parent_state_v1(tip, child, visit)
    }
    fn palw_gc2_original_receipt(
        &self,
        close: Hash64,
        claim: Hash64,
    ) -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::publication::gc2::SelectedOriginalReceipt>> {
        let mut receipt = None;
        self.palw_gc2_read_parent_state_v1(close, close, &mut |state| {
            receipt = state.gc2_selected_original_receipt(claim)?;
            Ok(())
        })?;
        Ok(receipt)
    }

    fn palw_gc2_check_panel_origin_v2(
        &self,
        tip: Hash64,
        origin: &kaspa_consensus_core::palw_state_v2::gc2_panel_v2::PanelEnrollmentOriginV2,
    ) -> std::io::Result<()> {
        self.0.gc2_check_panel_origin_v2(tip, origin)
    }
    fn palw_gc2_checked_ancestor_v1(&self, low: Hash64, high: Hash64) -> std::io::Result<bool> {
        self.0.gc2_is_chain_ancestor_checked_v1(low, high)
    }
    fn palw_with_gc2_acceptance_v1(
        &self,
        block: Hash64,
        limits: kaspa_consensus_core::palw_gc2::profile::HistoryLimits,
        visit: &mut dyn FnMut(&kaspa_consensus_core::acceptance_data::AcceptanceData) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        self.0
            .acceptance_data_store
            .with_gc2_acceptance_v1(block, limits, |data| visit(data))
            .map_err(crate::consensus::reader_store_io_error)?
    }

    fn palw_schedule_plan_blue_at(&self, parent: Hash64, anchor: Hash64) -> std::io::Result<Option<u64>> {
        match self.1 {
            Some(state) => state.schedule_plan_blue_at(parent, anchor),
            None => Ok(None),
        }
    }

    fn palw_schedule_plan_acceptance(
        &self,
        anchor: Hash64,
    ) -> std::io::Result<Option<kaspa_consensus_core::palw_state_v2::exec_carrier::history::ScheduleAcceptance>> {
        match self.1 {
            Some(state) => state.retained_schedule_plans(anchor),
            None => Ok(None),
        }
    }

    fn palw_schedule_acceptance(
        &self,
        block: Hash64,
    ) -> std::io::Result<Option<kaspa_consensus_core::palw_state_v2::exec_carrier::history::ScheduleAcceptance>> {
        match self.1 {
            Some(state) => state.retained_schedule_acceptance(block),
            None => Ok(None),
        }
    }

    fn palw_schedule_mass_parameters(
        &self,
    ) -> std::io::Result<kaspa_consensus_core::palw_native_carriage_v22::NativeCarriageMassParamsV22> {
        Ok(kaspa_consensus_core::palw_native_carriage_v22::NativeCarriageMassParamsV22::from_consensus_params(
            &self.0.native_redemption_params_v33,
        ))
    }

    fn get_block(&self, block: Hash64) -> ConsensusResult<Block> {
        let local =
            history_pair(&self.0.thread_pool, || self.0.headers_store.get_header(block), || self.0.qf1_source_transactions(block))
                .map(|(header, txs)| Block::from_arcs(header, txs));
        match local {
            Ok(body) => Ok(body),
            Err(kaspa_database::prelude::StoreError::KeyNotFound(_)) => self.retained_body(block),
            Err(error) => Err(ConsensusError::GeneralOwned(format!("reading TB1 block {block}: {error}"))),
        }
    }

    fn palw_schedule_rate_clock_ms(
        &self,
        parent: Hash64,
        daa: u64,
    ) -> Result<Option<u64>, kaspa_consensus_core::palw_state_v2::exec_carrier::LookupError> {
        self.0.exec_schedule_policy_at(daa).map(|policy| self.0.exec_rate_clock_ms(parent, &policy)).transpose()
    }

    fn get_block_acceptance_data(&self, block: Hash64) -> ConsensusResult<Arc<kaspa_consensus_core::acceptance_data::AcceptanceData>> {
        self.0.acceptance_data_store.get(block).map_err(|e| history_store_error(block, e, ConsensusError::MissingData(block)))
    }

    fn get_header(&self, block: Hash64) -> ConsensusResult<Arc<Header>> {
        match self.0.headers_store.get_header(block) {
            Err(kaspa_database::prelude::StoreError::KeyNotFound(_)) => {
                self.retained_body(block).map(|body| body.header).map_err(|e| match e {
                    ConsensusError::BlockNotFound(hash) => ConsensusError::HeaderNotFound(hash),
                    other => other,
                })
            }
            other => other.map_err(|e| history_store_error(block, e, ConsensusError::HeaderNotFound(block))),
        }
    }

    fn get_header_blue_score(&self, block: Hash64) -> ConsensusResult<u64> {
        match self.0.headers_store.get_blue_score(block) {
            Err(kaspa_database::prelude::StoreError::KeyNotFound(_)) => self.get_header(block).map(|h| h.blue_score),
            other => other.map_err(|e| history_store_error(block, e, ConsensusError::HeaderNotFound(block))),
        }
    }

    fn get_tb1_ready_transactions(
        &self,
        block: Hash64,
        blue_score: u64,
    ) -> ConsensusResult<kaspa_consensus_core::block::BlockTransactionsV3> {
        let body = self.get_block(block)?;
        if body.header.blue_score != blue_score {
            return Err(ConsensusError::HeaderNotFound(block));
        }
        Ok(body.transactions)
    }

    fn get_selected_parent_hash(&self, block: Hash64) -> ConsensusResult<Hash64> {
        self.0.gc2_security_parent_at_v1(block).map_err(|e| ConsensusError::GeneralOwned(e.to_string()))
    }

    fn get_ghostdag_data(&self, block: Hash64) -> ConsensusResult<ExternalGhostdagData> {
        self.0
            .ghostdag_store
            .get_data(block)
            .map(|data| (&*data).into())
            .map_err(|e| history_store_error(block, e, ConsensusError::MissingData(block)))
    }

    fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> ConsensusResult<bool> {
        self.0.gc2_is_chain_ancestor_of_v1(low, high).map_err(|e| ConsensusError::GeneralOwned(e.to_string()))
    }

    fn palw_coinbase_commits_to(&self, chain: [u8; 64], block: Hash64, expected: &[u8; 64]) -> ConsensusResult<bool> {
        if chain != self.0.palw_network_domain_v2().as_bytes() {
            return Ok(false);
        }
        Ok(self.palw_coinbase_commitment(block)?.as_ref() == Some(expected))
    }

    fn palw_coinbase_commitment(&self, block: Hash64) -> ConsensusResult<Option<[u8; 64]>> {
        let body = self.get_block(block)?;
        let tx = body.transactions.first().ok_or(ConsensusError::MissingData(block))?;
        self.0.coinbase_manager.palw_coinbase_commitment(&tx.payload).map_err(|error| ConsensusError::GeneralOwned(error.to_string()))
    }
}

/// Producer-only view of the literal unsaved candidate. It supplies no
/// BlockStatus or accepted-link authority; all historical reads still use
/// the parent's native stores. The enclosing disposable fold is never committed.
struct CandidateCloseHistory<'a> {
    base: CloseHistory<'a>,
    parent: Hash64,
    candidate: &'a Block,
    ghostdag: Option<&'a crate::model::stores::ghostdag::GhostdagData>,
}
impl ConsensusApi for CandidateCloseHistory<'_> {
    fn palw_tb1_read_schedule_state(
        &self,
        tip: Hash64,
        block: Hash64,
        visit: &mut dyn FnMut(&PalwChainStateV2) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        if tip == self.candidate.hash() || block == self.candidate.hash() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "prospective candidate is not an accepted scheduling anchor",
            ));
        }
        self.base.palw_tb1_read_schedule_state(tip, block, visit)
    }

    fn palw_gc2_visit_shared_vss_payments(
        &self,
        tip: Hash64,
        slot: Hash64,
        terms: &kaspa_consensus_core::palw_state_v2::gc2_dealer_funding::FundingTerms,
        visit: &mut dyn FnMut(kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::Gc2StagePayment) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        self.base.palw_gc2_visit_shared_vss_payments(tip, slot, terms, visit)
    }
    fn palw_gc2_paid_vss_action_v1(
        &self,
        tip: Hash64,
        accepting: Hash64,
        source: Hash64,
        tx: Hash64,
        slot: Hash64,
        reservation: Hash64,
        phase: u8,
    ) -> std::io::Result<bool> {
        self.base.palw_gc2_paid_vss_action_v1(tip, accepting, source, tx, slot, reservation, phase)
    }
    fn palw_gc2_read_parent_state_v1(
        &self,
        tip: Hash64,
        child: Hash64,
        visit: &mut dyn FnMut(&kaspa_consensus_core::palw_state_v2::PalwChainStateV2) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        self.base.0.gc2_read_parent_state_v1(tip, child, visit)
    }
    fn palw_gc2_original_receipt(
        &self,
        close: Hash64,
        claim: Hash64,
    ) -> std::io::Result<Option<kaspa_consensus_core::palw_tb1::publication::gc2::SelectedOriginalReceipt>> {
        let mut receipt = None;
        self.palw_gc2_read_parent_state_v1(close, close, &mut |state| {
            receipt = state.gc2_selected_original_receipt(claim)?;
            Ok(())
        })?;
        Ok(receipt)
    }

    fn palw_gc2_check_panel_origin_v2(
        &self,
        tip: Hash64,
        origin: &kaspa_consensus_core::palw_state_v2::gc2_panel_v2::PanelEnrollmentOriginV2,
    ) -> std::io::Result<()> {
        self.base.0.gc2_check_panel_origin_v2(tip, origin)
    }
    fn palw_gc2_checked_ancestor_v1(&self, low: Hash64, high: Hash64) -> std::io::Result<bool> {
        self.base.0.gc2_is_chain_ancestor_checked_v1(low, high)
    }
    fn palw_with_gc2_acceptance_v1(
        &self,
        block: Hash64,
        limits: kaspa_consensus_core::palw_gc2::profile::HistoryLimits,
        visit: &mut dyn FnMut(&kaspa_consensus_core::acceptance_data::AcceptanceData) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        if block == self.candidate.hash() {
            return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "prospective candidate has no persisted acceptance"));
        }
        self.base.palw_with_gc2_acceptance_v1(block, limits, visit)
    }

    fn get_block(&self, block: Hash64) -> ConsensusResult<Block> {
        if block == self.candidate.hash() { Ok(self.candidate.clone()) } else { self.base.get_block(block) }
    }
    fn get_header(&self, block: Hash64) -> ConsensusResult<Arc<Header>> {
        if block == self.candidate.hash() { Ok(self.candidate.header.clone()) } else { self.base.get_header(block) }
    }
    fn get_header_blue_score(&self, block: Hash64) -> ConsensusResult<u64> {
        self.get_header(block).map(|h| h.blue_score)
    }
    fn get_tb1_ready_transactions(
        &self,
        block: Hash64,
        blue: u64,
    ) -> ConsensusResult<kaspa_consensus_core::block::BlockTransactionsV3> {
        let body = self.get_block(block)?;
        if body.header.blue_score != blue {
            return Err(ConsensusError::HeaderNotFound(block));
        }
        Ok(body.transactions)
    }
    fn get_selected_parent_hash(&self, block: Hash64) -> ConsensusResult<Hash64> {
        if block == self.candidate.hash() { Ok(self.parent) } else { self.base.get_selected_parent_hash(block) }
    }
    fn get_ghostdag_data(&self, block: Hash64) -> ConsensusResult<ExternalGhostdagData> {
        if block == self.candidate.hash() {
            return self.ghostdag.map(Into::into).ok_or(ConsensusError::MissingData(block));
        }
        self.base.get_ghostdag_data(block)
    }
    fn get_block_acceptance_data(&self, block: Hash64) -> ConsensusResult<Arc<kaspa_consensus_core::acceptance_data::AcceptanceData>> {
        if block == self.candidate.hash() {
            // An unsaved candidate has no persisted acceptance receipt.
            return Err(ConsensusError::MissingData(block));
        }
        self.base.get_block_acceptance_data(block)
    }
    fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> ConsensusResult<bool> {
        if high == self.candidate.hash() {
            return if low == high { Ok(true) } else { self.base.is_chain_ancestor_of(low, self.parent) };
        }
        if low == self.candidate.hash() {
            return Ok(false);
        }
        self.base.is_chain_ancestor_of(low, high)
    }
    fn palw_coinbase_commits_to(&self, chain: [u8; 64], block: Hash64, expected: &[u8; 64]) -> ConsensusResult<bool> {
        if chain != self.base.0.palw_network_domain_v2().as_bytes() {
            return Ok(false);
        }
        Ok(self.palw_coinbase_commitment(block)?.as_ref() == Some(expected))
    }
    fn palw_coinbase_commitment(&self, block: Hash64) -> ConsensusResult<Option<[u8; 64]>> {
        let body = self.get_block(block)?;
        let tx = body.transactions.first().ok_or(ConsensusError::MissingData(block))?;
        self.base
            .0
            .coinbase_manager
            .palw_coinbase_commitment(&tx.payload)
            .map_err(|error| ConsensusError::GeneralOwned(error.to_string()))
    }
    fn palw_schedule_plan_blue_at(&self, parent: Hash64, anchor: Hash64) -> std::io::Result<Option<u64>> {
        self.base.palw_schedule_plan_blue_at(parent, anchor)
    }
    fn palw_schedule_plan_acceptance(
        &self,
        anchor: Hash64,
    ) -> std::io::Result<Option<kaspa_consensus_core::palw_state_v2::exec_carrier::history::ScheduleAcceptance>> {
        self.base.palw_schedule_plan_acceptance(anchor)
    }
    fn palw_schedule_acceptance(
        &self,
        block: Hash64,
    ) -> std::io::Result<Option<kaspa_consensus_core::palw_state_v2::exec_carrier::history::ScheduleAcceptance>> {
        self.base.palw_schedule_acceptance(block)
    }
    fn palw_schedule_mass_parameters(
        &self,
    ) -> std::io::Result<kaspa_consensus_core::palw_native_carriage_v22::NativeCarriageMassParamsV22> {
        self.base.palw_schedule_mass_parameters()
    }
    fn palw_schedule_rate_clock_ms(
        &self,
        parent: Hash64,
        daa: u64,
    ) -> Result<Option<u64>, kaspa_consensus_core::palw_state_v2::exec_carrier::LookupError> {
        self.base.palw_schedule_rate_clock_ms(parent, daa)
    }
}

/// ROLE controls reach resolve_initial_tb1_recovery only with no coinbase
/// marker. A single selected lifecycle control occupies that position even
/// when it shares the block with payments. This is a template hint only:
/// admission still checks the parent, terms, signatures and service windows.
fn markerless_role_control(txs: &[kaspa_consensus_core::tx::Transaction]) -> bool {
    use kaspa_consensus_core::{
        palw_tb1::{
            common_keys,
            common_role::{CommonRoleTerms, handover},
            short_freeze,
        },
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    };
    let mut controls = txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE);
    let Some(tx) = controls.next() else { return false };
    if controls.next().is_some() {
        return false;
    }
    let payload = tx.payload.as_slice();
    let Some((tag, body)) = payload.split_first_chunk::<8>() else { return false };
    match tag {
        b"TB1CRF01" => body.get(64..).is_some_and(|terms| borsh::from_slice::<CommonRoleTerms>(terms).is_ok()),
        b"TB1CRA01" => body.len() == 2 * 64,
        handover::authorization::TAG => payload.len() == handover::authorization::CERTIFICATE_BYTES,
        handover::TAG => body.len() == 64 + handover::authorization::OPENING_BYTES,
        short_freeze::TAG => payload.len() == short_freeze::CERTIFICATE_BYTES,
        common_keys::SCHEDULE_TAG => payload.len() == common_keys::SCHEDULE_PAYLOAD_LEN,
        _ => common_keys::is_binding(payload) && payload.len() == common_keys::PAYLOAD_LEN,
    }
}

impl VirtualStateProcessor {
    pub(super) fn tb1_role_occupies_marker(&self, template: &kaspa_consensus_core::block::BlockTemplate) -> bool {
        let daa = template.block.header.daa_score;
        self.genesis.hash == kaspa_consensus_core::config::genesis::PALW_T12_GENESIS.hash
            && self.native_redemption_params_v33.palw_tb1_common_roles_active_at(daa)
            && self.native_redemption_params_v33.isolated_gc2_profile_at(daa).is_none()
            && (markerless_role_control(&template.block.transactions)
                || kaspa_consensus_core::palw_state_v2::t12_expired::native_enrollment(&self.native_redemption_params_v33, daa)
                    .is_some_and(|rule| template.block.transactions.iter().any(|tx| rule.recognizes(tx))))
    }

    /// Verify KEY06 against its authenticated derivation source and the current admission state.
    /// Retained accepted proposals remain the canonical source for the remaining three seats.
    pub(crate) fn tb1_verify_key_binding_at(
        &self,
        payload: &[u8],
        state: &PalwChainStateV2,
        network: Hash64,
        daa: u64,
    ) -> std::io::Result<kaspa_consensus_core::palw_tb1::common_keys::VerifiedCommonDutyKeys> {
        use kaspa_consensus_core::palw_tb1::common_keys::{BODY_LEN, CommonDutyKeyBinding};
        use std::io::{Error, ErrorKind};
        let invalid = |why| Error::new(ErrorKind::InvalidInput, why);
        let proposal = CommonDutyKeyBinding::schedule_proposal(payload).map_err(invalid)?;
        let source = if let Some(proposal) = &proposal {
            let current = state.last_point().ok_or_else(|| Error::other("missing successor admission state"))?;
            if !self.gc2_is_chain_ancestor_checked_v1(proposal.source_parent, current.block)? {
                return Err(invalid("successor proposal source is outside the selected ancestry"));
            }
            let binding: CommonDutyKeyBinding =
                borsh::from_slice(&payload[8..8 + BODY_LEN]).map_err(|_| invalid("invalid successor binding"))?;
            if state.tb1_successor_proposal(binding.assignment)?.is_none() && proposal.source_parent != current.block {
                let owner = self.palw_historical_state_checked_v1(proposal.source_parent)?;
                if owner.state().last_point().map(|p| p.block) != Some(proposal.source_parent) {
                    return Err(Error::new(ErrorKind::InvalidData, "historical successor source point differs from proposal"));
                }
                Some(owner)
            } else {
                None
            }
        } else {
            None
        };
        let result = CommonDutyKeyBinding::verify_at_with_source(
            &self.native_redemption_params_v33,
            payload,
            state,
            network,
            daa,
            source.as_ref().map(|owner| &**owner.state()),
        )
        .map_err(invalid);
        if let Some(owner) = &source {
            self.check_palw_historical_state_v1(owner)?;
        }
        result
    }

    /// Applies only to claims backed by a selected-edge Joint. Never use
    /// an untrusted replacement close to switch out of a booked duty.
    pub(crate) fn paid_follow_due(
        &self,
        state: &PalwChainStateV2,
        job: kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        blue: u64,
        daa: u64,
        stage: kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::follow::Stage,
        body: Option<&Block>,
    ) -> std::io::Result<bool> {
        use kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::paid_close;
        let id = state.qf1_source_close(job.claim).unwrap_or(job.close);
        let Some(row) = state.tb1_exec_close_receipt(id) else { return Ok(true) };
        if !state.tb1_common_prepared_epoch(row.preparation)?.is_some_and(|e| e.has_selected_joint()) {
            return Ok(true);
        }
        if id != job.close {
            return Ok(false);
        }
        let retained;
        let close = if let Some(block) = body {
            block
        } else {
            retained = self.qf1_source_block_at(state, id).map_err(std::io::Error::other)?;
            &retained
        };
        if close.hash() != id {
            return Ok(false);
        }
        match paid_close::scheduled(
            &self.native_redemption_params_v33,
            state,
            &CloseHistory(self, Some(state)),
            close,
            job.claim,
            job.slot,
            blue,
            daa,
            stage,
        ) {
            Ok(paid_close::Timing::Due(_)) => Ok(true),
            Ok(_) => Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub(crate) fn with_carrier_history<T>(&self, state: &PalwChainStateV2, read: impl FnOnce(&dyn ConsensusApi) -> T) -> T {
        read(&CloseHistory(self, Some(state)))
    }

    pub(crate) fn check_tb1_conflict_at(
        &self,
        state: &PalwChainStateV2,
        parent: Hash64,
        daa: u64,
        payload: &[u8],
    ) -> std::io::Result<Option<(Hash64, u8)>> {
        use kaspa_consensus_core::palw_tb1::release_batch_carrier::common_conflict::NativeEvidence;
        let native = CloseHistory(self, Some(state));
        let source = NativeEvidence { state, parent, daa, native: &native, policy: self.exec_schedule_policy_at(daa) };
        source.check(payload, |at| self.tb1_template_parent_state(at).map_err(std::io::Error::other))
    }

    /// Materialize one immutable qualification and the first certified control
    /// publication per frozen round before the native acceptance ring rotates.
    pub(crate) fn capture_schedule_checkpoints(
        &self,
        state: &PalwChainStateV2,
        parent: Hash64,
        current: Hash64,
        blue: u64,
        policy: &kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy,
        admitted: Option<&kaspa_consensus_core::palw_state_v2::exec_carrier::AcceptedCarrier>,
    ) -> std::io::Result<Vec<kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::checkpoint::VerifiedCheckpoint>>
    {
        self.capture_schedule_checkpoints_with_candidate_v1(state, parent, current, blue, policy, admitted, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn capture_schedule_checkpoints_with_candidate_v1(
        &self,
        state: &PalwChainStateV2,
        parent: Hash64,
        current: Hash64,
        blue: u64,
        policy: &kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy,
        admitted: Option<&kaspa_consensus_core::palw_state_v2::exec_carrier::AcceptedCarrier>,
        candidate: Option<(&Block, &crate::model::stores::ghostdag::GhostdagData)>,
    ) -> std::io::Result<Vec<kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::checkpoint::VerifiedCheckpoint>>
    {
        use kaspa_consensus_core::{
            palw_tb1::{bootstrap::Tb1BootstrapPlan, qualification::Tb1Roster},
            palw_unified_carrier_and_eligibility_v1::schedule::SchedulePlan,
        };
        let mut result = Vec::new();
        if !state.has_schedule_anchor(policy.plan_anchor) {
            return Ok(result);
        }
        let stored = CloseHistory(self, Some(state));
        let projected;
        let native: &dyn ConsensusApi = if let Some((block, ghostdag)) = candidate {
            if block.hash() != current || block.header.blue_score != blue {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "candidate checkpoint coordinates differ"));
            }
            projected =
                CandidateCloseHistory { base: CloseHistory(self, Some(state)), parent, candidate: block, ghostdag: Some(ghostdag) };
            &projected
        } else {
            &stored
        };
        let plans = match SchedulePlan::read_all(native, policy, parent) {
            Ok(plans) => plans,
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => return Ok(result),
            Err(e) => return Err(e),
        };
        for plan in plans {
            let round = plan.round();
            let Some((at, freeze)) = state.pending_schedule_freeze(round.generation, round.round)? else { continue };
            if parent == at {
                match plan.checked_cut(native, state, at) {
                    Ok(checked) => result.push(checked),
                    // An unqualified round simply never publishes. The chain
                    // can continue and its existing duties remain enforceable.
                    Err(e) if e.kind() == std::io::ErrorKind::InvalidData => (),
                    Err(e) => return Err(e),
                }
                continue;
            }
            let timing = plan.timing();
            if !(timing.release_from..timing.deadline_exclusive).contains(&blue)
                || state.schedule_certificate_block(round.generation, round.round)?.is_some()
            {
                continue;
            }
            let Some(carrier) = admitted.filter(|c| c.block() == current && c.is_schedule_control(policy)) else { continue };
            let Some(marker) = native.palw_coinbase_commitment(current).map_err(std::io::Error::other)? else { continue };
            let keys = plan.retained_keys(state)?;
            let coordinates = Tb1BootstrapPlan::coordinates();
            let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &keys, f: 1 };
            let raw = round.round_ref().as_bytes();
            let Some(prepared) = plan.retained_preparation(state, roster, &raw)? else { continue };
            let limits = plan.limits();
            let found = match round.find_certificate_batch(
                native,
                parent,
                blue,
                Some(&marker),
                &prepared,
                timing,
                limits.publication(),
                usize::try_from(limits.max_span).unwrap_or(usize::MAX),
                limits.max_entries as usize,
                limits.max_entries as usize,
            ) {
                Ok(found) => found,
                Err(e) if e.kind() == std::io::ErrorKind::InvalidData => continue,
                Err(e) => return Err(e),
            };
            if let Some(found) = found {
                match found.batch(&freeze, at, round.suite, timing).checked_publication(
                    native,
                    state,
                    policy,
                    &prepared,
                    limits.publication(),
                    carrier,
                ) {
                    Ok(checked) => result.push(checked),
                    Err(e) if e.kind() == std::io::ErrorKind::InvalidData => (),
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(result)
    }

    /// Reconstruct the published assignment from one branch of this native
    /// instance. Inputs are coordinates, never an asserted seed or allocation.
    pub(crate) fn read_schedule_publication(
        &self,
        parent: Hash64,
        anchor: Hash64,
        freeze_block: Hash64,
        certificate: Hash64,
        generation: u64,
        round_number: u64,
    ) -> std::io::Result<kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::PublishedSchedule> {
        use kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::PublishedSchedule;
        use std::io::{Error, ErrorKind};
        let invalid = |msg| Error::new(ErrorKind::InvalidData, msg);
        let parent_daa = self.headers_store.get_daa_score(parent).map_err(Error::other)?;
        let policy = self.exec_schedule_policy_at(parent_daa).ok_or_else(|| invalid("SCHEDULE profile inactive"))?;
        let parent_state = self.tb1_template_parent_state(parent).map_err(Error::other)?;
        let native = CloseHistory(self, Some(&parent_state));
        PublishedSchedule::from_selected_checkpoint(
            &native,
            &parent_state,
            &policy,
            parent,
            anchor,
            freeze_block,
            certificate,
            generation,
            round_number,
        )?
        .ok_or_else(|| invalid("certificate differs from canonical SCHEDULE publication on this prefix"))
    }

    /// Certificate generation uses the same selected-prefix reconstruction as
    /// share holders and spend validators. It can progress on a heartbeat
    /// before there is any scheduled permit to spend.
    pub(super) fn schedule_certificate_template_marker(
        &self,
        parent: Hash64,
        blue: u64,
        policy: &kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy,
    ) -> Result<Option<[u8; 64]>, RuleError> {
        use kaspa_consensus_core::{
            palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
            palw_tb1::{bootstrap::Tb1BootstrapPlan, qualification::Tb1Roster},
            palw_unified_carrier_and_eligibility_v1::schedule::SchedulePlan,
        };
        let history_error = |error: std::io::Error| match error.kind() {
            std::io::ErrorKind::InvalidData => RuleError::BadPalwCommitmentShape(error.to_string()),
            _ => RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable),
        };
        let parent_state = self.tb1_template_parent_state(parent)?;
        let native = CloseHistory(self, Some(&parent_state));
        for plan in SchedulePlan::read_all(&native, policy, parent).map_err(history_error)? {
            let round = plan.round();
            let timing = plan.timing();
            if !(timing.release_from..timing.deadline_exclusive).contains(&blue) {
                continue;
            }
            let Some((at, freeze)) = parent_state.pending_schedule_freeze(round.generation, round.round).map_err(history_error)?
            else {
                continue;
            };
            if parent_state.schedule_certificate_block(round.generation, round.round).map_err(history_error)?.is_some() {
                continue;
            }
            let keys = plan.retained_keys(&parent_state).map_err(history_error)?;
            let coordinates = Tb1BootstrapPlan::coordinates();
            let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &keys, f: 1 };
            let round_ref = round.round_ref().as_bytes();
            let Some(prepared) = plan.retained_preparation(&parent_state, roster, &round_ref).map_err(history_error)? else {
                continue;
            };
            let limits = plan.limits();
            let found = round
                .find_certificate_batch(
                    &native,
                    parent,
                    blue,
                    None,
                    &prepared,
                    timing,
                    limits.publication(),
                    usize::try_from(limits.max_span).unwrap_or(usize::MAX),
                    limits.max_entries as usize,
                    limits.max_entries as usize,
                )
                .map_err(history_error)?;
            if let Some(found) = found {
                let candidate = found
                    .batch(&freeze, at, round.suite, timing)
                    .template_marker(&native, parent, blue, &prepared, limits.publication())
                    .map_err(history_error)?;
                return Ok(candidate.for_candidate(parent, blue).copied());
            }
        }
        Ok(None)
    }

    pub(super) fn set_tb1_heartbeat_marker(&self, template: &mut kaspa_consensus_core::block::BlockTemplate) -> Result<(), RuleError> {
        let daa = template.block.header.daa_score;
        use kaspa_consensus_core::palw_tb1::{release_batch_carrier, split_contract};
        if split_contract::active(&self.native_redemption_params_v33, daa)
            && release_batch_carrier::has_timed_service(&template.block.transactions)
        {
            let state = self.tb1_template_parent_state(template.selected_parent_hash)?;
            if !release_batch_carrier::source_windows_permit(
                &self.native_redemption_params_v33,
                &state,
                &template.block.transactions,
                template.block.header.blue_score,
                daa,
                |_, _, _, _, _| Ok(true),
            )
            .map_err(|_| RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable))?
            {
                return Err(RuleError::BadPalwCommitmentShape("TB1 service outside its signed source window".into()));
            }
        }
        use kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::{may_contain_gc2_stage, prepare_candidate_gc2_stage};
        if template.miner_data.extra_data.is_empty()
            && self.native_redemption_params_v33.isolated_gc2_profile_at(daa).is_some_and(|p| p.manifest().version == 2)
            && template.block.transactions.iter().skip(1).any(|tx| {
                tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE && may_contain_gc2_stage(&tx.payload)
            })
        {
            use kaspa_consensus_core::palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1, reserve_native_pending_requests_v1};
            use kaspa_utils::mem_size::MemSizeEstimator;
            let parent = template.selected_parent_hash;
            let state = self.tb1_template_parent_state(parent)?;
            // Only the literal transactions and header enter this preview. Stage
            // and fee acceptance are repeated on the completed ordinary candidate.
            let size = template.block.transactions.native_heap_v1("GC2 template transaction copy");
            let bytes = size
                .bytes()
                .ok_or(RuleError::LocalNativeCapacityUnavailable(size))?
                .checked_add(template.block.header.estimate_mem_bytes() as u64)
                .and_then(|n| n.checked_add(template.block.header.palw_commitment.len() as u64 + 1024))
                .ok_or_else(|| RuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::overflow::<Block>("GC2 template copy")))?;
            let _ticket = reserve_native_pending_requests_v1(bytes).map_err(RuleError::LocalNativeCapacityUnavailable)?;
            let mut header = template.block.header.clone();
            header.finalize();
            let candidate = Block::new(header, template.block.transactions.clone());
            let point =
                PalwBlockContextV2 { block: candidate.hash(), blue_score: candidate.header.blue_score, daa_score: daa, subsidy: 0 };
            let history =
                CandidateCloseHistory { base: CloseHistory(self, Some(&state)), candidate: &candidate, parent, ghostdag: None };
            match prepare_candidate_gc2_stage(&self.native_redemption_params_v33, &history, &state, parent, &point, &candidate, false)
            {
                Ok(Some(event)) => {
                    template.miner_data.extra_data.extend_from_slice(&event.marker());
                    return Ok(());
                }
                Ok(None) => (),
                Err(error) if matches!(error.kind(), std::io::ErrorKind::InvalidData | std::io::ErrorKind::TimedOut) => {
                    return Err(RuleError::InvalidGc2Header(error.to_string()));
                }
                Err(_) => return Err(RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable)),
            }
        }
        // These frames bind their own selected parent and native evidence.
        // Do not attach an unrelated legacy Court verdict marker to them.
        if self.native_redemption_params_v33.palw_fast_final600_at(daa).is_some()
            && template
                .block
                .transactions
                .iter()
                .any(|tx| kaspa_consensus_core::palw_tb1::candidate_carriage::minimal_transition_tag(tx).is_some())
        {
            return Ok(());
        }
        let bootstrap_plan = self.palw_tb1_bootstrap_plan_at(daa);
        if !template.miner_data.extra_data.is_empty() || (bootstrap_plan.is_none() && self.palw_mad2_plan_at(daa).is_none()) {
            return Ok(());
        }
        use kaspa_consensus_core::palw_tb1::vss_public::successor_ready::{
            COMMON_JOINT_TAG, CommonVssEpoch, common_joint_ready_for_header,
        };
        use kaspa_consensus_core::palw_tb1::{
            bootstrap,
            candidate_carriage::transition_tag_with_split,
            exec_close_carrier::EXEC_CLOSE_CARRIER_TAG,
            mad2_authority,
            panel_material::{PUBLIC_END_REQUEST_TAG, REPLY_TAG, REQUEST_TAG},
            panel_policy::PANEL_CLOSE_TAG,
            publication::{EXEC_CERTIFICATE_TAG, PANEL_CERTIFICATE_TAG},
        };
        if self.native_redemption_params_v33.palw_tb1_common_roles_active_at(daa) {
            let mut controls = template
                .block
                .transactions
                .iter()
                .filter(|tx| tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE);
            let control = controls.next();
            if let Some(tx) = control.filter(|t| t.payload.starts_with(observed_joint::TAG)) {
                if controls.next().is_some() {
                    return Ok(());
                }
                let parent = template.selected_parent_hash;
                let state = self.tb1_template_parent_state(parent)?;
                match observed_joint::CheckedJoint::verify(
                    &self.native_redemption_params_v33,
                    &state,
                    &CloseHistory(self, Some(&state)),
                    parent,
                    &template.block.header,
                    &tx.payload,
                ) {
                    Ok(row) => template.miner_data.extra_data.extend_from_slice(row.marker().as_byte_slice()),
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::InvalidData | std::io::ErrorKind::TimedOut) => (),
                    Err(_) => return Err(RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable)),
                }
                return Ok(());
            }
            if let Some(id) = control.and_then(|tx| tx.payload.strip_prefix(COMMON_JOINT_TAG)) {
                if controls.next().is_some() {
                    return Ok(());
                }
                let parent = template.selected_parent_hash;
                let state = self.tb1_template_parent_state(parent)?;
                let compute = || -> std::io::Result<Option<[u8; 64]>> {
                    let Some(epoch) = CommonVssEpoch::from_state(&state)? else { return Ok(None) };
                    if id != epoch.assignment.as_byte_slice() || state.tb1_common_joint_ready(epoch.assignment)?.is_some() {
                        return Ok(None);
                    }
                    kaspa_consensus_core::palw_tb1::common_role::handover::generation::receipt::check_paid(
                        &self.native_redemption_params_v33,
                        &state,
                        &epoch,
                        template.block.header.blue_score,
                        template.block.header.daa_score,
                    )?;
                    let Some(ready) =
                        common_joint_ready_for_header(&CloseHistory(self, Some(&state)), &epoch, parent, &template.block.header)?
                    else {
                        return Ok(None);
                    };
                    Ok(Some(QualifiedExecPanel::from_common_ready(&state, &epoch, &ready)?.commitment()))
                };
                match compute() {
                    Ok(Some(marker)) => template.miner_data.extra_data.extend_from_slice(&marker),
                    Ok(None) => (),
                    Err(error) if matches!(error.kind(), std::io::ErrorKind::InvalidData | std::io::ErrorKind::TimedOut) => (),
                    Err(_) => return Err(RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable)),
                }
                return Ok(());
            }
        }
        let tag = match transition_tag_with_split(
            &template.block.transactions,
            self.palw_mad2_plan_at(daa).is_some(),
            self.palw_common_admission_active_at(daa),
            self.palw_qf1_public_material_active_at(daa),
            self.native_redemption_params_v33.public_model_profile_at(daa).is_some(),
            self.native_redemption_params_v33.palw_split_filing_policy_at(daa).is_some(),
        ) {
            Ok(Some(tag)) => tag,
            Ok(None) => {
                if self.native_redemption_params_v33.palw_common_recovery_active_at(daa)
                    && let Some(rules) = self.private_moe2_exec_rules
                    && let Some(marker) = kaspa_consensus_core::palw_tb1::release_batch_carrier::successor_batch_template_marker(
                        &template.block.transactions,
                        rules.max_block_mass as usize,
                        self.native_redemption_params_v33.palw_tb1_common_roles_active_at(daa),
                    )
                {
                    template.miner_data.extra_data.extend_from_slice(&marker);
                    return Ok(());
                }
                if let Some(rules) = self.private_moe2_exec_rules
                    && let Some(marker) = kaspa_consensus_core::palw_tb1::publication::release_batch_template_marker(
                        &template.block.transactions,
                        rules.max_block_mass as usize,
                    )
                {
                    template.miner_data.extra_data.extend_from_slice(&marker);
                } else if self.palw_tb1_panel_policy_at(daa).is_some() {
                    // Only the unsolicited, otherwise-idle verdict scan can
                    // yield to ROLE. A paid request or a booked Court pair is
                    // itself lifecycle traffic, hence never a ROLE singleton.
                    if self.tb1_role_occupies_marker(template) {
                        return Ok(());
                    }
                    let requested =
                        kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::requested_verdict(&template.block.transactions);
                    let state = self.tb1_template_parent_state(template.selected_parent_hash)?;
                    let marker = match requested {
                        Some(marker) => state.qf1_terminal_verdict_pending(&marker, daa).then_some(marker),
                        None => state.next_winner_verdict(daa, &mut self.qf1_template_verdict_cursor.lock()).map_err(|_| {
                            RuleError::LocalNativeStateContextUnavailable(
                                kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::StoreUnreadable,
                            )
                        })?,
                    };
                    if let Some(marker) = marker {
                        template.miner_data.extra_data.extend_from_slice(&marker);
                    }
                }
                return Ok(());
            }
            Err(_) => return Ok(()),
        };
        let tag = *tag;
        if &tag == kaspa_consensus_core::palw_tb1::qf1_original_carrier::TAG {
            use kaspa_consensus_core::{
                palw_model_market_v1::moe2::award_reference::Moe2AwardSource, palw_tb1::qf1_original_carrier::clock::submission,
            };
            if self.private_moe2_registration_from.is_none_or(|from| daa < from) && !self.palw_common_admission_active_at(daa) {
                return Ok(());
            }
            let txs = &template.block.transactions;
            let Ok(source) = Moe2AwardSource::from_transactions(txs.iter()) else { return Ok(()) };
            let reference = source.reference;
            let parent = template.selected_parent_hash;
            let state = self.tb1_template_parent_state(parent)?;
            let unavailable = || RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable);
            let Some(certificate) = state.execution_certificate_block(reference.close).map_err(|_| unavailable())? else {
                return Ok(());
            };
            let history = CloseHistory(self, Some(&state));
            if !history.is_chain_ancestor_of(reference.close, parent).map_err(|_| unavailable())?
                || !history.is_chain_ancestor_of(certificate, parent).map_err(|_| unavailable())?
            {
                return Ok(());
            }
            let close = history.get_block(reference.close).map_err(|_| unavailable())?;
            let Ok((_, registration, _)) = state.execution_registration(&close, reference.slot) else { return Ok(()) };
            let contract = if registration.gc2_terms.is_some() {
                use super::processor::gc2_original_input_v1::Gc2OriginalInputFaultV1;
                use kaspa_consensus_core::palw_tb1::qf1_original_carrier::{
                    Qf1OriginalCarrier, check_original_submission_gc2,
                    template_packet::{OriginalTemplateRole, original_template_role},
                };
                let mut originals = txs.iter().filter(|tx| original_template_role(tx) == Some(OriginalTemplateRole::Original));
                let Some(original_tx) = originals.next() else { return Ok(()) };
                if originals.next().is_some() {
                    return Ok(());
                }
                let Ok(original) = Qf1OriginalCarrier::decode(&original_tx.payload) else { return Ok(()) };
                let packet = match self.gc2_original_packet_v1(&state, parent, &close, reference, &original) {
                    Ok(packet) => packet,
                    Err(Gc2OriginalInputFaultV1::Invalid(_)) => return Ok(()),
                    Err(Gc2OriginalInputFaultV1::Pending(_)) => {
                        return Err(RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable));
                    }
                };
                check_original_submission_gc2(
                    &self.native_redemption_params_v33,
                    &state,
                    &close,
                    txs,
                    template.block.header.blue_score,
                    daa,
                    &packet,
                )
            } else {
                submission(&self.native_redemption_params_v33, &state, &history, &close, txs, template.block.header.blue_score, daa)
                    .map_err(|_| unavailable())?
            };
            let Ok(contract) = contract else { return Ok(()) };
            if let Some((terms, funding, local)) = contract {
                use crate::model::stores::virtual_state::VirtualStateStoreReader;
                use kaspa_consensus_core::utxo::utxo_view::UtxoView;
                let stores = self.virtual_stores.read();
                let view = stores.state.get().map_err(|_| RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable))?;
                let parents = template.block.header.direct_parents();
                if view.ghostdag_data.selected_parent != parent
                    || view.parents.len() != parents.len()
                    || !parents.iter().all(|hash| view.parents.contains(hash))
                {
                    return Err(RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable));
                }
                if !funding
                    .covers_registration(&self.native_redemption_params_v33, &state, terms, local, |point| stores.utxo_set.get(point))
                {
                    return Ok(());
                }
            }
            template.miner_data.extra_data.extend_from_slice(reference.claim.as_byte_slice());
            return Ok(());
        }
        if &tag == kaspa_consensus_core::palw_tb1::mad2_rotation::TAG {
            use crate::model::stores::virtual_state::VirtualStateStoreReader;
            use kaspa_consensus_core::utxo::utxo_view::UtxoView;
            let parent = template.selected_parent_hash;
            let state = self.tb1_template_parent_state(parent)?;
            let stores = self.virtual_stores.read();
            let view = stores.state.get().map_err(|_| RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable))?;
            let parents = template.block.header.direct_parents();
            if view.ghostdag_data.selected_parent != parent
                || view.parents.len() != parents.len()
                || !parents.iter().all(|hash| view.parents.contains(hash))
            {
                return Err(RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable));
            }
            if let Some(profile) = self.native_redemption_params_v33.model_rotation_profile_at(daa)
                && let Some(rotation) = kaspa_consensus_core::palw_tb1::mad2_rotation::verify(
                    &state,
                    profile,
                    self.palw_network_domain_v2().as_bytes(),
                    &template.block.transactions,
                    template.block.header.hash,
                    daa,
                    |point| stores.utxo_set.get(point).map(|entry| entry.amount),
                )
            {
                template.miner_data.extra_data.extend_from_slice(&rotation.marker());
            }
            return Ok(());
        }
        if &tag == mad2_authority::TAG {
            if let Some(plan_id) = self.palw_mad2_plan_at(daa)
                && let Some((marker, policy, version)) = mad2_authority::assigned_enrollment(
                    &template.block.transactions,
                    plan_id,
                    self.palw_network_domain_v2().as_bytes(),
                )
            {
                let params = &self.native_redemption_params_v33;
                if params.public_model_profile_at(daa).is_some() {
                    use crate::model::stores::virtual_state::VirtualStateStoreReader;
                    use kaspa_consensus_core::{palw_tb1::mad2_first, utxo::utxo_view::UtxoView};
                    let parent = template.selected_parent_hash;
                    let state = self.tb1_template_parent_state(parent)?;
                    // An expired or duplicate proposal cannot contribute a marker.
                    let Ok(Some(profile)) = mad2_first::enrollment_profile(params, &state, daa) else {
                        return Ok(());
                    };
                    let stores = self.virtual_stores.read();
                    let view = stores.state.get().map_err(|_| RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable))?;
                    let parents = template.block.header.direct_parents();
                    if view.ghostdag_data.selected_parent != parent
                        || view.parents.len() != parents.len()
                        || !parents.iter().all(|hash| view.parents.contains(hash))
                    {
                        return Err(RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable));
                    }
                    let receipt =
                        mad2_authority::AdmissionAuthorityReceipt { block: template.block.header.hash, marker, policy, version };
                    if state.mad2_admission_authority().is_some()
                        || mad2_authority::funded_roster(
                            &template.block.transactions,
                            profile,
                            self.palw_network_domain_v2().as_bytes(),
                            receipt,
                            &state,
                            daa,
                            |outpoint| stores.utxo_set.get(outpoint).map(|entry| entry.amount),
                        )
                        .is_none()
                    {
                        return Ok(());
                    }
                }
                template.miner_data.extra_data.extend_from_slice(&marker);
            }
            return Ok(());
        }
        if matches!(
            &tag,
            PUBLIC_END_REQUEST_TAG
                | REQUEST_TAG
                | REPLY_TAG
                | kaspa_consensus_core::palw_tb1::split_filing::TAG
                | kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::PARAMETER_TAG
                | kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::TAG
                | kaspa_consensus_core::palw_tb1::qf1_work_carrier::FINAL_TAG
                | kaspa_consensus_core::palw_tb1::panel_mismatch::TAG
                | kaspa_consensus_core::palw_tb1::panel_reply_carrier::TAG
                | kaspa_consensus_core::palw_tb1::mad2_admission::service::TAG
                | kaspa_consensus_core::palw_tb1::mad2_admission::retirement::TAG
                | kaspa_consensus_core::palw_tb1::mad2_admission::review::TAG
                | kaspa_consensus_core::palw_tb1::mad2_admission::SETTLED_TAG
                | kaspa_consensus_core::palw_tb1::mad2_admission::MEMBER_TAG
                | kaspa_consensus_core::palw_tb1::mad2_admission::COMMIT_TAG
                | kaspa_consensus_core::palw_tb1::mad2_admission::EVIDENCE_TAG
                | kaspa_consensus_core::palw_tb1::mad2_admission::control::SCOPED_TAG
                | kaspa_consensus_core::palw_tb1::mad2_admission::control::TAG
                | kaspa_consensus_core::palw_tb1::mad2_admission::PROPOSAL_TAG
                | kaspa_consensus_core::palw_tb1::mad2_admission::QUORUM_TAG
                | kaspa_consensus_core::palw_tb1::mad2_proposal::TAG
                | kaspa_consensus_core::palw_tb1::mad2_quorum::TAG
                | EXEC_CLOSE_CARRIER_TAG
                | PANEL_CLOSE_TAG
                | EXEC_CERTIFICATE_TAG
                | PANEL_CERTIFICATE_TAG
        ) {
            return self.set_tb1_publication_marker(template, &tag);
        }
        let Some(plan_id) = bootstrap_plan else { return Ok(()) };
        match bootstrap::bootstrap_template_commitment(
            &CloseHistory(self, None),
            plan_id,
            self.palw_network_domain_v2().as_bytes(),
            template.selected_parent_hash,
            &template.block.header,
            &template.block.transactions,
        ) {
            Ok(Some(marker)) => template.miner_data.extra_data.extend_from_slice(&marker),
            Ok(None) => (),
            Err(error) if matches!(error.kind(), std::io::ErrorKind::InvalidData | std::io::ErrorKind::TimedOut) => (),
            Err(_) => return Err(RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable)),
        }
        Ok(())
    }

    fn tb1_template_parent_state(
        &self,
        parent: Hash64,
    ) -> Result<kaspa_consensus_core::palw_native_resource_v1::NativeChainStateV1, RuleError> {
        use super::processor::PalwWeighFaultV2;
        use kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1;
        self.palw_candidate_state_v2_checked(parent).map_err(|fault| {
            RuleError::LocalNativeStateContextUnavailable(match fault {
                PalwWeighFaultV2::NoOpinion => HistoryUnavailable,
                PalwWeighFaultV2::StoreUnreadable => PalwSourceBootstrapContextFaultV1::StoreUnreadable,
                PalwWeighFaultV2::NativeCapacityUnavailable => PalwSourceBootstrapContextFaultV1::CapacityUnavailable,
            })
        })
    }

    fn set_tb1_publication_marker(
        &self,
        template: &mut kaspa_consensus_core::block::BlockTemplate,
        tag: &[u8; 8],
    ) -> Result<(), RuleError> {
        let parent = template.selected_parent_hash;
        let parent_state = || self.tb1_template_parent_state(parent);
        use kaspa_consensus_core::palw_tb1::{mad2_admission, mad2_proposal, mad2_quorum};
        if self.palw_common_admission_active_at(template.block.header.daa_score) && tag == mad2_admission::retirement::TAG {
            use crate::model::stores::virtual_state::VirtualStateStoreReader;
            use kaspa_consensus_core::utxo::utxo_view::UtxoView;
            let state = parent_state()?;
            let stores = self.virtual_stores.read();
            let snapshot = stores.state.get().map_err(|_| RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable))?;
            let parents = template.block.header.direct_parents();
            if snapshot.ghostdag_data.selected_parent != parent
                || snapshot.parents.len() != parents.len()
                || !parents.iter().all(|hash| snapshot.parents.contains(hash))
            {
                return Err(RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable));
            }
            if let Some((_, marker)) = mad2_admission::retirement::verify_selected(
                &state,
                &self.native_redemption_params_v33,
                self.palw_network_domain_v2().as_bytes(),
                template.block.header.daa_score,
                &template.block.transactions,
                |point| stores.utxo_set.get(point).map(|entry| entry.amount),
            ) {
                template.miner_data.extra_data.extend_from_slice(&marker);
            }
            return Ok(());
        }
        if self.palw_common_admission_active_at(template.block.header.daa_score)
            && matches!(
                tag,
                mad2_admission::SETTLED_TAG
                    | mad2_admission::MEMBER_TAG
                    | mad2_admission::COMMIT_TAG
                    | mad2_admission::EVIDENCE_TAG
                    | mad2_admission::service::TAG
                    | mad2_admission::review::TAG
                    | mad2_admission::control::TAG
                    | mad2_admission::control::SCOPED_TAG
                    | mad2_admission::PROPOSAL_TAG
                    | mad2_admission::QUORUM_TAG
                    | mad2_quorum::TAG
                    | mad2_proposal::TAG
            )
        {
            let state = parent_state()?;
            if let Some((marker, update)) = state.common_admission_update(
                &template.block.transactions,
                self.palw_network_domain_v2().as_bytes(),
                template.block.header.daa_score,
                &self.native_redemption_params_v33,
                |state, object| self.palw_v2_class_registration_is_signed(state, object).is_ok(),
            ) {
                if let Qf1TerminalUpdate::RetirementReview(case) = &update
                    && let Some(model) = case.opening_model()
                {
                    use crate::model::stores::virtual_state::VirtualStateStoreReader;
                    use kaspa_consensus_core::utxo::utxo_view::UtxoView;

                    // A sibling may change the funding view without changing
                    // the selected parent. Pin the entire template parent set.
                    let stores = self.virtual_stores.read();
                    let virtual_state =
                        stores.state.get().map_err(|_| RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable))?;
                    let parents = template.block.header.direct_parents();
                    if virtual_state.ghostdag_data.selected_parent != parent
                        || virtual_state.parents.len() != parents.len()
                        || !parents.iter().all(|hash| virtual_state.parents.contains(hash))
                    {
                        return Err(RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable));
                    }
                    if !state.bmr1_review_funding_with_policy(
                        model,
                        self.native_redemption_params_v33.palw_bmr1_policy.filter(|p| template.block.header.daa_score >= p.from_daa),
                        |point| stores.utxo_set.get(point).map(|entry| entry.amount),
                    ) {
                        return Ok(());
                    }
                }
                template.miner_data.extra_data.extend_from_slice(&marker);
            }
            return Ok(());
        }
        let Some(rules) = self.private_moe2_exec_rules else { return Ok(()) };
        if tag == kaspa_consensus_core::palw_tb1::mad2_quorum::TAG {
            let state = parent_state()?;
            if let Some(authority) = state.mad2_admission_authority()
                && let Some(vote) = kaspa_consensus_core::palw_tb1::mad2_quorum::verify(
                    |anchor| {
                        if self.private_mad2_ballot_ledger {
                            return state.mad2_open_proposal(anchor);
                        }
                        let history = CloseHistory(self, Some(&state));
                        let block = history.get_block(anchor).ok()?;
                        if anchor == authority.block
                            || !history.is_chain_ancestor_of(authority.block, anchor).ok()?
                            || !history.is_chain_ancestor_of(anchor, parent).ok()?
                        {
                            return None;
                        }
                        let proposal = kaspa_consensus_core::palw_tb1::mad2_proposal::opening(
                            &block.transactions,
                            authority,
                            block.header.daa_score,
                        )?;
                        let marker = proposal.commitment(authority.block, authority.marker);
                        history
                            .palw_coinbase_commits_to(self.palw_network_domain_v2().as_bytes(), anchor, &marker)
                            .ok()?
                            .then_some(proposal)
                    },
                    self.palw_network_domain_v2().as_bytes(),
                    authority,
                    template.block.header.daa_score,
                    &template.block.transactions,
                )
            {
                template.miner_data.extra_data.extend_from_slice(&vote.marker);
            }
            return Ok(());
        }
        if tag == kaspa_consensus_core::palw_tb1::mad2_proposal::TAG {
            if let Some(authority) = parent_state()?.mad2_admission_authority()
                && let Some(marker) = kaspa_consensus_core::palw_tb1::mad2_proposal::template_marker(
                    &template.block.transactions,
                    authority,
                    template.block.header.daa_score,
                )
            {
                template.miner_data.extra_data.extend_from_slice(&marker);
            }
            return Ok(());
        }
        let mut preview = template.try_clone_v2().map_err(RuleError::LocalNativeCapacityUnavailable)?;
        preview.block.header.finalize();
        let candidate = preview.into_immutable_v3().map_err(RuleError::LocalNativeCapacityUnavailable)?;
        // Reject a malformed or mistimed EXEC carrier before restoring native state.
        let exec_marker = if tag == kaspa_consensus_core::palw_tb1::exec_close_carrier::EXEC_CLOSE_CARRIER_TAG {
            let Ok((_, marker)) = ExecCloseCarrier::candidate_hint(
                &candidate,
                parent,
                rules.max_block_mass as usize,
                &self.native_redemption_params_v33,
            ) else {
                return Ok(());
            };
            Some(marker)
        } else {
            None
        };
        let state = parent_state()?;
        if tag == kaspa_consensus_core::palw_tb1::qf1_work_carrier::FINAL_TAG {
            if let Some((marker, _)) =
                self.prepare_fow1_success_final(&state, parent, &candidate).map_err(PalwLocalTransitionFaultV1::into_rule_error_v1)?
            {
                template.miner_data.extra_data.extend_from_slice(&marker);
            }
            return Ok(());
        }
        if tag == kaspa_consensus_core::palw_tb1::split_filing::TAG {
            use kaspa_consensus_core::{
                palw_model_market_v1::moe2::award_reference::Moe2AwardReference, palw_tb1::split_filing, utxo::utxo_view::UtxoView,
            };
            let Ok(reference) = Moe2AwardReference::from_transactions(candidate.transactions.iter()) else { return Ok(()) };
            let Some((origin, _)) = state.qf1_original_receipt(reference.claim) else { return Ok(()) };
            let unavailable = |_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable).into_rule_error_v1();
            let origin = self.qf1_source_block_at(&state, origin).map_err(unavailable)?;
            let close = self.qf1_source_block_at(&state, reference.close).map_err(unavailable)?;
            use kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1;
            match split_filing::prepare_native_v1(
                &self.native_redemption_params_v33,
                self.palw_network_domain_v2().as_bytes(),
                &state,
                parent,
                &candidate,
                &origin,
                &close,
                |out| self.virtual_stores.read().utxo_set.get(out),
            ) {
                Ok(Some((_, marker))) => template.miner_data.extra_data.extend_from_slice(&marker),
                Ok(None) | Err(NativeDecodeErrorV1::Decode(_)) => {}
                Err(NativeDecodeErrorV1::Resource(why)) => return Err(PalwLocalTransitionFaultV1::Resource(why).into_rule_error_v1()),
            }
            return Ok(());
        }
        if tag == kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::PARAMETER_TAG {
            use kaspa_consensus_core::{
                palw_model_market_v1::moe2::award_reference::Moe2AwardReference, palw_tb1::qf1_terminal_carrier::ParameterPiece,
                utxo::utxo_view::UtxoView,
            };
            let Ok(reference) = Moe2AwardReference::from_transactions(candidate.transactions.iter()) else { return Ok(()) };
            let Some((origin, _)) = state.qf1_original_receipt(reference.claim) else { return Ok(()) };
            let unavailable = |_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable).into_rule_error_v1();
            let origin = self.qf1_source_block_at(&state, origin).map_err(unavailable)?;
            let close = self.qf1_source_block_at(&state, reference.close).map_err(unavailable)?;
            use kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1;
            match ParameterPiece::prepare_native_v1(
                &self.native_redemption_params_v33,
                self.palw_network_domain_v2().as_bytes(),
                &state,
                parent,
                &candidate,
                &origin,
                &close,
                |point| self.virtual_stores.read().utxo_set.get(point),
            ) {
                Ok(Some((_, marker))) => template.miner_data.extra_data.extend_from_slice(&marker),
                Ok(None) | Err(NativeDecodeErrorV1::Decode(_)) => {}
                Err(NativeDecodeErrorV1::Resource(why)) => return Err(PalwLocalTransitionFaultV1::Resource(why).into_rule_error_v1()),
            }
            return Ok(());
        }
        if tag == kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::TAG {
            use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource;
            use kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::{Qf1FilingSource, Qf1TerminalCarrier, Qf1TerminalRuling};
            let Ok(source) = Moe2AwardSource::from_transactions(candidate.transactions.iter()) else { return Ok(()) };
            let Ok((case, filing_tx)) = Qf1TerminalCarrier::filing_from_block(&candidate) else { return Ok(()) };
            let reference = source.reference;
            let Some((origin, deadline)) = state.qf1_original_receipt(reference.claim) else { return Ok(()) };
            if self.palw_tb1_panel_policy_at(candidate.header.daa_score).is_none()
                || state
                    .execution_certificate_block(reference.close)
                    .map_err(|_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable).into_rule_error_v1())?
                    .is_none()
                || origin != case.original_block
                || candidate.header.daa_score >= deadline
            {
                return Ok(());
            }
            let history = CloseHistory(self, Some(&state));
            let unavailable = |_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable).into_rule_error_v1();
            if reference.close == origin
                || match state.qf1_source_close(reference.claim) {
                    Some(bound) => bound != reference.close,
                    None => {
                        !history.is_chain_ancestor_of(reference.close, origin).map_err(unavailable)?
                            || !history.is_chain_ancestor_of(origin, parent).map_err(unavailable)?
                    }
                }
                || state.qf1_court_outcome(reference.claim) == Some(kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::Refuted)
            {
                return Ok(());
            }
            let fetch = |hash| {
                self.qf1_source_block_at(&state, hash)
                    .map_err(|_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable).into_rule_error_v1())
            };
            let origin = fetch(origin)?;
            let close = fetch(reference.close)?;
            if state.qf1_deadlines(reference.claim).is_some() {
                use kaspa_consensus_core::utxo::utxo_view::UtxoView;
                if Qf1FilingSource::from_transaction(filing_tx, |point| self.virtual_stores.read().utxo_set.get(point))
                    .funding
                    .is_none()
                {
                    return Ok(());
                }
            }
            use kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1;
            match Qf1TerminalRuling::public_refutation_marker_native_v1(
                &self.native_redemption_params_v33,
                self.palw_network_domain_v2().as_bytes(),
                &state,
                source,
                &close,
                &origin,
                &candidate,
            ) {
                Ok(Some(marker)) => template.miner_data.extra_data.extend_from_slice(&marker),
                Ok(None) | Err(NativeDecodeErrorV1::Decode(_)) => {}
                Err(NativeDecodeErrorV1::Resource(why)) => return Err(PalwLocalTransitionFaultV1::Resource(why).into_rule_error_v1()),
            }
            return Ok(());
        }
        use kaspa_consensus_core::palw_tb1::panel_material::{PUBLIC_END_REQUEST_TAG, REPLY_TAG, REQUEST_TAG};
        use kaspa_consensus_core::palw_tb1::panel_mismatch::TAG as MISMATCH_TAG;
        use kaspa_consensus_core::palw_tb1::panel_reply_carrier::TAG as APPROVAL_TAG;
        use kaspa_consensus_core::palw_tb1::{
            panel_policy::PANEL_CLOSE_TAG,
            publication::{EXEC_CERTIFICATE_TAG, PANEL_CERTIFICATE_TAG},
        };
        if matches!(tag, PUBLIC_END_REQUEST_TAG | REQUEST_TAG | REPLY_TAG | MISMATCH_TAG | APPROVAL_TAG) {
            if tag != APPROVAL_TAG && self.palw_tb1_panel_policy_at(candidate.header.daa_score).is_none() {
                return Ok(());
            }
            let Ok(reference) =
                kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference::from_transactions(
                    candidate.transactions.iter(),
                )
            else {
                return Ok(());
            };
            if state.qf1_deadlines(reference.claim).is_some() && matches!(tag, REQUEST_TAG | PUBLIC_END_REQUEST_TAG | REPLY_TAG) {
                use kaspa_consensus_core::utxo::utxo_view::UtxoView;
                if !kaspa_consensus_core::palw_tb1::panel_material::paid_material_carrier(
                    &self.native_redemption_params_v33,
                    &state,
                    &candidate,
                    tag,
                    |point| self.virtual_stores.read().utxo_set.get(point),
                ) {
                    return Ok(());
                }
            }
            let marker = if matches!(tag, PUBLIC_END_REQUEST_TAG | REQUEST_TAG) {
                self.prepare_qf1_material_request(&state, parent, &candidate, reference, None)
                    .map_err(PalwLocalTransitionFaultV1::into_rule_error_v1)?
                    .and_then(|(request, marker)| {
                        use kaspa_consensus_core::utxo::utxo_view::UtxoView;
                        request.funding_valid(&candidate, |point| self.virtual_stores.read().utxo_set.get(point)).then_some(marker)
                    })
            } else if tag == APPROVAL_TAG {
                state.qf1_panel_reply_marker(self.palw_network_domain_v2().as_bytes(), reference.claim, parent, &candidate)
            } else if tag == MISMATCH_TAG {
                state.qf1_panel_mismatch_marker(self.palw_network_domain_v2().as_bytes(), reference.claim, parent, &candidate)
            } else {
                state.qf1_material_reply_marker(reference.claim, parent, &candidate)
            };
            if let Some(marker) = marker {
                template.miner_data.extra_data.extend_from_slice(&marker);
            }
            return Ok(());
        }
        if tag == EXEC_CERTIFICATE_TAG || tag == PANEL_CERTIFICATE_TAG {
            if let Some(marker) = self
                .tb1_certificate_template_marker(&candidate, parent, &state, rules.max_block_mass as usize)
                .map_err(PalwLocalTransitionFaultV1::into_rule_error_v1)?
            {
                template.miner_data.extra_data.extend_from_slice(&marker);
            }
            return Ok(());
        }
        if tag == PANEL_CLOSE_TAG {
            let Some(policy) = self.palw_tb1_panel_policy_at(candidate.header.daa_score) else { return Ok(()) };
            let history = CloseHistory(self, Some(&state));
            match kaspa_consensus_core::palw_tb1::panel_policy::pinned_panel_template_marker(
                (&history, &self.native_redemption_params_v33),
                self.panel_exec_source(
                    candidate.header.daa_score,
                    &history,
                    self.palw_retained_exec_roots_active_at(candidate.header.daa_score),
                ),
                policy,
                rules.chain,
                parent,
                &state,
                &candidate,
                rules.max_block_mass as usize,
            ) {
                Ok(Some(marker)) => template.miner_data.extra_data.extend_from_slice(&marker),
                Ok(None) => (),
                Err(err) if err.kind() == std::io::ErrorKind::InvalidData => (),
                Err(_) => return Err(RuleError::LocalNativeStateContextUnavailable(HistoryUnavailable)),
            }
            return Ok(());
        }
        let Some(marker) = exec_marker else { return Ok(()) };
        let point = PalwBlockContextV2 {
            block: candidate.hash(),
            daa_score: candidate.header.daa_score,
            blue_score: candidate.header.blue_score,
            subsidy: 0,
        };
        if self
            .verify_private_exec_close(&point, &candidate, parent, &state, rules, Some(marker))
            .map_err(PalwLocalTransitionFaultV1::into_rule_error_v1)?
            .is_some()
        {
            template.miner_data.extra_data.extend_from_slice(&marker);
        }
        Ok(())
    }

    fn tb1_certificate_template_marker(
        &self,
        candidate: &Block,
        parent: Hash64,
        state: &PalwChainStateV2,
        limit: usize,
    ) -> Result<Option<[u8; 64]>, PalwLocalTransitionFaultV1> {
        let (close, batch, purpose) = if let Ok(Some(r)) = ExecCertificateReference::from_block(candidate) {
            if state.tb1_exec_certificate(r.close).is_some() {
                return Ok(None);
            }
            (r.close, r.batch, Tb1MiningPurpose::Exec)
        } else if let Ok(Some(r)) = PanelCertificateReference::from_block(candidate) {
            if state.tb1_panel_certificate(r.close).is_some() {
                return Ok(None);
            }
            (r.close, r.batch, Tb1MiningPurpose::Panel)
        } else {
            return Ok(None);
        };
        let history = CloseHistory(self, Some(state));
        let Some((observation, settlement, limits)) = self.tb1_certificate_views(
            state,
            parent,
            close,
            batch,
            purpose,
            limit,
            candidate.header.blue_score,
            candidate.header.daa_score,
        )?
        else {
            return Ok(None);
        };
        let result = BranchPublicationGate::observe_retained(&history, state, parent, close, purpose, limit, &observation).and_then(
            |(gate, prepared)| gate.candidate_for_prepared(&history, parent, &settlement, batch, candidate, &prepared, limits),
        );
        private_tb1_evidence_result(result.map(|(marker, _)| marker))
    }

    /// Finality is calculated for the actual selected parent of the prospective
    /// recovery block, with that parent's own pruning point.
    pub(crate) fn tb1_recovery_anchor_at_parent(&self, parent: Hash64, anchor: Hash64) -> std::io::Result<(Hash64, bool)> {
        let header = self.headers_store.get_header(parent).map_err(std::io::Error::other)?;
        let data = self.ghostdag_store.get_data(parent).map_err(std::io::Error::other)?;
        let finality = self.depth_manager.calc_finality_point(&data, header.pruning_point);
        let stable = self.reachability_service.try_is_chain_ancestor_of(anchor, finality).map_err(std::io::Error::other)?;
        Ok((finality, stable))
    }

    /// Both controls are authenticated against the candidate's selected parent.
    /// The wire carries opening data and selected block references, never a caller-supplied seed.
    fn resolve_common_tb1_role(
        &self,
        candidate: &Block,
        parent: Hash64,
        state: &PalwChainStateV2,
        payload: &[u8],
        mut unspent: impl FnMut(&kaspa_consensus_core::tx::TransactionOutpoint) -> Option<u64>,
    ) -> Result<Option<Qf1TerminalUpdate>, PalwLocalTransitionFaultV1> {
        use kaspa_consensus_core::palw_tb1::{
            common_role::{CommonRoleFreeze, CommonRoleTerms, RoleSource},
            release_batch_carrier::verified_role_seed_at_parent,
        };
        let params = &self.native_redemption_params_v33;
        if !params.palw_tb1_common_roles_active_at(candidate.header.daa_score) {
            return Ok(None);
        }
        fn unavailable<E>(_: E) -> PalwLocalTransitionFaultV1 {
            PalwLocalTransitionFaultV1::Context(HistoryUnavailable)
        }
        let Some(recovery) = RoleSource::selected(state).map_err(unavailable)? else { return Ok(None) };
        let history = CloseHistory(self, Some(state));
        let schedule = recovery.schedule();
        let span = schedule.vss_and_freeze_blue[4] - schedule.vss_and_freeze_blue[0];
        let Some((tag, data)) = payload.split_first_chunk::<8>() else { return Ok(None) };
        let Some((cut, data)) = data.split_first_chunk::<64>() else { return Ok(None) };
        let cut = Hash64::from_bytes(*cut);
        let round = recovery.round();
        let frozen = state.tb1_common_role_freeze(round).map_err(unavailable)?;
        match tag {
            b"TB1CRF01" => {
                use kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::role_lock;
                if frozen.is_some() {
                    return Ok(None);
                }
                let Ok(terms) = borsh::from_slice::<CommonRoleTerms>(data) else { return Ok(None) };
                if role_lock::applies(params, state, &recovery).map_err(unavailable)? {
                    let checked = role_lock::Checked::verify(
                        params,
                        state,
                        &history,
                        cut,
                        terms,
                        candidate.hash(),
                        candidate.header.blue_score,
                        candidate.header.daa_score,
                        unspent,
                    );
                    return Ok(private_tb1_evidence_result(checked)?.map(|row| Qf1TerminalUpdate::SelectedRoleFreeze(Box::new(row))));
                }
                if !schedule.accepts_role_freeze_at(candidate.header.blue_score, candidate.header.daa_score) {
                    return Ok(None);
                }
                if !self.headers_store.has(cut).map_err(unavailable)? {
                    return Ok(None);
                }
                let Some(ready) = private_tb1_evidence_result(recovery.read_ready(&history, parent, cut, span))? else {
                    return Ok(None);
                };
                Ok(CommonRoleFreeze::from_parent(
                    params,
                    state,
                    &recovery,
                    &ready,
                    terms,
                    candidate.hash(),
                    candidate.header.blue_score,
                    candidate.header.daa_score,
                    unspent,
                )
                .ok()
                .map(|freeze| Qf1TerminalUpdate::CommonRoleFreeze(Box::new(freeze))))
            }
            b"TB1CRA01" => {
                let Some(freeze) = frozen else { return Ok(None) };
                // This freeze can predate the release contract. Only the block
                // accepting the assignment determines whether it needs the index.
                if freeze.terms.check_release_storage_at(params, candidate.header.daa_score).is_err() {
                    return Ok(None);
                }
                let Ok(batch) = <[u8; 64]>::try_from(data) else { return Ok(None) };
                let batch = Hash64::from_bytes(batch);
                if cut != freeze.ready_cut
                    || !self.headers_store.has(batch).map_err(unavailable)?
                    || !(schedule.release_from_daa..schedule.deadline_exclusive_daa).contains(&candidate.header.daa_score)
                    || !history.is_chain_ancestor_of(batch, parent).map_err(unavailable)?
                {
                    return Ok(None);
                }
                let batch_daa = history.get_header(batch).map_err(unavailable)?.daa_score;
                use kaspa_consensus_core::palw_tb1::split_windows::Service;
                if !state
                    .tb1_split_permits(recovery.plan_id(), RecoveryPurpose::Role, Service::Release, batch_daa)
                    .map_err(unavailable)?
                    || !state
                        .tb1_split_permits(recovery.plan_id(), RecoveryPurpose::Role, Service::Certificate, candidate.header.daa_score)
                        .map_err(unavailable)?
                {
                    return Ok(None);
                }
                let pre_batch = history.get_selected_parent_hash(batch).map_err(unavailable)?;
                use kaspa_consensus_core::palw_tb1::{rebootstrap::RecoveryPurpose, short_freeze::ReleaseAuthority};
                let Some(authority) = private_tb1_evidence_result(ReleaseAuthority::at_close(
                    params,
                    state,
                    &recovery,
                    RecoveryPurpose::Role,
                    freeze.block,
                    freeze.id(),
                ))?
                else {
                    return Ok(None);
                };
                let ready_for_publication = match authority {
                    ReleaseAuthority::NativeFinality => {
                        self.tb1_recovery_anchor_at_parent(pre_batch, freeze.block).map_err(unavailable)?.1
                    }
                    ReleaseAuthority::ShortCertificate(certificate) => {
                        // The lookup state includes later blocks. Prove the certificate already existed
                        // when the batch could first expose its shares on this branch.
                        certificate == pre_batch || history.is_chain_ancestor_of(certificate, pre_batch).map_err(unavailable)?
                    }
                };
                if !ready_for_publication {
                    return Ok(None);
                }
                let stable = history.get_header(pre_batch).map_err(unavailable)?;
                let closed = history.get_header(freeze.block).map_err(unavailable)?;
                let block = history.get_block(batch).map_err(unavailable)?;
                let Some(seed) = private_tb1_evidence_result(verified_role_seed_at_parent(
                    params,
                    &history,
                    state,
                    &block,
                    &recovery,
                    &freeze,
                    &closed,
                    &stable,
                    &candidate.header,
                    params.max_block_mass as usize,
                ))?
                else {
                    return Ok(None);
                };
                let Ok(assignment) = freeze.assignment(round, freeze.id(), &seed, candidate.hash(), parent) else { return Ok(None) };
                for seat in &assignment.seats {
                    let Some(bond) = state.bond(&seat.bond) else { return Ok(None) };
                    if bond.operator_id != seat.operator || unspent(&seat.bond.0).is_none_or(|balance| balance < bond.collateral) {
                        return Ok(None);
                    }
                }
                let Some(decision) =
                    private_tb1_evidence_result(kaspa_consensus_core::palw_tb1::common_role::handover::generation::derive(
                        params,
                        state,
                        &recovery,
                        &freeze,
                        &assignment,
                        candidate.header.blue_score,
                        candidate.header.daa_score,
                    ))?
                else {
                    return Ok(None);
                };
                Ok(Some(Qf1TerminalUpdate::CommonRoleAssignment(Box::new(assignment), decision.map(Box::new))))
            }
            _ => Ok(None),
        }
    }

    pub(super) fn resolve_initial_tb1_recovery(
        &self,
        candidate: &Block,
        parent: Hash64,
        state: &PalwChainStateV2,
        mut lookup: impl FnMut(&kaspa_consensus_core::tx::TransactionOutpoint) -> Option<kaspa_consensus_core::tx::UtxoEntry>,
    ) -> Result<Option<Qf1TerminalUpdate>, PalwLocalTransitionFaultV1> {
        // active_at checks every required native policy. Each issuer below then
        // authenticates the exact original lease/profile and selected parent.
        let minimal_profile_available = self.native_redemption_params_v33.palw_fast_final600_at(candidate.header.daa_score).is_some();
        if let Some(tx) = candidate.transactions.iter().find(|tx| {
            tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
                && kaspa_consensus_core::palw_fast_final600::offer::is_payload(&tx.payload)
        }) {
            if candidate
                .transactions
                .iter()
                .filter(|tx| tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE)
                .count()
                != 1
                || state.last_point().is_none_or(|point| point.block != parent)
                || !minimal_profile_available
            {
                return Ok(None);
            }
            let locks = self.palw_v2_locked_bond_outpoints(state, candidate.header.daa_score)?;
            let point = PalwBlockContextV2 {
                block: candidate.hash(),
                daa_score: candidate.header.daa_score,
                blue_score: candidate.header.blue_score,
                subsidy: self.coinbase_manager.calc_block_subsidy(candidate.header.daa_score),
            };
            let checked = kaspa_consensus_core::palw_state_v2::fast_jobs::verify_admission(
                &self.native_redemption_params_v33,
                &CloseHistory(self, Some(state)),
                state,
                point,
                &tx.payload,
                |input| candidate.transactions.iter().any(|tx| tx.inputs.iter().any(|i| i.previous_outpoint == *input)),
                &mut lookup,
                |input| locks.contains(input),
            );
            return Ok(private_tb1_evidence_result(checked)?.map(|proof| Qf1TerminalUpdate::FastJobOffer(Box::new(proof))));
        }
        if candidate.transactions.iter().any(|tx| {
            tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
                && tx.payload.starts_with(kaspa_consensus_core::palw_state_v2::fast_jobs::execution::TAG)
        }) {
            if state.last_point().is_none_or(|p| p.block != parent) || !minimal_profile_available {
                return Ok(None);
            }
            let point = PalwBlockContextV2 {
                block: candidate.hash(),
                daa_score: candidate.header.daa_score,
                blue_score: candidate.header.blue_score,
                subsidy: self.coinbase_manager.calc_block_subsidy(candidate.header.daa_score),
            };
            let checked = kaspa_consensus_core::palw_state_v2::fast_jobs::execution::verify(
                &self.native_redemption_params_v33,
                &CloseHistory(self, Some(state)),
                state,
                point,
                candidate,
            );
            return Ok(private_tb1_evidence_result(checked)?.map(|p| Qf1TerminalUpdate::FastExecClose(Box::new(p))));
        }
        let mut unspent = |point: &kaspa_consensus_core::tx::TransactionOutpoint| lookup(point).map(|entry| entry.amount);
        if let Some(tx) = candidate.transactions.iter().find(|tx| {
            tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
                && tx.payload.starts_with(kaspa_consensus_core::palw_minimal_review_v1::operator::TAG)
        }) {
            if candidate
                .transactions
                .iter()
                .filter(|tx| tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE)
                .count()
                != 1
                || state.last_point().is_none_or(|point| point.block != parent)
                || !minimal_profile_available
            {
                return Ok(None);
            }
            let point = PalwBlockContextV2 {
                block: candidate.hash(),
                daa_score: candidate.header.daa_score,
                blue_score: candidate.header.blue_score,
                subsidy: self.coinbase_manager.calc_block_subsidy(candidate.header.daa_score),
            };
            let checked = kaspa_consensus_core::palw_state_v2::minimal_operator::verify_admission(
                &self.native_redemption_params_v33,
                state,
                point,
                &tx.payload,
                |source| {
                    if candidate.transactions.iter().any(|tx| tx.inputs.iter().any(|input| input.previous_outpoint == *source)) {
                        None
                    } else {
                        unspent(source)
                    }
                },
            );
            return Ok(
                private_tb1_evidence_result(checked)?.map(|receipt| Qf1TerminalUpdate::MinimalOperatorRegistration(Box::new(receipt)))
            );
        }
        if let Some(tx) = candidate.transactions.iter().find(|tx| {
            tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
                && (tx.payload.starts_with(kaspa_consensus_core::palw_minimal_review_v1::miner::MINER_ADMISSION_TAG)
                    || tx.payload.starts_with(kaspa_consensus_core::palw_minimal_review_v1::APPROVAL_TAG)
                    || tx.payload.starts_with(kaspa_consensus_core::palw_minimal_review_v1::court::WORK_FAULT_TAG))
        }) {
            if candidate
                .transactions
                .iter()
                .filter(|tx| tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE)
                .count()
                != 1
                || state.last_point().is_none_or(|point| point.block != parent)
                || !minimal_profile_available
            {
                return Ok(None);
            }
            let point = PalwBlockContextV2 {
                block: candidate.hash(),
                daa_score: candidate.header.daa_score,
                blue_score: candidate.header.blue_score,
                subsidy: self.coinbase_manager.calc_block_subsidy(candidate.header.daa_score),
            };
            let checked = kaspa_consensus_core::palw_state_v2::minimal_review::verify_admission(
                &self.native_redemption_params_v33,
                &CloseHistory(self, Some(state)),
                state,
                point,
                &tx.payload,
            );
            return Ok(private_tb1_evidence_result(checked)?.map(|receipt| Qf1TerminalUpdate::MinimalReview(Box::new(receipt))));
        }
        if let Some(tx) = candidate.transactions.iter().find(|tx| {
            tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
                && (tx.payload.starts_with(kaspa_consensus_core::palw_tb1::fast_cycle_vss::PUBLIC_TAG)
                    || tx.payload.starts_with(kaspa_consensus_core::palw_tb1::fast_cycle_vss::READY_TAG))
        }) {
            if candidate
                .transactions
                .iter()
                .filter(|tx| tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE)
                .count()
                != 1
                || state.last_point().is_none_or(|point| point.block != parent)
                || !minimal_profile_available
            {
                return Ok(None);
            }
            let point = PalwBlockContextV2 {
                block: candidate.hash(),
                daa_score: candidate.header.daa_score,
                blue_score: candidate.header.blue_score,
                subsidy: self.coinbase_manager.calc_block_subsidy(candidate.header.daa_score),
            };
            let checked = kaspa_consensus_core::palw_state_v2::fast_vss::verify_packet(
                &self.native_redemption_params_v33,
                &CloseHistory(self, Some(state)),
                state,
                point,
                &tx.payload,
                |source| {
                    if candidate.transactions.iter().any(|tx| tx.inputs.iter().any(|input| input.previous_outpoint == *source)) {
                        None
                    } else {
                        unspent(source)
                    }
                },
            );
            return Ok(private_tb1_evidence_result(checked)?.map(|receipt| Qf1TerminalUpdate::FastCyclePacket(Box::new(receipt))));
        }
        if let Some(tx) = candidate.transactions.iter().find(|tx| {
            tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
                && (tx.payload.starts_with(kaspa_consensus_core::palw_tb1::fast_cycle_release::SHORT_TAG)
                    || tx.payload.starts_with(kaspa_consensus_core::palw_tb1::fast_cycle_release::RELEASE_TAG)
                    || tx.payload.starts_with(kaspa_consensus_core::palw_tb1::fast_cycle_release::CERTIFICATE_TAG))
        }) {
            if candidate
                .transactions
                .iter()
                .filter(|tx| tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE)
                .count()
                != 1
                || state.last_point().is_none_or(|point| point.block != parent)
                || !minimal_profile_available
            {
                return Ok(None);
            }
            let point = PalwBlockContextV2 {
                block: candidate.hash(),
                daa_score: candidate.header.daa_score,
                blue_score: candidate.header.blue_score,
                subsidy: self.coinbase_manager.calc_block_subsidy(candidate.header.daa_score),
            };
            let checked = kaspa_consensus_core::palw_state_v2::fast_vss::verify_publication(
                &self.native_redemption_params_v33,
                &CloseHistory(self, Some(state)),
                state,
                point,
                &tx.payload,
                |source| {
                    if candidate.transactions.iter().any(|tx| tx.inputs.iter().any(|input| input.previous_outpoint == *source)) {
                        None
                    } else {
                        unspent(source)
                    }
                },
            );
            return Ok(private_tb1_evidence_result(checked)?.map(|receipt| Qf1TerminalUpdate::FastCyclePublication(Box::new(receipt))));
        }
        use kaspa_consensus_core::palw_tb1::{
            rebootstrap::{RecoveryReceipt, certificate_from_block},
            vss_public::successor_ready::{JOINT_READY_TAG, joint_ready_at_parent},
        };
        if self.native_redemption_params_v33.palw_tb1_common_roles_active_at(candidate.header.daa_score) {
            use kaspa_consensus_core::palw_tb1::vss_public::successor_ready::{
                COMMON_JOINT_TAG, CommonVssEpoch, common_joint_ready_at_parent,
            };
            use kaspa_consensus_core::palw_tb1::{common_rebootstrap, stage_capacity::Allocation};
            use kaspa_consensus_core::{palw_tb1::common_keys, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
            if let Some(tx) = candidate.transactions.iter().find(|tx| {
                tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
                    && tx.payload.starts_with(kaspa_consensus_core::palw_fast_final600::cycle::LEASE_TAG)
            }) {
                if candidate.transactions.iter().filter(|row| row.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE).count() != 1
                    || state.last_point().is_none_or(|point| point.block != parent)
                    || !minimal_profile_available
                {
                    return Ok(None);
                }
                let checked = kaspa_consensus_core::palw_state_v2::fast_cycle::verify_admission(
                    &self.native_redemption_params_v33,
                    &CloseHistory(self, Some(state)),
                    state,
                    candidate.hash(),
                    candidate.header.daa_score,
                    &tx.payload,
                    &mut unspent,
                );
                return Ok(private_tb1_evidence_result(checked)?.map(|receipt| Qf1TerminalUpdate::FastCycleLease(Box::new(receipt))));
            }
            if let Some(tx) = candidate.transactions.iter().find(|tx| {
                tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
                    && (tx.payload.starts_with(common_rebootstrap::TAG) || tx.payload.starts_with(common_rebootstrap::KEY_BOUND_TAG))
            }) {
                let unavailable = |_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable);
                if candidate.transactions.iter().filter(|row| row.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE).count() != 1
                    || state.tb1_initial_recovery().map_err(unavailable)?.is_some()
                    || state.tb1_common_initial_recovery().map_err(unavailable)?.is_some()
                {
                    return Ok(None);
                }
                let verified = if tx.payload.starts_with(common_rebootstrap::KEY_BOUND_TAG) {
                    common_rebootstrap::verify_key_bound_certificate(
                        &tx.payload,
                        &self.native_redemption_params_v33,
                        state,
                        candidate.header.daa_score,
                        candidate.header.blue_score,
                        &mut unspent,
                    )
                    .map(|(terms, keys)| (terms, Some(Box::new(keys))))
                } else {
                    common_rebootstrap::verify_certificate(
                        &tx.payload,
                        &self.native_redemption_params_v33,
                        state,
                        candidate.header.daa_score,
                        candidate.header.blue_score,
                        &mut unspent,
                    )
                    .map(|terms| (terms, None))
                };
                let Ok((terms, authorization)) = verified else { return Ok(None) };
                if self.palw_tb1_bootstrap_plan_at(candidate.header.daa_score) != Some(terms.predecessor)
                    || state.tb1_bootstrap_prepared_block(parent, terms.predecessor).map_err(unavailable)?.is_some()
                    || !self.tb1_recovery_anchor_at_parent(parent, terms.stable_anchor).map_err(unavailable)?.1
                {
                    return Ok(None);
                }
                let Some(allocation) = Allocation::check(
                    &self.native_redemption_params_v33,
                    state,
                    terms.assignment(),
                    &terms.plan,
                    candidate.header.blue_score,
                    candidate.header.daa_score,
                    terms.terms.evidence_until_exclusive,
                )
                .map_err(unavailable)?
                else {
                    return Ok(None);
                };
                return Ok(Some(Qf1TerminalUpdate::CommonRecovery(
                    Box::new(common_rebootstrap::CommonRecoveryReceipt { block: candidate.hash(), parent, terms }),
                    Box::new(allocation),
                    authorization,
                )));
            }
            let mut lifecycle = candidate.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE);
            let first = lifecycle.next();
            if let Some(tx) = first.filter(|t| t.payload.starts_with(observed_joint::TAG)) {
                if lifecycle.next().is_some() || tx.inputs.is_empty() || tx.payload.len() != 72 {
                    return Ok(None);
                }
                let Some(marker) = candidate
                    .transactions
                    .first()
                    .filter(|tx| tx.is_coinbase())
                    .and_then(|tx| coinbase_payload_extra_data(&tx.payload))
                    .and_then(palw_coinbase_marker)
                else {
                    return Ok(None);
                };
                let Some(checked) = private_tb1_evidence_result(observed_joint::CheckedJoint::verify(
                    &self.native_redemption_params_v33,
                    state,
                    &CloseHistory(self, Some(state)),
                    parent,
                    &candidate.header,
                    &tx.payload,
                ))?
                else {
                    return Ok(None);
                };
                if marker != checked.marker().as_bytes() {
                    return Ok(None);
                }
                return Ok(Some(Qf1TerminalUpdate::SelectedJoint(Box::new(checked))));
            }
            if let Some(assignment) = first.and_then(|tx| tx.payload.strip_prefix(COMMON_JOINT_TAG))
                && lifecycle.next().is_none()
            {
                let unavailable = |_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable);
                let Some(epoch) = CommonVssEpoch::from_state(state).map_err(unavailable)? else { return Ok(None) };
                if assignment != epoch.assignment.as_byte_slice()
                    || state.tb1_common_joint_ready(epoch.assignment).map_err(unavailable)?.is_some()
                {
                    return Ok(None);
                }
                if private_tb1_evidence_result(
                    kaspa_consensus_core::palw_tb1::common_role::handover::generation::receipt::check_paid(
                        &self.native_redemption_params_v33,
                        state,
                        &epoch,
                        candidate.header.blue_score,
                        candidate.header.daa_score,
                    ),
                )?
                .is_none()
                {
                    return Ok(None);
                }
                let evidence = private_tb1_evidence_result(common_joint_ready_at_parent(
                    &CloseHistory(self, Some(state)),
                    &epoch,
                    parent,
                    candidate,
                ))?;
                let Some(ready) = evidence.flatten() else { return Ok(None) };
                let Some(pair) = private_tb1_evidence_result(QualifiedExecPanel::from_common_ready(state, &epoch, &ready))? else {
                    return Ok(None);
                };
                let marker = candidate
                    .transactions
                    .first()
                    .filter(|tx| tx.is_coinbase())
                    .and_then(|tx| coinbase_payload_extra_data(&tx.payload))
                    .and_then(palw_coinbase_marker);
                if marker != Some(pair.commitment()) {
                    return Ok(None);
                }
                return Ok(Some(Qf1TerminalUpdate::CommonJointReady(Box::new(ready), Hash64::from_bytes(pair.commitment()))));
            }
            let mut packets = candidate.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE);
            if let Some(tx) = packets.find(|tx| common_keys::is_binding(&tx.payload)) {
                if candidate.transactions.iter().filter(|row| row.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE).count() != 1 {
                    return Ok(None);
                }
                if tx.payload.starts_with(common_keys::SPLIT_TAG)
                    || tx.payload.starts_with(common_keys::EVENT_TAG)
                    || tx.payload.starts_with(common_keys::SCHEDULE_TAG)
                {
                    use kaspa_consensus_core::palw_tb1::split_contract;
                    if !split_contract::active(&self.native_redemption_params_v33, candidate.header.daa_score)
                        || !split_contract::on_held_history(
                            &self.native_redemption_params_v33,
                            &CloseHistory(self, Some(state)),
                            parent,
                        )
                        .map_err(|_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable))?
                    {
                        return Ok(None);
                    }
                }
                let binding = match self.tb1_verify_key_binding_at(
                    &tx.payload,
                    state,
                    self.palw_network_domain_v2(),
                    candidate.header.daa_score,
                ) {
                    Ok(binding) => binding,
                    Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => return Ok(None),
                    Err(_) => return Err(PalwLocalTransitionFaultV1::Context(HistoryUnavailable)),
                };
                let keys = binding.binding();
                if !state
                    .tb1_mining_duty_backed(keys.assignment, usize::from(keys.seat), candidate.header.daa_score, &mut unspent)
                    .map_err(|_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable))?
                {
                    return Ok(None);
                }
                return Ok(Some(Qf1TerminalUpdate::CommonDutyKeys(Box::new(binding))));
            }
            use kaspa_consensus_core::palw_tb1::common_role::handover;
            use kaspa_consensus_core::palw_tb1::release_batch_carrier::common_conflict;
            let mut carriers = candidate.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE);
            let first = carriers.next();
            if let Some(tx) = first
                && tx.payload.starts_with(kaspa_consensus_core::palw_tb1::short_freeze::TAG)
                && carriers.clone().next().is_none()
            {
                let verified = kaspa_consensus_core::palw_tb1::short_freeze::ShortFreeze::verify_at_parent(
                    &self.native_redemption_params_v33,
                    &CloseHistory(self, Some(state)),
                    state,
                    parent,
                    candidate.hash(),
                    candidate.header.blue_score,
                    candidate.header.daa_score,
                    &tx.payload,
                );
                return Ok(private_tb1_evidence_result(verified)?.map(|v| Qf1TerminalUpdate::ShortFreeze(Box::new(v))));
            }
            if let Some(tx) = first
                && tx.payload.starts_with(handover::authorization::TAG)
                && carriers.clone().next().is_none()
            {
                let verified = handover::authorization::Verified::at_parent(
                    &self.native_redemption_params_v33,
                    state,
                    candidate.hash(),
                    parent,
                    candidate.header.blue_score,
                    candidate.header.daa_score,
                    &tx.payload,
                    &mut unspent,
                );
                return Ok(private_tb1_evidence_result(verified)?
                    .flatten()
                    .map(|v| Qf1TerminalUpdate::CohortAuthorization(Box::new(v))));
            }
            if let Some(tx) = first
                && tx.payload.starts_with(handover::TAG)
                && carriers.clone().next().is_none()
            {
                let checked = handover::Handover::open(
                    state,
                    candidate.hash(),
                    parent,
                    candidate.header.blue_score,
                    candidate.header.daa_score,
                    &tx.payload,
                )
                .map_err(|_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable))?;
                let Some(receipt) = checked else { return Ok(None) };
                let Some(duty) = state
                    .tb1_common_service_duty(receipt.assignment)
                    .map_err(|_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable))?
                else {
                    return Ok(None);
                };
                let Some(allocation) = Allocation::check(
                    &self.native_redemption_params_v33,
                    state,
                    receipt.assignment,
                    &receipt.plan,
                    candidate.header.blue_score,
                    candidate.header.daa_score,
                    duty.evidence_until_exclusive,
                )
                .map_err(|_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable))?
                else {
                    return Ok(None);
                };
                let Some(policy) = self.native_redemption_params_v33.palw_tb1_stage_capacity_policy() else { return Ok(None) };
                let unavailable = |_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable);
                let current = kaspa_consensus_core::palw_tb1::common_role::RoleSource::selected(state).map_err(unavailable)?;
                let Some(current) = current else { return Ok(None) };
                let authenticated = state.tb1_cohort_authority(current.plan_id()).map_err(unavailable)?.is_some();
                if authenticated != policy.authenticated_handover {
                    return Ok(None);
                }
                let mut permit = None;
                if authenticated {
                    let statement =
                        handover::authorization::Statement::selected(&self.native_redemption_params_v33, state, &receipt.opening);
                    let Some((statement, _)) = private_tb1_evidence_result(statement)? else { return Ok(None) };
                    let id = statement.id();
                    if statement.freeze != receipt.assignment
                        || statement.generation != receipt.epoch_number
                        || state.tb1_cohort_authority(receipt.assignment).map_err(unavailable)? != Some(id)
                        || !state
                            .tb1_cohort_successor(statement.parent_authority)
                            .map_err(unavailable)?
                            .is_some_and(|[assignment, cohort, _]| assignment == receipt.assignment && cohort == id)
                    {
                        return Ok(None);
                    }
                    let daa = candidate.header.daa_score;
                    let Some(checked) = private_tb1_evidence_result(handover::restart::ledger::admission(
                        &self.native_redemption_params_v33,
                        state,
                        &statement,
                        daa,
                    ))?
                    .flatten() else {
                        return Ok(None);
                    };
                    if checked.requires_funding()
                        && !handover::restart::all_seats_backed(|seat| {
                            state.tb1_mining_duty_backed(receipt.assignment, seat, daa, &mut unspent).map_err(std::io::Error::other)
                        })
                        .map_err(unavailable)?
                    {
                        return Ok(None);
                    }
                    permit = Some(checked);
                }
                return Ok(Some(Qf1TerminalUpdate::CommonHandover(Box::new(receipt), Box::new(allocation), permit)));
            }
            if let Some(tx) = first
                && tx.payload.starts_with(common_conflict::TAG)
                && carriers.next().is_none()
            {
                let daa = candidate.header.daa_score;
                if !common_conflict::is_schedule_evidence(&tx.payload) {
                    let checked = common_conflict::verify(state, candidate.hash(), parent, daa, tx, lookup)
                        .map_err(|_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable))?;
                    return Ok(checked.map(Qf1TerminalUpdate::CommonReleaseConflict));
                }
                let native = CloseHistory(self, Some(state));
                let source =
                    common_conflict::NativeEvidence { state, parent, daa, native: &native, policy: self.exec_schedule_policy_at(daa) };
                let checked = source.transaction(
                    candidate.hash(),
                    tx,
                    |at| self.tb1_template_parent_state(at).map_err(std::io::Error::other),
                    lookup,
                );
                return Ok(private_tb1_evidence_result(checked)?.flatten().map(Qf1TerminalUpdate::CommonReleaseConflict));
            }
        }
        use kaspa_consensus_core::{palw_tb1::rebootstrap::registration_from_payload, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
        let mut controls = candidate.transactions.iter().filter(|tx| {
            tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
                && [b"TB1LSE01", b"TB1LEND1", b"TB1RCV01", JOINT_READY_TAG, b"TB1CRF01", b"TB1CRA01"]
                    .iter()
                    .any(|tag| tx.payload.starts_with(tag.as_slice()))
        });
        let Some(control) = controls.next() else { return Ok(None) };
        if controls.next().is_some() {
            return Ok(None);
        }
        if control.payload.starts_with(b"TB1CRF01") || control.payload.starts_with(b"TB1CRA01") {
            return self.resolve_common_tb1_role(candidate, parent, state, &control.payload, unspent);
        }
        if !self.native_redemption_params_v33.palw_t12_initial_recovery_active_at(candidate.header.daa_score) {
            return Ok(None);
        }
        if self.native_redemption_params_v33.palw_tb1_common_roles_active_at(candidate.header.daa_score)
            && kaspa_consensus_core::palw_tb1::rebootstrap::opens_dedicated_holder_obligation(&control.payload)
        {
            return Ok(None);
        }
        if let Some(plan) = control.payload.strip_prefix(JOINT_READY_TAG) {
            let unavailable = |_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable);
            let Some(recovery) = state.tb1_initial_recovery().map_err(unavailable)? else { return Ok(None) };
            if plan != recovery.statement.successor.as_byte_slice()
                || state.tb1_successor_joint_ready().map_err(unavailable)?.is_some()
                || !state
                    .tb1_recovery_holders_funded(&recovery.holders, &recovery.plan, candidate.header.daa_score, unspent)
                    .map_err(unavailable)?
            {
                return Ok(None);
            }
            let evidence =
                private_tb1_evidence_result(joint_ready_at_parent(&CloseHistory(self, Some(state)), &recovery, parent, candidate))?;
            return Ok(evidence.flatten().map(|ready| Qf1TerminalUpdate::JointReady(Box::new(ready))));
        }
        if control.payload.starts_with(b"TB1LSE01") {
            let Some(lease) = registration_from_payload(
                &control.payload,
                self.native_ruleset_at(candidate.header.daa_score),
                state,
                candidate.header.daa_score,
            ) else {
                return Ok(None);
            };
            let Some(bond) = state.bond(&lease.funding) else { return Ok(None) };
            let sequence = state.bmr1_source(lease.funding).map_or(0, |source| source.sequence);
            if sequence.checked_add(1) != Some(lease.lot_index)
                || unspent(&lease.funding.0).is_none_or(|amount| amount < bond.collateral)
            {
                return Ok(None);
            }
            return Ok(Some(Qf1TerminalUpdate::HolderLeaseOpen(Box::new(lease))));
        }
        if let Some(bytes) = control.payload.strip_prefix(b"TB1LEND1") {
            let Ok(raw) = bytes.try_into() else { return Ok(None) };
            let id = Hash64::from_bytes(raw);
            let expired = state
                .tb1_expired_unused_lease(id, candidate.header.daa_score)
                .map_err(|_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable))?;
            return Ok(expired.map(|_| Qf1TerminalUpdate::HolderLeaseExpire(id)));
        }
        let Ok(Some((statement, plan, holders))) =
            certificate_from_block(candidate, self.native_ruleset_at(candidate.header.daa_score))
        else {
            return Ok(None);
        };
        if state.tb1_initial_recovery().map_err(|_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable))?.is_some()
            || self.palw_tb1_bootstrap_plan_at(candidate.header.daa_score) != Some(statement.predecessor)
            || plan
                .rounds
                .iter()
                .any(|r| r.vss_and_freeze_blue[0] <= candidate.header.blue_score || r.release_from_daa <= candidate.header.daa_score)
        {
            return Ok(None);
        }
        let unavailable = |_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable);
        if !state.tb1_recovery_holders_funded(&holders, &plan, candidate.header.daa_score, unspent).map_err(unavailable)? {
            return Ok(None);
        }
        if state.tb1_bootstrap_prepared_block(parent, statement.predecessor).map_err(unavailable)?.is_some() {
            return Ok(None);
        }
        if !self.tb1_recovery_anchor_at_parent(parent, statement.stable_anchor).map_err(unavailable)?.1 {
            return Ok(None);
        }
        let receipt = RecoveryReceipt { block: candidate.hash(), parent, statement, plan, holders };
        Ok(Some(Qf1TerminalUpdate::Recovery(Box::new(receipt))))
    }

    pub(super) fn resolve_private_tb1_preparation(
        &self,
        candidate: &Block,
        parent: Hash64,
    ) -> Result<Option<Qf1TerminalUpdate>, PalwLocalTransitionFaultV1> {
        let Some(plan) = self.palw_tb1_bootstrap_plan_at(candidate.header.daa_score) else { return Ok(None) };
        match kaspa_consensus_core::palw_tb1::bootstrap::verify_bootstrap_preparation(
            &CloseHistory(self, None),
            plan,
            self.palw_network_domain_v2().as_bytes(),
            parent,
            candidate,
        ) {
            Ok(receipt) => Ok(receipt.map(Qf1TerminalUpdate::Preparation)),
            Err(error) => private_tb1_evidence_result(Err(error)),
        }
    }

    fn panel_exec_source<'a>(
        &self,
        daa: u64,
        history: &'a CloseHistory<'_>,
        previously_retained: bool,
    ) -> kaspa_consensus_core::palw_tb1::panel_policy::PanelExecSource<'a> {
        use kaspa_consensus_core::palw_tb1::panel_policy::PanelExecSource;
        if self.palw_current_protocol_active_at(daa) {
            PanelExecSource::RetainedOrHistorical(history)
        } else if previously_retained {
            PanelExecSource::Retained
        } else {
            PanelExecSource::History(history)
        }
    }

    pub(super) fn resolve_private_tb1_panel_close(
        &self,
        candidate: &Block,
        parent: Hash64,
        state: &PalwChainStateV2,
    ) -> Result<Option<Qf1TerminalUpdate>, PalwLocalTransitionFaultV1> {
        let Some(policy) = self.palw_tb1_panel_policy_at(candidate.header.daa_score) else { return Ok(None) };
        let Some(rules) = self.private_moe2_exec_rules else { return Ok(None) };
        let history = CloseHistory(self, Some(state));
        match kaspa_consensus_core::palw_tb1::panel_policy::verify_pinned_panel_close(
            (&history, &self.native_redemption_params_v33),
            self.panel_exec_source(
                candidate.header.daa_score,
                &history,
                self.native_redemption_params_v33.private_retained_exec_roots(),
            ),
            policy,
            rules.chain,
            parent,
            state,
            candidate,
            rules.max_block_mass as usize,
        ) {
            Ok(receipt) => Ok(receipt.map(|(close, draw)| {
                let retain_draw = self.native_redemption_params_v33.private_retained_panel_draw()
                    || self.palw_current_protocol_active_at(candidate.header.daa_score);
                Qf1TerminalUpdate::PanelClose(close, retain_draw.then_some(draw))
            })),
            Err(error) => private_tb1_evidence_result(Err(error)),
        }
    }

    pub(super) fn resolve_private_tb1_certificate(
        &self,
        candidate: &Block,
        parent: Hash64,
        state: &PalwChainStateV2,
    ) -> Result<Option<Qf1TerminalUpdate>, PalwLocalTransitionFaultV1> {
        let Some(rules) = self.private_moe2_exec_rules.filter(|rules| candidate.header.daa_score >= rules.private_from) else {
            return Ok(None);
        };
        let close_limit = rules.max_block_mass as usize;
        if let Ok(Some(reference)) = ExecCertificateReference::from_block(candidate) {
            if state.tb1_exec_certificate(reference.close).is_some() {
                return Ok(None);
            }
            let Some((observation, settlement, limits)) = self.tb1_certificate_views(
                state,
                parent,
                reference.close,
                reference.batch,
                Tb1MiningPurpose::Exec,
                close_limit,
                candidate.header.blue_score,
                candidate.header.daa_score,
            )?
            else {
                return Ok(None);
            };
            return private_tb1_evidence_result(
                verify_prepared_exec_certificate(
                    &CloseHistory(self, Some(state)),
                    parent,
                    state,
                    reference.close,
                    close_limit,
                    &observation,
                    &settlement,
                    reference.batch,
                    candidate,
                    limits,
                )
                .map(Qf1TerminalUpdate::ExecCertificate),
            );
        }
        let Ok(Some(reference)) = PanelCertificateReference::from_block(candidate) else { return Ok(None) };
        if state.tb1_panel_certificate(reference.close).is_some() {
            return Ok(None);
        }
        let Some((observation, settlement, limits)) = self.tb1_certificate_views(
            state,
            parent,
            reference.close,
            reference.batch,
            Tb1MiningPurpose::Panel,
            close_limit,
            candidate.header.blue_score,
            candidate.header.daa_score,
        )?
        else {
            return Ok(None);
        };
        private_tb1_evidence_result(
            verify_retained_panel_certificate(
                &CloseHistory(self, Some(state)),
                parent,
                state,
                reference.close,
                close_limit,
                &observation,
                &settlement,
                reference.batch,
                candidate,
                limits,
            )
            .and_then(|receipt| {
                let history = CloseHistory(self, Some(state));
                // A public close accepted before the switch has no retained draw.
                // Preserve its original certificate semantics across the boundary.
                let public_draw = self.palw_current_protocol_active_at(candidate.header.daa_score)
                    && state.tb1_panel_draw_inputs(reference.close).is_some();
                let policy = if public_draw {
                    self.palw_tb1_panel_policy_at(candidate.header.daa_score)
                } else {
                    self.private_tb1_panel_policy
                };
                let draws = match policy {
                    Some(policy) => kaspa_consensus_core::palw_tb1::panel_policy::draw_pinned_panel(
                        if public_draw || self.native_redemption_params_v33.private_retained_panel_draw() {
                            None
                        } else {
                            Some(&history)
                        },
                        policy,
                        state,
                        &receipt,
                        candidate.header.daa_score,
                    )?,
                    None => Vec::new(),
                };
                Ok(Qf1TerminalUpdate::PanelCertificate { receipt, draws })
            }),
        )
    }

    fn tb1_native_publication_view(
        &self,
        state: &PalwChainStateV2,
        point: Hash64,
    ) -> Result<Option<PublicationView>, PalwLocalTransitionFaultV1> {
        let branch = self.restore_private_moe2_state_at(state, point).map_err(private_tb1_history_fault)?;
        Ok(self.native_selected_branch_settlement(branch)?.map(PublicationView::Finalized))
    }

    pub(crate) fn tb1_mining_batch_parent_stable(
        &self,
        state: &PalwChainStateV2,
        parent: Hash64,
        close: Hash64,
    ) -> std::io::Result<bool> {
        let history = CloseHistory(self, Some(state));
        let pruning = history.get_header(parent).map_err(std::io::Error::other)?.pruning_point;
        if !history.is_chain_ancestor_of(close, pruning).map_err(std::io::Error::other)? {
            return Ok(false);
        }
        let Some(view) =
            self.tb1_native_publication_view(state, parent).map_err(|err| std::io::Error::other(err.into_rule_error_v1()))?
        else {
            return Ok(false);
        };
        match view.check(&history, close, parent) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Pin both publication cuts to the authority selected by this round's own preparation.
    fn tb1_certificate_views(
        &self,
        state: &PalwChainStateV2,
        parent: Hash64,
        close: Hash64,
        release_batch: Hash64,
        purpose: Tb1MiningPurpose,
        limit: usize,
        blue: u64,
        daa: u64,
    ) -> Result<Option<(PublicationView, PublicationView, PublicationLimits)>, PalwLocalTransitionFaultV1> {
        let selected = match SelectedHolderFreeze::from_state(&CloseHistory(self, Some(state)), state, parent, close, purpose, limit) {
            Ok(selected) => selected,
            Err(err) if matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::InvalidData) => return Ok(None),
            Err(_) => return Err(PalwLocalTransitionFaultV1::Context(HistoryUnavailable)),
        };
        let round = selected.prepared.round();
        let missing = || PalwLocalTransitionFaultV1::Context(HistoryUnavailable);
        let event = matches!(&selected.prepared, PreparedMiningRound::Common { .. })
            && state.tb1_event_service(Hash64::from_bytes(round.schedule_id)).map_err(|_| missing())?;
        if daa >= round.deadline_exclusive_daa || (!event && daa < round.release_from_daa) {
            return Ok(None);
        }
        let Ok(limits) = selected.prepared.limits(limit) else { return Ok(None) };
        // Resolve the batch from the selected history. An arbitrary lookup
        // hash supplied by a candidate cannot make that history unavailable.
        let mut batch = parent;
        let (observation_point, batch_blue, batch_daa) = loop {
            self.check_shutdown_boundary()?;
            let header = self.headers_store.get_header(batch).map_err(|_| missing())?;
            if batch == close
                || (!event && header.daa_score < round.release_from_daa)
                || (event && header.blue_score <= round.close_blue_score)
            {
                return Ok(None);
            }
            let predecessor = self.ghostdag_store.get_selected_parent(batch).map_err(|_| missing())?;
            if batch == release_batch {
                break (predecessor, header.blue_score, header.daa_score);
            }
            batch = predecessor;
        };
        if let PreparedMiningRound::Common { .. } = &selected.prepared {
            use kaspa_consensus_core::palw_tb1::{
                common_role::RoleSource, rebootstrap::RecoveryPurpose, short_freeze::ReleaseAuthority,
            };
            let assignment = Hash64::from_bytes(round.schedule_id);
            let source = RoleSource::for_schedule(state, assignment).map_err(|_| missing())?;
            let Some(source @ RoleSource::Common(_)) = source else { return Ok(None) };
            let duty = match purpose {
                Tb1MiningPurpose::Exec => RecoveryPurpose::Exec,
                Tb1MiningPurpose::Panel => RecoveryPurpose::Panel,
                Tb1MiningPurpose::ModelAudit => return Ok(None),
            };
            use kaspa_consensus_core::palw_tb1::split_windows::Service;
            // KEY05 release capacity is checked against its authenticated source parent in
            // BranchPublicationGate. The selected certificate parent owns only the new certificate.
            if !kaspa_consensus_core::palw_tb1::common_role::handover::generation::receipt::permits(
                &self.native_redemption_params_v33,
                state,
                assignment,
                duty,
                Service::Certificate,
                blue,
                daa,
            )
            .map_err(|_| missing())?
                || (!event
                    && !state
                        .tb1_service_permits_at(assignment, duty, Service::Release, batch_blue, batch_daa)
                        .map_err(|_| missing())?)
                || !state.tb1_service_permits_at(assignment, duty, Service::Certificate, blue, daa).map_err(|_| missing())?
            {
                return Ok(None);
            }
            let Some(authority) = private_tb1_evidence_result(ReleaseAuthority::at_close(
                &self.native_redemption_params_v33,
                state,
                &source,
                duty,
                close,
                Hash64::from_bytes(selected.freeze_id),
            ))?
            else {
                return Ok(None);
            };
            if let ReleaseAuthority::ShortCertificate(certificate) = authority {
                // The receipt is read at parent. It must already have existed before the batch exposed its shares.
                if certificate != observation_point
                    && !self.reachability_service.try_is_chain_ancestor_of(certificate, observation_point).map_err(|_| missing())?
                {
                    return Ok(None);
                }
                return Ok(Some((
                    PublicationView::Short { point: observation_point, certificate },
                    PublicationView::Short { point: parent, certificate },
                    limits,
                )));
            }
        }
        for point in [observation_point, parent] {
            let pruning = self.headers_store.get_header(point).map_err(|_| missing())?.pruning_point;
            if !self.reachability_service.try_is_chain_ancestor_of(close, pruning).map_err(|_| missing())? {
                return Ok(None);
            }
        }
        let Some(observation) = self.tb1_native_publication_view(state, observation_point)? else {
            return Ok(None);
        };
        let Some(settlement) = self.tb1_native_publication_view(state, parent)? else {
            return Ok(None);
        };
        Ok(Some((observation, settlement, limits)))
    }

    /// Producer preflight only: an unpublished candidate view feeds the same
    /// branch-owned EXEC verifier as admission. No receipt or state is written.
    /// The real template still supplies its own coinbase, header, PoW and
    /// acceptance checks; the computed marker here is only the proposed freeze.
    pub(super) fn template_paid_exec_group_eligible(
        &self,
        point: &PalwBlockContextV2,
        selected_parent: Hash64,
        state: &PalwChainStateV2,
        transactions: &[&kaspa_consensus_core::tx::Transaction],
    ) -> bool {
        let check = || -> Option<()> {
            use kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2;
            let rules = self.private_moe2_exec_rules.filter(|rules| point.daa_score >= rules.private_from)?;
            let mut header = self.headers_store.get_header(selected_parent).ok()?.as_ref().clone();
            header.parents_by_level = vec![vec![selected_parent]].try_into().ok()?;
            header.blue_score = point.blue_score;
            header.daa_score = point.daa_score;
            header.pow_algo_id = kaspa_consensus_core::palw_heartbeat_v1::PALW_HEARTBEAT_ALGO_ID;
            header.palw_state_root = PalwCommittedOpeningV2::of(state, &self.native_redemption_params_v33)?.committed_root();
            header.palw_commitment.clear();
            let body: Vec<_> = transactions.iter().map(|tx| (*tx).clone()).collect();
            header.hash_merkle_root = kaspa_consensus_core::merkle::calc_hash_merkle_root(body.iter());
            header.try_finalize().ok()?;
            let candidate = Block::new(header, body);
            let candidate_point = PalwBlockContextV2 {
                block: candidate.hash(),
                daa_score: point.daa_score,
                blue_score: point.blue_score,
                subsidy: point.subsidy,
            };
            let (_, marker) = ExecCloseCarrier::candidate_hint(
                &candidate,
                selected_parent,
                rules.max_block_mass as usize,
                &self.native_redemption_params_v33,
            )
            .ok()?;
            self.verify_private_exec_close(&candidate_point, &candidate, selected_parent, state, rules, Some(marker))
                .ok()??
                .into_mining_reservation()
                .ok()?;
            Some(())
        };
        check().is_some()
    }

    pub(super) fn resolve_private_exec_close(
        &self,
        point: &PalwBlockContextV2,
        header: &Arc<Header>,
        selected_parent: Hash64,
        state: &PalwChainStateV2,
    ) -> Result<Option<VerifiedMoe2ExecClose>, PalwLocalTransitionFaultV1> {
        let Some(_) = self.private_moe2_exec_rules.filter(|rules| point.daa_score >= rules.private_from) else {
            return Ok(None);
        };
        let missing = || PalwLocalTransitionFaultV1::Context(HistoryUnavailable);
        let candidate = CloseHistory(self, Some(state)).get_block(header.hash).map_err(|_| missing())?;
        self.resolve_private_exec_close_from_block_v1(point, &candidate, selected_parent, state)
    }

    pub(super) fn resolve_private_exec_close_from_block_v1(
        &self,
        point: &PalwBlockContextV2,
        candidate: &Block,
        selected_parent: Hash64,
        state: &PalwChainStateV2,
    ) -> Result<Option<VerifiedMoe2ExecClose>, PalwLocalTransitionFaultV1> {
        let Some(rules) = self.private_moe2_exec_rules.filter(|rules| point.daa_score >= rules.private_from) else {
            return Ok(None);
        };
        let marker =
            candidate.transactions.first().and_then(|tx| coinbase_payload_extra_data(&tx.payload)).and_then(palw_coinbase_marker);
        self.verify_private_exec_close(point, candidate, selected_parent, state, rules, marker)
    }

    fn verify_private_exec_close(
        &self,
        point: &PalwBlockContextV2,
        candidate: &Block,
        selected_parent: Hash64,
        state: &PalwChainStateV2,
        rules: kaspa_consensus_core::palw_tb1::moe2_exec_close::Moe2ExecCloseRules,
        marker: Option<[u8; 64]>,
    ) -> Result<Option<VerifiedMoe2ExecClose>, PalwLocalTransitionFaultV1> {
        let missing = || PalwLocalTransitionFaultV1::Context(HistoryUnavailable);
        let Ok((preparation, expected_marker)) = ExecCloseCarrier::candidate_hint(
            candidate,
            selected_parent,
            rules.max_block_mass as usize,
            &self.native_redemption_params_v33,
        ) else {
            return Ok(None);
        };
        if marker != Some(expected_marker) {
            return Ok(None);
        }
        let Some(rounds) = state.tb1_prepared_mining_pair(preparation, selected_parent).map_err(|_| missing())? else {
            return Ok(None);
        };
        let history = CloseHistory(self, Some(state));
        if !history.is_chain_ancestor_of(preparation, selected_parent).map_err(|_| missing())? {
            return Ok(None);
        }
        let quote_parent = history.get_selected_parent_hash(preparation).map_err(|_| missing())?;
        let price_state = self.restore_private_moe2_state_at(state, quote_parent).map_err(private_tb1_history_fault)?;
        match verify_exec_close_with_rules(
            &history,
            &self.native_redemption_params_v33,
            rules,
            point,
            candidate,
            selected_parent,
            |_, expected| Ok(marker.as_ref() == Some(expected)),
            &rounds,
            state,
            &price_state,
            usize::from(u16::MAX),
            usize::MAX,
        ) {
            Ok(close) => Ok(Some(close)),
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => Ok(None),
            Err(_) => Err(PalwLocalTransitionFaultV1::Context(HistoryUnavailable)),
        }
    }
}

fn private_tb1_evidence_result<T>(result: std::io::Result<T>) -> Result<Option<T>, PalwLocalTransitionFaultV1> {
    match result {
        Ok(receipt) => Ok(Some(receipt)),
        Err(error) if matches!(error.kind(), std::io::ErrorKind::InvalidData | std::io::ErrorKind::TimedOut) => Ok(None),
        Err(_) => Err(PalwLocalTransitionFaultV1::Context(HistoryUnavailable)),
    }
}

fn private_tb1_history_fault(error: RuleError) -> PalwLocalTransitionFaultV1 {
    match error {
        RuleError::ConsensusExiting => PalwLocalTransitionFaultV1::Shutdown,
        RuleError::LocalNativeCapacityUnavailable(why) => why.into(),
        RuleError::LocalNativeStateContextUnavailable(why) => PalwLocalTransitionFaultV1::Context(why),
        _ => PalwLocalTransitionFaultV1::Context(HistoryUnavailable),
    }
}

#[cfg(test)]
mod role_marker_tests {
    use super::markerless_role_control;
    use kaspa_consensus_core::{
        palw_tb1::{
            common_keys, common_role::handover, panel_material, publication, qf1_terminal_carrier, release_batch_carrier,
            short_freeze, vss_public::successor_ready::COMMON_JOINT_TAG,
        },
        subnets::{SUBNETWORK_ID_NATIVE, SUBNETWORK_ID_PALW_LIFECYCLE},
        tx::Transaction,
    };

    fn control(payload: Vec<u8>) -> Transaction {
        Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
    }

    #[test]
    fn role_and_handover_keep_the_marker_empty_with_native_payments() {
        // Shape fixtures exercise template dispatch only, never admission.
        for (tag, len) in [
            (b"TB1CRF01", 8 + 64 + 2 * 64 + 4 * 8 + 4),
            (b"TB1CRA01", 8 + 2 * 64),
            (short_freeze::TAG, short_freeze::CERTIFICATE_BYTES),
            (handover::authorization::TAG, handover::authorization::CERTIFICATE_BYTES),
            (handover::TAG, 8 + 64 + handover::authorization::OPENING_BYTES),
            (common_keys::TAG, common_keys::PAYLOAD_LEN),
            (common_keys::SPLIT_TAG, common_keys::PAYLOAD_LEN),
            (common_keys::EVENT_TAG, common_keys::PAYLOAD_LEN),
            (common_keys::SCHEDULE_TAG, common_keys::SCHEDULE_PAYLOAD_LEN),
        ] {
            let mut wire = tag.to_vec();
            wire.resize(len, 1);
            let payment = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_NATIVE, 0, wire.clone());
            assert!(!markerless_role_control(std::slice::from_ref(&payment)));
            assert!(markerless_role_control(&[payment.clone(), control(wire.clone()), payment]));
            wire.pop();
            assert!(!markerless_role_control(&[control(wire)]));
        }
    }

    #[test]
    fn court_requests_and_own_marker_carriers_are_never_idle_role_slots() {
        let role = control([b"TB1CRA01".as_slice(), &[4; 128]].concat());
        let request = control(qf1_terminal_carrier::encode_verdict_request([7; 64]));
        assert!(!markerless_role_control(&[]));
        for rows in [vec![request.clone()], vec![request.clone(), role.clone()], vec![role.clone(), request]] {
            assert_eq!(qf1_terminal_carrier::requested_verdict(&rows), Some([7; 64]));
            assert!(!markerless_role_control(&rows));
        }
        for tag in [
            panel_material::REPLY_TAG,
            COMMON_JOINT_TAG,
            release_batch_carrier::COMMON_BATCH_TAG,
            publication::EXEC_CERTIFICATE_TAG,
            publication::PANEL_CERTIFICATE_TAG,
        ] {
            let tx = control(tag.to_vec());
            assert!(!markerless_role_control(std::slice::from_ref(&tx)));
            assert!(!markerless_role_control(&[role.clone(), tx]));
        }
    }
}

#[cfg(test)]
mod history_read_tests {
    use super::*;
    use kaspa_database::prelude::{DbKey, StoreError};

    #[test]
    fn history_pair_preserves_header_precedence_and_complete_rows() {
        for n in [1, 2, 4] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap();
            for h in [Ok(1), Err("header")] {
                for b in [Ok(2), Err("body")] {
                    let read = || history_pair(&pool, || h, || b);
                    assert_eq!(pool.install(read), read());
                }
            }
        }
    }

    #[test]
    fn only_an_absent_row_reports_missing_history() {
        let block = Hash64::from_bytes([3; 64]);
        let missing = StoreError::KeyNotFound(DbKey::new(b"tb1", block));
        assert!(matches!(history_store_error(block, missing, ConsensusError::MissingData(block)),
            ConsensusError::MissingData(hash) if hash == block));
        let corrupt = StoreError::DataInconsistency("invalid acceptance row".into());
        assert!(matches!(history_store_error(block, corrupt, ConsensusError::MissingData(block)), ConsensusError::GeneralOwned(_)));
    }
}
