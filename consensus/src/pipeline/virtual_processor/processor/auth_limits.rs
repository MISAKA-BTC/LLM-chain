//! Acceptance executes the selected parent's and every merged source's
//! transactions, but only the accepting block's system operations. Rebuild a
//! single reservation on each candidate/replay, before its UTXO walk. No
//! partial reservation or cached outcome escapes a rejected pass.
use super::*;
use crate::model::stores::evm::EvmPayloadStoreReader;
use kaspa_consensus_core::{
    constants::EVM_HEADER_VERSION, errors::tx::TxRuleError, evm::{EvmExecutionPayload, EvmTemplateData}, merkle::calc_hash_merkle_root,
    palw_native_resource_v1::NativeCoverageV1, pq_accounts::auth_limits::{Block as AuthBlock, SourceTotals},
};
use kaspa_consensus_core::{
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::{PalwChainStateV2, moe3_award},
    palw_tb1::{qf1_original_carrier as original, qf1_terminal_carrier as court, qf1_work_carrier as work, split_filing},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};

mod assignment;

use super::super::utxo_validation::PalwRoundVerdictsV1 as RoundVerdicts;

impl RoundVerdicts {
    fn carrier_prefix(&self) -> Result<Option<&AuthBlock>, RuleError> {
        self.carrier_auth.as_ref().map(|result| result.as_ref().map_err(|_| RuleError::BadPalwCarriageAdmission {
            algo_id: kaspa_consensus_core::pow_layer0::POW_ALGO_ID_PALW_ROUND_V1,
            reason: "EXEC window or merged carrier exceeds authorization limits".into(),
        })).transpose()
    }

    // A failed scan is not a verdict granting zero rounds. This is a
    // disposable gas quote; never replay its debits onto the signed candidate.
    pub(super) fn checked_permitted_rounds(&self) -> Result<u64, RuleError> {
        let _ = self.carrier_prefix()?;
        Ok(kaspa_consensus_core::evm::evm_distinct_permitted_rounds_v1(&self.uses))
    }

    /// The accepting window and each merged carrier are separate operations
    /// on the same block. A rejected spend still costs its actual checks.
    pub(super) fn read_carrier<T>(&mut self, read: impl FnOnce() -> T) -> Option<T> {
        use kaspa_consensus_core::pq_accounts::auth_limits::with_source_preparation;
        let Some(prefix) = self.carrier_auth.as_mut() else { return Some(read()) };
        let result = with_source_preparation(Some(prefix.as_mut().ok()?), read);
        match result {
            Ok(value) => Some(value),
            Err(_) => {
                *prefix = Err(());
                None
            }
        }
    }
}

/// Called with a fresh, activated meter. Never reset the mandatory prefix
/// between round selection, header pricing and delayed transaction checks.
fn verdict_prefix(fresh: AuthBlock, rounds: Option<&RoundVerdicts>) -> Result<AuthBlock, RuleError> {
    let Some(rounds) = rounds else { return Ok(fresh) };
    rounds.carrier_prefix()?.cloned().ok_or_else(unavailable)
}

fn unavailable() -> RuleError {
    RuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<AuthBlock>(
        "AUTH_LIMITS_V1 selected sources",
        "committed header, native body or EVM payload unavailable",
    ))
}

#[cfg(any(feature = "evm", test))]
#[derive(Debug, PartialEq, Eq)]
pub(super) enum EvmPipelineStep {
    Inert,
    Queue,
    Inline,
}

/// The speculative IBD executor uses a default context. Discarding its
/// result after signature execution is too late. Reserve the accepting
/// body and all delayed groups on the selected walk before executing.
#[cfg(any(feature = "evm", test))]
pub(super) fn evm_pipeline_step(validator: &TransactionValidator, evm_from: u64, daa: u64) -> EvmPipelineStep {
    if evm_from == u64::MAX || daa < evm_from {
        EvmPipelineStep::Inert
    } else if validator.source_auth_meter(daa).is_some() {
        EvmPipelineStep::Inline
    } else {
        EvmPipelineStep::Queue
    }
}

/// A missing committed body cannot be interpreted as an overfull
/// candidate. With the selected parent alone there is nothing to trim.
pub(super) fn retry_single_parent(why: RuleError, parents: usize) -> Result<(), RuleError> {
    if matches!(&why, RuleError::LocalNativeCapacityUnavailable(_)) {
        return Err(why);
    }
    if parents <= 1 {
        return Err(RuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<AuthBlock>(
            "AUTH_LIMITS_V1 virtual candidate",
            &why.to_string(),
        )));
    }
    Ok(())
}

// Parent construction may reorder level zero. The captured virtual
// contains distinct parents; match all of them and reject a repeated
// replacement, without assuming the header uses their local ordering.
fn same_verdict_parents(captured: &[BlockHash], header: &[BlockHash]) -> bool {
    captured.len() == header.len() && captured.iter().all(|parent| header.contains(parent))
}

/// The GC2 order owns the allocation for both parent and source lists.
/// Keep the lease alive through reservation, execution and replay.
pub(super) enum DelayedSources {
    Ordinary(Vec<BlockHash>),
    Gc2(kaspa_consensus_core::palw_gc2::order::EffectiveAcceptanceOrder),
}

impl DelayedSources {
    pub(super) fn gc2_order(&self) -> Option<&kaspa_consensus_core::palw_gc2::order::EffectiveAcceptanceOrder> {
        match self {
            Self::Gc2(order) => Some(order),
            Self::Ordinary(_) => None,
        }
    }

    pub(super) fn blocks(&self) -> &[BlockHash] {
        match self {
            Self::Ordinary(blocks) => blocks,
            Self::Gc2(order) => order.blocks(),
        }
    }
}

/// Single-use projection of the already reserved, unsigned template.
/// This cannot authorize a signed block, an annex or a later retry.
pub(super) struct TemplatePermitQuote {
    sources: DelayedSources,
    parent_root: BlockHash,
    daa: u64,
    blue_score: u64,
    count: u64,
}

impl TemplatePermitQuote {
    pub(super) fn consume(
        self, sources: &DelayedSources, root: BlockHash, daa: u64, blue_score: u64,
    ) -> Result<u64, RuleError> {
        if (self.parent_root, self.daa, self.blue_score) != (root, daa, blue_score)
            || self.sources.blocks() != sources.blocks()
            || self.sources.gc2_order().map(|order| order.profile()) != sources.gc2_order().map(|order| order.profile())
        {
            return Err(unavailable());
        }
        Ok(self.count)
    }
}

fn check_template_sources(
    captured: &[BlockHash], daa: u64, tip: BlockHash, profile: Option<BlockHash>, header: Option<&Header>, ordered: &[BlockHash],
) -> Result<(), RuleError> {
    if ordered.first() != Some(&tip) {
        return Err(unavailable());
    }
    if let Some(header) = header {
        if header.daa_score != daa || !same_verdict_parents(captured, header.direct_parents()) {
            return Err(unavailable());
        }
        if let Some(id) = profile {
            if header.version != kaspa_consensus_core::header::GC2_HEADER_VERSION
                || header.check_gc2_extension_shape().is_err()
                || header.gc2_extension.contract_id != id
                || header.gc2_extension.security_parent != tip
            {
                return Err(unavailable());
            }
        } else if header.version == kaspa_consensus_core::header::GC2_HEADER_VERSION {
            return Err(unavailable());
        }
    }
    Ok(())
}

/// check_reply_group and BMR1 consent read the lifecycle payloads.
/// This comparison is local to one call with an immutable state, draw
/// and DAA. Check the actual signed bytes, including FastCourt wrappers.
pub(super) fn same_g14_payloads(checked: &[Transaction], projected: &[Transaction]) -> bool {
    fn payloads(rows: &[Transaction]) -> impl Iterator<Item = &[u8]> {
        rows.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE).map(|tx| tx.payload.as_slice())
    }
    payloads(checked).eq(payloads(projected))
}

fn reserve_member(
    meter: &mut AuthBlock,
    native: &[Transaction],
    evm: &EvmExecutionPayload,
    coinbase_only: bool,
    (genesis, source_daa, accepting_daa): (kaspa_consensus_core::Hash64, u64, u64),
) -> Result<(), RuleError> {
    // A non-permitted round contributes only the coinbase to the native
    // walk. The EVM executor always walks its own full ordered source list.
    let admitted = if coinbase_only { native.get(..1).ok_or_else(unavailable)? } else { native };
    let mut trial = meter.clone();
    for tx in admitted {
        trial
            .reserve_native(tx)
            .map_err(|_| RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit))?;
    }
    reserve_evm_rows(&mut trial, &evm.transactions, genesis, source_daa, accepting_daa)?;
    *meter = trial;
    Ok(())
}

/// The signed source and all physical transactions share the carrier
/// budget with all mandatory reads, including in the producer's preflight.
pub(super) fn reserve_physical_carrier(
    meter: &mut AuthBlock,
    header: &Header,
    native: &[Transaction],
    evm: &EvmExecutionPayload,
    (genesis, daa): (kaspa_consensus_core::Hash64, u64),
    projected_window: bool,
) -> Result<(), RuleError> {
    use kaspa_consensus_core::{
        palw_exec_v2::PalwExecV2Envelope, pow_layer0::POW_ALGO_ID_PALW_ROUND_V1,
        pq_accounts::auth_limits::{Declaration, Scheme},
    };
    let bad = |why: std::io::Error| RuleError::BadPalwCarriageAdmission { algo_id: header.pow_algo_id, reason: why.to_string() };
    meter.reserve_header(header).map_err(bad)?;
    if projected_window && header.pow_algo_id == POW_ALGO_ID_PALW_ROUND_V1
        && PalwExecV2Envelope::is_v2_carriage(&header.palw_commitment)
    {
        // inclusion_window(Some(hash)) verifies signed() once. A producer
        // used template_window instead. Only price this missing read, leaving
        // both later carrier and spend callbacks to native.candidate/resolve.
        meter.reserve(Scheme::MlDsa87.cost(), Declaration::default()).and_then(|r| r.finish()).map_err(bad)?;
    }
    reserve_member(meter, native, evm, false, (genesis, header.daa_score, daa))
}

fn reserve_evm_rows(
    meter: &mut AuthBlock,
    rows: &[Vec<u8>],
    genesis: kaspa_consensus_core::Hash64,
    source_daa: u64,
    accepting_daa: u64,
) -> Result<(), RuleError> {
    meter
        .reserve_evm_stream_at(rows.iter().map(Vec::as_slice), genesis, source_daa, accepting_daa)
        .map_err(|(i, why)| RuleError::EvmPayloadTxInadmissible(i, why.to_string()))
}

pub(super) fn reserve_template_system(meter: &mut AuthBlock, evm: &EvmTemplateData) -> Result<(), RuleError> {
    for (i, op) in evm.system_ops.iter().enumerate() {
        meter
            .reserve_system(&kaspa_consensus_core::evm::EvmSystemOp::DepositClaim(op.clone()))
            .map_err(|why| RuleError::EvmPayloadTxInadmissible(i, why.to_string()))?;
    }
    Ok(())
}

/// The selector's EVM lane is optional. Keep exactly the admissible prefix
/// after reserving mandatory native rechecks. Never skip a sender's nonce.
pub(super) fn reserve_optional_evm(
    meter: &mut AuthBlock,
    evm: &mut EvmTemplateData,
    genesis: kaspa_consensus_core::Hash64,
    daa: u64,
) -> Result<(), RuleError> {
    if let Err((end, _)) = meter.reserve_evm_prefix_at(evm.transactions.iter().map(Vec::as_slice), genesis, daa, daa) {
        evm.transactions.truncate(end);
    }
    Ok(())
}

/// A source reference alone (including the reference attached to the
/// Original itself) does not reopen a signature. A standalone disclosure
/// with its reference can be a legacy award. The explicit request, if
/// present, owns the check and the disclosure is then only a preimage.
fn recheck_owner(txs: &[Transaction]) -> Option<&Transaction> {
    let mut disclosure = None;
    for tx in txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE) {
        match tx.payload.first_chunk::<8>() {
            Some(work::FINAL_TAG | moe3_award::TAG | court::TAG | court::PARAMETER_TAG | split_filing::TAG) => return Some(tx),
            Some(work::TAG) => disclosure = Some(tx),
            _ => {}
        }
    }
    disclosure
}

pub(super) fn original_at(
    body: &kaspa_consensus_core::block::Block,
    block: kaspa_consensus_core::Hash64,
    reference: Moe2AwardReference,
) -> Result<Option<&Transaction>, RuleError> {
    kaspa_consensus_core::palw_tb1::verify_accepted_body(body, block).map_err(|_| unavailable())?;
    let saved = Moe2AwardReference::from_transactions(body.transactions.iter()).map_err(|_| unavailable())?;
    if saved.claim != reference.claim {
        return Err(unavailable());
    }
    if saved != reference {
        return Ok(None);
    }
    let mut rows = body
        .transactions
        .iter()
        .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(original::TAG));
    let row = rows.next().ok_or_else(unavailable)?;
    if rows.next().is_some() || original::Qf1OriginalCarrier::decode(&row.payload).is_err() {
        return Err(unavailable());
    }
    Ok(Some(row))
}

impl VirtualStateProcessor {
    fn reserve_tb1_publication(
        &self,
        meter: &mut AuthBlock,
        state: Option<&PalwChainStateV2>,
        tx: &Transaction,
        daa: u64,
    ) -> Result<(), RuleError> {
        use kaspa_consensus_core::{
            Hash64,
            palw_tb1::{
                common_role::RoleSource,
                freeze::Tb1MiningPurpose,
                publication::{EXEC_CERTIFICATE_TAG, PANEL_CERTIFICATE_TAG},
            },
        };
        let purpose = match tx.payload.first_chunk::<8>() {
            Some(EXEC_CERTIFICATE_TAG) => Tb1MiningPurpose::Exec,
            Some(PANEL_CERTIFICATE_TAG) => Tb1MiningPurpose::Panel,
            _ => return Ok(()),
        };
        let refuse = || RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit);
        let rules = self.private_moe2_exec_rules.filter(|r| daa >= r.private_from).ok_or_else(refuse)?;
        let state = state.ok_or_else(unavailable)?;
        let parent = state.last_point().ok_or_else(unavailable)?.block;
        let (close, batch) = tx.payload.get(8..).and_then(|r| r.split_first_chunk::<64>()).ok_or_else(refuse)?;
        let batch = Hash64::from_bytes(batch.try_into().map_err(|_| refuse())?);
        let source = self
            .tb1_selected_release_batch(state, parent, Hash64::from_bytes(*close), batch, purpose, rules.max_block_mass as usize, daa)
            .map_err(|_| unavailable())?
            .ok_or_else(refuse)?;
        // Matching the schedule as in BranchPublicationGate::observe_retained
        // excludes ML-DSA-65 even when another suite appears in the same body.
        let schedule = Hash64::from_bytes(source.selected.prepared.round().schedule_id);
        let common = match RoleSource::for_schedule(state, schedule).map_err(|_| unavailable())? {
            Some(RoleSource::Common(_)) => true,
            Some(RoleSource::Legacy(_)) => return Err(refuse()),
            None => false,
        };
        let original = self.with_carrier_history(state, |native| native.get_block(batch)).map_err(|_| unavailable())?;
        kaspa_consensus_core::palw_tb1::verify_accepted_body(&original, batch).map_err(|_| unavailable())?;
        meter.reserve_published_releases_v1(tx, &original.transactions, common).map_err(|_| refuse())
    }

    /// Relay evaluates its own parent before running the funding verifier.
    /// It cannot reuse a candidate's reservation or predict the parent at
    /// eventual acceptance. A missing local history remains retryable.
    pub(super) fn preflight_gc2_relay_auth(
        &self,
        state: &PalwChainStateV2,
        parent: BlockHash,
        tx: &Transaction,
        daa: u64,
    ) -> Result<bool, TxRuleError> {
        let Some(mut meter) = self.transaction_validator.source_auth_meter(daa) else { return Ok(true) };
        let missing = |why: &str| TxRuleError::LocalNativeCapacityUnavailable(
            NativeCoverageV1::unsupported::<Self>("GC2 relay authorization", why),
        );
        if state.last_point().is_none_or(|point| point.block != parent) {
            return Err(missing("selected GC2 relay parent unavailable"));
        }
        meter.reserve_native(tx).map_err(|_| TxRuleError::AuthorizationResourceLimit)?;
        let n = match state.gc2_dealer_relay_rechecks_v1(&self.native_redemption_params_v33, tx) {
            Ok(Some(n)) => n,
            Ok(None) => return Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => return Ok(false),
            Err(e) => return Err(missing(&e.to_string())),
        };
        meter.reserve_ml_recheck(tx, n).map_err(|_| TxRuleError::AuthorizationResourceLimit)?;
        Ok(true)
    }

    fn reserve_gc2_dealer_stage(
        &self,
        meter: &mut AuthBlock,
        state: Option<&PalwChainStateV2>,
        tx: &Transaction,
        daa: u64,
        delayed: Option<BlockHash>,
    ) -> Result<(), RuleError> {
        use kaspa_consensus_core::palw_state_v2::gc2_dealer_publication as dealer;
        let params = &self.native_redemption_params_v33;
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || !dealer::may_contain_gc2_stage(&tx.payload)
            || !params.isolated_gc2_profile_at(daa).is_some_and(|profile| profile.manifest().version == 2)
        {
            return Ok(());
        }
        let state = state.ok_or_else(unavailable)?;
        let refuse = || RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit);
        let n = if let Some(source) = delayed {
            // Only this paid source can enter gc2_stage_admission. Resolve
            // its actual parent with the same authenticated historical read
            // as authenticate_gc2_stage_source, never a newer cursor.
            if state.gc2_pending_stage_transaction(source).map_err(|_| unavailable())? != Some(tx.id()) {
                return Ok(());
            }
            let tip = state.last_point().ok_or_else(unavailable)?.block;
            let mut checks = None;
            self.gc2_read_parent_state_v1(tip, source, &mut |original| {
                if checks.is_some() {
                    return Err(std::io::ErrorKind::InvalidData.into());
                }
                checks = original.gc2_dealer_rechecks_v1(params, tx)?;
                Ok(())
            })
            .map_err(|_| unavailable())?;
            checks.ok_or_else(unavailable)?
        } else {
            match state.gc2_dealer_rechecks_v1(params, tx) {
                Ok(Some(n)) => n,
                // A shared TB1 tag alone is not a funded GC2 stage.
                Ok(None) => return Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::InvalidData => return Err(refuse()),
                Err(_) => return Err(unavailable()),
            }
        };
        meter.reserve_ml_recheck(tx, n).map_err(|_| refuse())
    }

    fn reserve_registration_gate(&self, meter: &mut AuthBlock, tx: &Transaction, daa: u64) -> Result<(), RuleError> {
        let audit = self.palw_audit_2026_09_23_at(daa);
        let generative = self.palw_gen_at(daa)
            && (audit || self.palw_state_params_v2.as_ref().is_some_and(|p| p.audit_1004_active_at(daa)));
        meter
            .reserve_registration_gate_v1(tx, self.palw_signed_registration_at(daa), audit, self.palw_tir_at(daa), generative)
            .and_then(|()| meter.reserve_panel_and_adapter_v1(tx, self.palw_vertex_at(daa), self.palw_adapter_class_at(daa)))
            .and_then(|()| meter.reserve_improvement_candidate_v1(tx, self.palw_improvement_at(daa)))
            .map_err(|_| RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit))
    }

    fn reserve_exec_panel_at(
        &self,
        meter: &mut AuthBlock,
        state: Option<&PalwChainStateV2>,
        tx: &Transaction,
        daa: u64,
    ) -> Result<(), RuleError> {
        use kaspa_consensus_core::palw_tb1::exec_close_carrier::EXEC_CLOSE_CARRIER_TAG;
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
            return Ok(());
        }
        self.reserve_assignment_auth_v2(meter, state, tx, daa, None)?;
        self.reserve_manifest_auth_v3(meter, state, tx, daa, daa)?;
        self.reserve_registration_gate(meter, tx, daa)?;
        self.reserve_tb1_publication(meter, state, tx, daa)?;
        self.reserve_gc2_dealer_stage(meter, state, tx, daa, None)?;
        if matches!(tx.payload.first_chunk::<8>(), Some(b"TB1CRF01" | b"TB1CRA01" | kaspa_consensus_core::palw_state_v2::tb1_booking_carrier::TAG)) {
            let state = state.ok_or_else(unavailable)?;
            self.with_carrier_history(state, |native| {
                meter.reserve_common_role_v1(&self.native_redemption_params_v33, state, native, tx, daa)
            })
            .map_err(|err| {
                if err.kind() == std::io::ErrorKind::InvalidData {
                    RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit)
                } else {
                    unavailable()
                }
            })?;
        }
        if kaspa_consensus_core::palw_tb1::release_batch_carrier::common_conflict::is_schedule_evidence(&tx.payload)
            && !state.ok_or_else(unavailable)?.schedule_conflict_has_auth_cut_v1(&tx.payload).map_err(|_| unavailable())?
        {
            return Err(RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit));
        }
        if self.native_redemption_params_v33.palw_fast_final600_at(daa).is_some() {
            meter.reserve_minimal_review_tx(state, tx).map_err(|why| {
                if why.kind() == std::io::ErrorKind::WouldBlock {
                    unavailable()
                } else {
                    RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit)
                }
            })?;
        }
        let exec = tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG);
        if !(exec || tx.payload.starts_with(kaspa_consensus_core::palw_tb1::panel_policy::PANEL_CLOSE_TAG))
            || !self.private_moe2_exec_rules.is_some_and(|rules| daa >= rules.private_from)
        {
            return Ok(());
        }
        // All reopens triggered by this close must fit together with the
        // original authorizations under one transaction ceiling.
        let state = state.ok_or_else(unavailable)?;
        let mut checks = state.tb1_close_rechecks_v1(&tx.payload).map_err(|_| unavailable())?;
        if let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile_at(daa).filter(|p| exec && p.manifest().version == 2) {
            let enrollments = state.gc2_exec_panel_rechecks_v2(profile, &tx.payload).map_err(|_| unavailable())?;
            checks = checks.checked_add(enrollments).ok_or_else(|| {
                RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit)
            })?;
        }
        if checks != 0 {
            meter
                .reserve_ml_recheck(tx, checks)
                .map_err(|_| RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit))?;
        }
        Ok(())
    }

    pub(super) fn reserve_template_source_auth(
        &self,
        meter: &mut AuthBlock,
        state: Option<&PalwChainStateV2>,
        tx: &Transaction,
        daa: u64,
    ) -> bool {
        // Failed preflight omits the whole candidate before verification.
        // No partial charge can spill over into the next candidate.
        let mut trial = meter.clone();
        if trial.reserve_native(tx).is_err() || self.reserve_exec_panel_at(&mut trial, state, tx, daa).is_err() {
            return false;
        }
        *meter = trial;
        true
    }

    pub(super) fn reserve_qf1_recheck(
        &self,
        meter: &mut AuthBlock,
        state: Option<&PalwChainStateV2>,
        txs: &[Transaction],
    ) -> Result<(), RuleError> {
        meter.reserve_qf1_all_rechecks(state, txs)
            .map_err(|txid| RuleError::TxInIsolationValidationFailed(txid, TxRuleError::AuthorizationResourceLimit))?;
        let Some(trigger) = recheck_owner(txs) else { return Ok(()) };
        let Ok(reference) = Moe2AwardReference::from_transactions(txs.iter()) else {
            // An incomplete group cannot enter the Original verifier.
            return Ok(());
        };
        let state = state.ok_or_else(unavailable)?;
        let Some((block, _)) = state.qf1_original_receipt(reference.claim) else {
            // No admitted winner at this parent. The existing admission
            // decision owns refusal or deferral for this case.
            return Ok(());
        };
        let body = self.qf1_source_block_at(state, block).map_err(|_| unavailable())?;
        let Some(row) = original_at(&body, block, reference)? else { return Ok(()) };
        meter
            .reserve_reopened_original(trigger, row)
            .map_err(|_| RuleError::TxInIsolationValidationFailed(trigger.id(), TxRuleError::AuthorizationResourceLimit))
    }

    fn auth_payload(&self, header: &Header) -> Result<EvmExecutionPayload, RuleError> {
        if header.version < EVM_HEADER_VERSION {
            return Ok(Default::default());
        }
        let payload = match self.evm_payload_store.get(header.hash) {
            Ok(body) => body,
            Err(StoreError::KeyNotFound(_)) => EvmExecutionPayload::default(),
            Err(_) => return Err(unavailable()),
        };
        // Empty payloads have no row. A missing nonempty payload must
        // never become zero cost or disqualify a block on this node alone.
        if payload.payload_hash() != header.evm_payload_hash {
            return Err(unavailable());
        }
        Ok(payload)
    }

    pub(super) fn check_selected_auth(
        &self,
        ctx: &mut UtxoProcessingContext<'_>,
        daa: u64,
        accepting: Option<&Header>,
        template: Option<&EvmExecutionPayload>,
        body: Option<&[Transaction]>,
        state: Option<&PalwChainStateV2>,
    ) -> Result<(), RuleError> {
        // The payee belongs to the ACCEPTING block. Its tx body, not
        // a merged contributor, also supplies the template/replay payee.
        ctx.gc2_court_receiver = None;
        ctx.selected_auth = None;
        if let Some(header) = accepting
            && let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile_at(daa)
            && kaspa_consensus_core::palw_gc2::court_v3::registration::release(profile, daa).map_err(|_| unavailable())?.is_some()
        {
            let retained;
            let txs = if let Some(txs) = body {
                txs
            } else {
                retained = self.block_transactions_store.get(header.hash).map_err(|_| unavailable())?;
                retained.as_slice()
            };
            let first = txs.first().filter(|tx| tx.is_coinbase()).ok_or_else(unavailable)?;
            if calc_hash_merkle_root(txs.iter()) != header.hash_merkle_root {
                return Err(unavailable());
            }
            let payee = self.coinbase_manager.deserialize_coinbase_payload(&first.payload).map_err(|_| unavailable())?;
            ctx.gc2_court_receiver = Some((header.hash, payee.miner_data.script_public_key));
        }
        let Some(fresh) = self.transaction_validator.source_auth_meter(daa) else {
            return Ok(());
        };
        let mut meter = verdict_prefix(fresh, ctx.palw_round_verdicts.as_ref())?;
        // Virtual has no own payload yet. Both existing system operations
        // are signature-free. Templates and committed blocks price them here.
        let stored;
        let own = if let Some(own) = template {
            Some(own)
        } else if let Some(header) = accepting {
            stored = self.auth_payload(header)?;
            Some(&stored)
        } else {
            None
        };
        if let Some(own) = own {
            for (i, op) in own.system_ops.iter().enumerate() {
                meter.reserve_system(op).map_err(|why| RuleError::EvmPayloadTxInadmissible(i, why.to_string()))?;
            }
        }
        if let Some(header) = accepting {
            let retained;
            let txs = if let Some(txs) = body {
                txs
            } else {
                retained = self.block_transactions_store.get(header.hash).map_err(|_| unavailable())?;
                if retained.is_empty() || calc_hash_merkle_root(retained.iter()) != header.hash_merkle_root {
                    return Err(unavailable());
                }
                retained.as_slice()
            };
            self.reserve_accepting_body(
                &mut meter, header, txs, own.ok_or_else(unavailable)?, daa, state,
                ctx.palw_round_verdicts.as_ref().is_some_and(|v| v.projected_window),
            )?;
        }
        let ordered = self.selected_delayed_sources(ctx, daa);
        if ordered.blocks().first() != Some(&ctx.selected_parent()) {
            return Err(unavailable());
        }
        let grants = self.reserve_delayed_auth(
            &mut meter,
            ordered.blocks(),
            daa,
            ctx.palw_round_verdicts.as_ref(),
            state,
            ctx.gc2_court_receiver.is_some(),
        )?;
        if grants != ctx.tb1_fees.deferred_exclusions().is_some() {
            return Err(unavailable());
        }
        if let Some(exclude) = ctx.tb1_fees.deferred_exclusions() {
            let mut verified = self.tb1_fee_grants_at(state.ok_or_else(unavailable)?, daa)
                .map_err(PalwLocalTransitionFaultV1::into_rule_error_v1)?;
            verified.exclude(exclude);
            ctx.tb1_fees = verified;
        }
        ctx.selected_auth = Some(meter);
        Ok(())
    }

    /// Reserve the known mandatory acceptance prefix BEFORE choosing any
    /// optional source transactions. Refill trials clone the same prefix.
    /// The signed projection repeats this from the actual header and annex.
    pub(super) fn template_auth_prefix(
        &self,
        warm: &VirtualState,
        parent: Option<(BlockHash, &PalwChainStateV2)>,
    ) -> Result<(Option<AuthBlock>, Option<TemplatePermitQuote>), RuleError> {
        self.template_auth_prefix_for(warm, parent, None)
    }

    /// Admission, Manifest projection and both EVM validation backends
    /// must walk the same list, including any accepted EXEC annex.
    pub(super) fn selected_delayed_sources(&self, ctx: &UtxoProcessingContext<'_>, daa: u64) -> DelayedSources {
        if let Some(order) = ctx.gc2_order() {
            DelayedSources::Gc2(order.clone())
        } else {
            DelayedSources::Ordinary(self.acceptance_ordered_mergeset(&ctx.ghostdag_data, daa))
        }
    }

    /// The preliminary EVM run precedes an optional EXEC annex. It must
    /// consume the same raw delayed CALL list as native authorization
    /// preflight, even when the security parent differs from GHOSTDAG.
    /// A later annex is priced and executed from the final literal body.
    pub(super) fn template_source_order(
        &self, warm: &VirtualState, header: Option<&Header>,
    ) -> Result<(BlockHash, DelayedSources), RuleError> {
        let daa = warm.daa_score;
        let profile = self.native_redemption_params_v33.isolated_gc2_profile_at(daa);
        let (tip, order) = if let Some(profile) = profile {
            let tip = self.gc2_virtual_ledger_tip_v1(warm).map_err(RuleError::LocalNativeCapacityUnavailable)?;
            let parents = header.map_or(warm.parents.as_slice(), Header::direct_parents);
            let order = self.gc2_effective_order(profile, tip, parents).map_err(RuleError::LocalNativeCapacityUnavailable)?;
            (tip, DelayedSources::Gc2(order))
        } else {
            let ordered = self.acceptance_ordered_mergeset(&warm.ghostdag_data, daa);
            (warm.ghostdag_data.selected_parent, DelayedSources::Ordinary(ordered))
        };
        check_template_sources(&warm.parents, daa, tip, profile.map(|p| p.id()), header, order.blocks())?;
        Ok((tip, order))
    }

    fn template_auth_prefix_for(
        &self,
        warm: &VirtualState,
        parent: Option<(BlockHash, &PalwChainStateV2)>,
        header: Option<&Header>,
    ) -> Result<(Option<AuthBlock>, Option<TemplatePermitQuote>), RuleError> {
        let daa = warm.daa_score;
        let Some(fresh) = self.transaction_validator.source_auth_meter(daa) else { return Ok((None, None)) };
        let (tip, ordered) = self.template_source_order(warm, header)?;
        let court = if let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile_at(daa) {
            kaspa_consensus_core::palw_gc2::court_v3::registration::release(profile, daa).map_err(|_| unavailable())?.is_some()
        } else {
            false
        };
        if parent.is_some_and(|(at, _)| at != tip) || (parent.is_none() && self.palw_state_params_v2.is_some()) {
            return Err(unavailable());
        }
        let state = parent.map(|(_, state)| state);
        let rounds = state
            .map(|s| self.palw_round_verdicts_at_v1(s, &warm.ghostdag_data, daa, None, ordered.gc2_order()))
            .transpose()
            .map_err(PalwLocalTransitionFaultV1::into_rule_error_v1)?
            .flatten();
        let mut meter = verdict_prefix(fresh, rounds.as_ref())?;
        self.reserve_delayed_auth(&mut meter, ordered.blocks(), daa, rounds.as_ref(), state, court)?;
        // Do not repeat inclusion_window and merged() just to price EVM
        // gas. Header/annex projections still perform their own admission.
        let permits = match (rounds.as_ref(), state) {
            (Some(rounds), Some(state)) if header.is_none() && daa >= self.evm_activation_daa_score => Some(TemplatePermitQuote {
                sources: ordered,
                parent_root: state.state_root(),
                daa,
                blue_score: warm.ghostdag_data.blue_score,
                count: rounds.checked_permitted_rounds()?,
            }),
            _ => None,
        };
        Ok((Some(meter), permits))
    }

    /// A heartbeat's Court/Final preparation and idle verdict scan use the
    /// same physical prefix as admission, rebuilt for this trial.
    /// Neither the local scan order nor its cursor is a consensus input.
    pub(in crate::pipeline::virtual_processor) fn heartbeat_marker_meter(
        &self,
        warm: &VirtualState,
        state: &PalwChainStateV2,
        template: &kaspa_consensus_core::block::BlockTemplate,
    ) -> Result<Option<AuthBlock>, RuleError> {
        let header = &template.block.header;
        let daa = header.daa_score;
        if self.transaction_validator.source_auth_meter(daa).is_none() {
            return Ok(None);
        }
        let parent = template.selected_parent_hash;
        let bound = state.last_point().map_or(parent == self.genesis.hash, |point| point.block == parent);
        if daa != warm.daa_score || !bound {
            return Err(unavailable());
        }
        let mut meter = self.template_auth_prefix_for(warm, Some((parent, state)), Some(header))?.0.ok_or_else(unavailable)?;
        // The ordinary SCHEDULE producer runs just before an attempt is
        // drawn. Reserve its mandatory signer now. The finished header
        // (including any material provider signatures) still pays in full.
        let header_budget = if kaspa_consensus_core::pow_layer0::is_palw_attempt_algo_id(header.pow_algo_id)
            && header.palw_commitment.is_empty()
        {
            use kaspa_consensus_core::pq_accounts::auth_limits::{Declaration, Scheme};
            meter.reserve(Scheme::MlDsa87.cost(), Declaration::default()).and_then(|row| row.finish()).map(drop)
        } else {
            meter.reserve_header(header)
        };
        header_budget.map_err(|why| RuleError::BadPalwCarriageAdmission {
            algo_id: header.pow_algo_id, reason: why.to_string(),
        })?;
        let evm = &template.block.evm_payload;
        for (index, op) in evm.system_ops.iter().enumerate() {
            meter.reserve_system(op).map_err(|why| RuleError::EvmPayloadTxInadmissible(index, why.to_string()))?;
        }
        let txs = &template.block.transactions;
        reserve_member(&mut meter, txs, evm, false, (self.genesis.hash, daa, daa))?;
        for tx in txs {
            self.reserve_exec_panel_at(&mut meter, Some(state), tx, daa)?;
        }
        self.reserve_qf1_recheck(&mut meter, Some(state), txs)?;
        Ok(Some(meter))
    }

    /// Supplied bodies have no selector or refill loop. Reject the entire
    /// supplied candidate on a failed reservation. The eventual signed
    /// header and actual assembly are still checked by selected projection.
    pub(super) fn check_supplied_template_auth(
        &self,
        warm: &VirtualState,
        parent: Option<(BlockHash, &PalwChainStateV2)>,
        txs: &[Transaction],
        evm: &EvmTemplateData,
    ) -> Result<Option<TemplatePermitQuote>, RuleError> {
        let (meter, permits) = self.template_auth_prefix(warm, parent)?;
        let Some(mut meter) = meter else { return Ok(None) };
        let state = parent.map(|(_, state)| state);
        let daa = warm.daa_score;
        reserve_template_system(&mut meter, evm)?;
        for tx in txs {
            meter.reserve_native(tx).map_err(|_| RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit))?;
            self.reserve_exec_panel_at(&mut meter, state, tx, daa)?;
        }
        self.reserve_qf1_recheck(&mut meter, state, txs)?;
        reserve_evm_rows(&mut meter, &evm.transactions, self.genesis.hash, daa, daa)?;
        Ok(permits)
    }

    fn reserve_accepting_body(
        &self,
        meter: &mut AuthBlock,
        header: &Header,
        txs: &[Transaction],
        own: &EvmExecutionPayload,
        daa: u64,
        state: Option<&PalwChainStateV2>,
        projected_window: bool,
    ) -> Result<(), RuleError> {
        reserve_physical_carrier(meter, header, txs, own, (self.genesis.hash, daa), projected_window)?;
        // Only the accepting block reopens these originals.
        for tx in txs {
            self.reserve_exec_panel_at(meter, state, tx, daa)?;
        }
        self.reserve_qf1_recheck(meter, state, txs)
    }

    /// The optional annex changes the coinbase trailer, never the inputs
    /// or paid payloads. Price the unchanged REAL body once for this search.
    pub(super) fn annex_body_auth(
        &self, block: &kaspa_consensus_core::block::MutableBlock, state: &PalwChainStateV2,
    ) -> Result<Option<SourceTotals>, RuleError> {
        let daa = block.header.daa_score;
        let Some(mut meter) = self.transaction_validator.source_auth_meter(daa) else { return Ok(None) };
        for (index, op) in block.evm_payload.system_ops.iter().enumerate() {
            meter.reserve_system(op).map_err(|why| RuleError::EvmPayloadTxInadmissible(index, why.to_string()))?;
        }
        self.reserve_accepting_body(&mut meter, &block.header, &block.transactions, &block.evm_payload, daa, Some(state), false)?;
        let mut totals = SourceTotals::default();
        if !totals.include(&meter) {
            return Err(unavailable());
        }
        Ok(Some(totals))
    }

    /// Re-price the exact proposed closure. Adding a tip can change the
    /// permit order and its Court prefix, so no previous trial is a grant.
    pub(super) fn annex_auth_fits(
        &self, mut totals: SourceTotals, order: &kaspa_consensus_core::palw_gc2::order::EffectiveAcceptanceOrder,
        rounds: &RoundVerdicts, state: &PalwChainStateV2, daa: u64,
    ) -> Result<bool, RuleError> {
        let profile = self.native_redemption_params_v33.isolated_gc2_profile_at(daa).ok_or_else(unavailable)?;
        if order.profile() != profile.id() || order.blocks().first() != Some(&order.security_parent())
            || state.last_point().is_none_or(|p| p.block != order.security_parent())
        {
            return Err(unavailable());
        }
        let court = kaspa_consensus_core::palw_gc2::court_v3::registration::release(profile, daa)
            .map_err(|_| unavailable())?.is_some();
        if !totals.include(rounds.carrier_prefix()?.ok_or_else(unavailable)?) {
            return Ok(false);
        }
        self.scan_delayed_auth(&mut AuthBlock::default(), order.blocks(), daa, Some(rounds), Some(state), court, Some(&mut totals))
            .map(|result| result.is_some())
    }

    fn reserve_delayed_auth(
        &self,
        meter: &mut AuthBlock,
        ordered: &[BlockHash],
        daa: u64,
        rounds: Option<&super::super::utxo_validation::PalwRoundVerdictsV1>,
        state: Option<&PalwChainStateV2>,
        court: bool,
    ) -> Result<bool, RuleError> {
        self.scan_delayed_auth(meter, ordered, daa, rounds, state, court, None)?.ok_or_else(unavailable)
    }

    /// None means only the combined optional reservation is over capacity.
    /// Without a trial tally, admission uses one live block throughout.
    fn scan_delayed_auth(
        &self, meter: &mut AuthBlock, ordered: &[BlockHash], daa: u64,
        rounds: Option<&RoundVerdicts>, state: Option<&PalwChainStateV2>, court: bool, mut totals: Option<&mut SourceTotals>,
    ) -> Result<Option<bool>, RuleError> {
        meter.begin_assignment_prefix_v2();
        let mut grant_algo = None;
        let mut court_prefix = std::collections::BTreeMap::new();
        for (i, &hash) in ordered.iter().enumerate() {
            let header = self.headers_store.get_header(hash).map_err(|_| unavailable())?;
            let native = self.block_transactions_store.get(hash).map_err(|_| unavailable())?;
            if header.hash != hash
                || kaspa_consensus_core::hashing::header::hash(&header) != hash
                || !native.first().is_some_and(Transaction::is_coinbase)
                || calc_hash_merkle_root(native.iter()) != header.hash_merkle_root
            {
                return Err(unavailable());
            }
            // Parent-scheduled draws run once per accepting block, even
            // without a new carrier. Never repeat for merged contributors.
            if i == 0 && let Some(parent) = state {
                self.reserve_assignment_draws(meter, parent, daa, header.pow_algo_id)?;
            }
            // Same unfiltered source set as merge_fee_scope::scan. Even
            // inputs in a non-permitted round trigger the parent read.
            if grant_algo.is_none() && native.iter().any(|tx| !tx.inputs.is_empty()) {
                grant_algo = Some(header.pow_algo_id);
            }
            let coinbase_only = i != 0 && rounds.is_some_and(|r| r.round_blocks.contains(&hash) && !r.permitted.contains(&hash));
            reserve_member(
                meter,
                native.as_slice(),
                &self.auth_payload(&header)?,
                coinbase_only,
                (self.genesis.hash, header.daa_score, daa),
            )?;
            if !coinbase_only {
                for tx in native.iter().skip(1) {
                    self.reserve_assignment_auth_v2(meter, state, tx, daa, Some(i))?;
                    self.reserve_manifest_auth_v3(meter, state, tx, header.daa_score, daa)?;
                    self.reserve_registration_gate(meter, tx, daa)?;
                    self.reserve_gc2_dealer_stage(meter, state, tx, header.daa_score, Some(hash))?;
                }
            }
            if !coinbase_only && court {
                for tx in native.iter().filter(|tx| kaspa_consensus_core::palw_gc2::court_v3::accepted::matches(tx)) {
                    let count = state
                        .ok_or_else(unavailable)?
                        .gc2_court_prefix_recheck_v3(tx, &mut court_prefix)
                        .map_err(|_| unavailable())?;
                    meter
                        .reserve_court_recheck(tx, count)
                        .map_err(|_| RuleError::TxInIsolationValidationFailed(tx.id(), TxRuleError::AuthorizationResourceLimit))?;
                }
            }
            if let Some(totals) = totals.as_deref_mut() {
                // Trial groups use the same prefix maps and ordering as admission.
                // Only add completed source quotes. An invalid row remains an error.
                if !totals.include(&meter.take_delayed_member_v2()) {
                    return Ok(None);
                }
            }
        }

        meter.begin_assignment_prefix_v2();
        let params = &self.native_redemption_params_v33;
        let (Some(state), Some(algo_id)) = (state, grant_algo) else { return Ok(Some(false)) };
        if !kaspa_consensus_core::palw_state_v2::tb1_booking_carrier::enabled(params, daa) {
            return Ok(Some(false));
        }
        if let Some(n) = state.tb1_fee_rechecks_v1(params, daa).map_err(|_| unavailable())? {
            use kaspa_consensus_core::pq_accounts::auth_limits::{Declaration, Scheme};
            let cost = Scheme::MlDsa87.cost().times(n).map_err(|_| unavailable())?;
            meter.reserve(cost, Declaration::default()).and_then(|guard| guard.finish())
                .map_err(|why| RuleError::BadPalwCarriageAdmission { algo_id, reason: why.to_string() })?;
        }
        if totals.is_some_and(|totals| !totals.include(meter)) {
            return Ok(None);
        }
        Ok(Some(true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source_context() -> (kaspa_consensus_core::Hash64, u64, u64) {
        (kaspa_consensus_core::Hash64::from_u64_word(1), 20, 21)
    }
    use kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;

    fn tx(payload: Vec<u8>) -> Transaction {
        Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
    }

    #[test]
    fn g14_projection_preserves_every_signed_payload_and_its_order() {
        let payment = Transaction::new(0, vec![], vec![], 0, kaspa_consensus_core::subnets::SUBNETWORK_ID_NATIVE, 0, vec![]);
        let rows = [tx(b"approval".to_vec()), payment, tx(b"G14LOT01".to_vec())];
        let mut kept = [rows[0].clone(), rows[2].clone()];
        assert!(same_g14_payloads(&rows, &kept));
        assert!(!same_g14_payloads(&rows, &kept[..1]));
        kept.swap(0, 1);
        assert!(!same_g14_payloads(&rows, &kept));
        kept.swap(0, 1);
        kept[1].payload[7] ^= 1;
        assert!(!same_g14_payloads(&rows, &kept));
    }

    #[test]
    fn exec_verdict_carries_failed_reads_into_each_independent_template_and_replay() {
        use kaspa_consensus_core::pq_accounts::auth_limits::{Scheme, TX_MAX, recheck_exec_signature};
        let mut rounds = RoundVerdicts::default();
        assert_eq!(rounds.read_carrier(|| recheck_exec_signature(|| true)), Some(true));
        assert!(verdict_prefix(AuthBlock::default(), Some(&rounds)).is_err());
        rounds.carrier_auth = Some(Ok(AuthBlock::default()));
        assert_eq!(rounds.read_carrier(|| recheck_exec_signature(|| false)), Some(false));
        assert_eq!(rounds.read_carrier(|| recheck_exec_signature(|| true)), Some(true));
        let cost = Scheme::MlDsa87.cost();
        for _ in 0..2 {
            let prefix = verdict_prefix(AuthBlock::default(), Some(&rounds)).unwrap();
            assert_eq!(prefix.used(), cost.times(2).unwrap());
        }
        // An overfull read may not be lost when the invalid carrier is skipped.
        assert!(rounds.read_carrier(|| {
            for _ in 0..=TX_MAX.checks {
                if !recheck_exec_signature(|| true) { break; }
            }
        }).is_none());
        assert!(rounds.read_carrier(|| panic!("failed prefix was reused")).is_none());
        assert!(matches!(verdict_prefix(AuthBlock::default(), Some(&rounds)), Err(RuleError::BadPalwCarriageAdmission { .. })));
        assert_eq!(verdict_prefix(AuthBlock::default(), None).unwrap().used(), Default::default());
    }

    fn exec_window_headers() -> [Header; 2] {
        use kaspa_consensus_core::{
            mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN},
            palw_exec_v2::{PALW_EXEC_V2_WIRE_VERSION, PalwExecSubtypeV2, PalwExecTxPermitV2, PalwExecV2Envelope},
            palw_execution_lane_v1::{PALW_EXEC_ENVELOPE_VERSION_V1, PalwExecEnvelopeV1},
            palw_state_v2::PalwBondKeyV2,
            pow_layer0::POW_ALGO_ID_PALW_ROUND_V1,
            tx::TransactionOutpoint,
        };
        // Structural wire only. Physical signature validation remains mandatory.
        let (genesis, daa, _) = source_context();
        let mut header = Header::from_precomputed_hash(genesis, vec![genesis]);
        let bond = PalwBondKeyV2(TransactionOutpoint::new(genesis, 1));
        let envelope = PalwExecV2Envelope {
            version: PALW_EXEC_V2_WIRE_VERSION, network_domain: genesis, anchor: genesis,
            subtype: PalwExecSubtypeV2::Tx, tx_permit: Some(PalwExecTxPermitV2 { round: 3, permit_index: 0 }),
            work_slice: None, payload_root: genesis, executor_bond: bond,
            pubkey: vec![0; MLDSA87_PUBKEY_LEN], signature: vec![0; MLDSA87_SIGNATURE_LEN],
        };
        header.daa_score = daa;
        header.pow_algo_id = POW_ALGO_ID_PALW_ROUND_V1;
        header.palw_commitment = envelope.encode();
        let mut legacy = header.clone();
        legacy.palw_commitment = PalwExecEnvelopeV1 {
            version: PALW_EXEC_ENVELOPE_VERSION_V1, network_domain: genesis, round: 3, permit_index: 0,
            bond, pubkey: envelope.pubkey, signature: envelope.signature,
        }.encode();
        [header, legacy]
    }

    #[test]
    fn projected_exec_window_prices_the_same_physical_source_as_replay() {
        use kaspa_consensus_core::pq_accounts::auth_limits::{Scheme, recheck_exec_signature, with_source_preparation};
        let (genesis, daa, _) = source_context();
        let [header, old] = exec_window_headers();
        let evm = EvmExecutionPayload { transactions: vec![falcon()], ..Default::default() };
        let unit = Scheme::MlDsa87.cost();
        for projected in [true, false] {
            let mut rounds = RoundVerdicts { carrier_auth: Some(Ok(AuthBlock::default())), projected_window: projected, ..Default::default() };
            if !projected {
                assert_eq!(rounds.read_carrier(|| recheck_exec_signature(|| true)), Some(true));
            }
            // A rejected merged source consumed one callback in both passes.
            assert_eq!(rounds.read_carrier(|| recheck_exec_signature(|| false)), Some(false));
            let mut block = verdict_prefix(AuthBlock::default(), Some(&rounds)).unwrap();
            reserve_physical_carrier(&mut block, &header, &[replies(1)], &evm, (genesis, daa), rounds.projected_window).unwrap();
            with_source_preparation(Some(&mut block), || {
                assert!(recheck_exec_signature(|| true));
                assert!(recheck_exec_signature(|| true));
            }).unwrap();
            // Header, window, rejected merge, one native authorization and
            // two spend-path callbacks, plus the EVM transaction exactly once.
            assert_eq!(block.used(), unit.times(6).unwrap().add_checked(Scheme::Falcon512.cost()).unwrap());
        }
        let mut no_window = AuthBlock::default();
        reserve_physical_carrier(&mut no_window, &header, &[], &Default::default(), (genesis, daa), false).unwrap();
        assert_eq!(no_window.used(), unit);
        let mut legacy = AuthBlock::default();
        reserve_physical_carrier(&mut legacy, &old, &[], &Default::default(), (genesis, daa), true).unwrap();
        assert_eq!(legacy.used(), unit);
    }

    #[test]
    fn full_exec_body_and_window_stop_the_next_spend_before_verification() {
        use kaspa_consensus_core::pq_accounts::auth_limits::{Scheme, recheck_exec_signature, with_source_preparation};
        let (genesis, daa, _) = source_context();
        let [header, _] = exec_window_headers();
        let body: Vec<_> = (0..18).map(|_| replies(16)).collect();
        for projected in [true, false] {
            let mut meter = AuthBlock::default();
            if !projected {
                assert!(with_source_preparation(Some(&mut meter), || recheck_exec_signature(|| true)).unwrap());
            }
            reserve_physical_carrier(&mut meter, &header, &body, &Default::default(), (genesis, daa), projected).unwrap();
            assert_eq!(meter.used(), Scheme::MlDsa87.cost().times(290).unwrap());
            assert!(with_source_preparation(Some(&mut meter), || {
                recheck_exec_signature(|| panic!("physical body consumed the remaining bytes"))
            }).is_err());
        }
    }

    #[test]
    fn evm_round_quote_rejects_exhaustion_instead_of_returning_an_empty_permit_set() {
        let mut rounds = RoundVerdicts::default();
        assert_eq!(rounds.checked_permitted_rounds().unwrap(), 0);
        rounds.carrier_auth = Some(Ok(AuthBlock::default()));
        assert_eq!(rounds.checked_permitted_rounds().unwrap(), 0);
        rounds.carrier_auth = Some(Err(()));
        assert!(matches!(rounds.checked_permitted_rounds(), Err(RuleError::BadPalwCarriageAdmission { .. })));
    }

    #[test]
    fn independent_exec_reads_share_the_block_ceiling_even_when_no_permit_survives() {
        use kaspa_consensus_core::pq_accounts::auth_limits::{BLOCK_MAX, Scheme, recheck_exec_signature};
        let mut rounds = RoundVerdicts { carrier_auth: Some(Ok(AuthBlock::default())), ..Default::default() };
        let unit = Scheme::MlDsa87.cost();
        let limit = (BLOCK_MAX.checks / unit.checks)
            .min(BLOCK_MAX.auth_bytes / unit.auth_bytes)
            .min(BLOCK_MAX.units / unit.units);
        for _ in 0..limit {
            assert_eq!(rounds.read_carrier(|| recheck_exec_signature(|| false)), Some(false));
        }
        let before = verdict_prefix(AuthBlock::default(), Some(&rounds)).unwrap();
        assert_eq!(before.used(), unit.times(limit).unwrap());
        let mut attempted = false;
        assert!(rounds.read_carrier(|| recheck_exec_signature(|| {
            attempted = true;
            true
        })).is_none());
        assert!(!attempted);
        assert!(verdict_prefix(AuthBlock::default(), Some(&rounds)).is_err());
    }

    #[test]
    fn reserved_template_gas_reuses_only_the_same_source_list_clock_and_parent_state() {
        use kaspa_consensus_core::{Hash64, palw_execution_lane_v1::PalwExecPermitUseV1};
        let h = Hash64::from_u64_word;
        let sources = || DelayedSources::Ordinary(vec![h(1), h(2), h(3)]);
        let mut rounds = RoundVerdicts { carrier_auth: Some(Ok(AuthBlock::default())), ..Default::default() };
        for (round, permit_index) in [(7, 0), (7, 1), (9, 0)] {
            rounds.uses.push(PalwExecPermitUseV1 { span: 1, round, permit_index });
        }
        let quote = || TemplatePermitQuote {
            sources: sources(), parent_root: h(4), daa: 11, blue_score: 13,
            count: rounds.checked_permitted_rounds().unwrap(),
        };
        assert_eq!(quote().consume(&sources(), h(4), 11, 13).unwrap(), 2);
        for order in [vec![h(2), h(1), h(3)], vec![h(1), h(3), h(2)], vec![h(1), h(2)], vec![h(1), h(2), h(3), h(5)]] {
            assert!(quote().consume(&DelayedSources::Ordinary(order), h(4), 11, 13).is_err());
        }
        assert!(quote().consume(&sources(), h(5), 11, 13).is_err());
        assert!(quote().consume(&sources(), h(4), 12, 13).is_err());
        assert!(quote().consume(&sources(), h(4), 11, 14).is_err());
    }

    #[test]
    fn template_calls_require_the_reserved_security_parent_and_original_clock() {
        use kaspa_consensus_core::header::{GC2_HEADER_VERSION, Gc2HeaderExtension};
        let h = kaspa_consensus_core::Hash64::from_u64_word;
        let captured = [h(1), h(2)];
        let ordinary = DelayedSources::Ordinary(vec![h(1), h(2)]);
        let mut header = Header::from_precomputed_hash(h(3), vec![h(2), h(1)]);
        header.daa_score = 20;
        assert!(check_template_sources(&captured, 20, h(1), None, Some(&header), ordinary.blocks()).is_ok());
        header.version = GC2_HEADER_VERSION;
        header.gc2_extension = Gc2HeaderExtension { contract_id: h(4), security_parent: h(2), ordered_acceptance_root: h(5) };
        let selected = [h(2), h(1)];
        let check = |daa, tip, profile, order: &[BlockHash]| {
            check_template_sources(&captured, daa, tip, profile, Some(&header), order)
        };
        assert!(check(20, h(2), Some(h(4)), &selected).is_ok());
        assert!(check(19, h(2), Some(h(4)), &selected).is_err());
        assert!(check(20, h(2), Some(h(4)), ordinary.blocks()).is_err());
        assert!(check(20, h(1), Some(h(4)), ordinary.blocks()).is_err());
        assert!(check(20, h(2), None, &selected).is_err());
        assert!(check(20, h(2), Some(h(7)), &selected).is_err());
        assert!(check(20, h(2), Some(h(4)), &[]).is_err());
    }

    #[test]
    fn verdict_preview_accepts_reordered_parents_but_never_another_mergeset() {
        let h = kaspa_consensus_core::Hash64::from_u64_word;
        let captured = [h(1), h(2)];
        assert!(same_verdict_parents(&captured, &[h(2), h(1)]));
        assert!(!same_verdict_parents(&captured, &[h(1), h(3)]));
        assert!(!same_verdict_parents(&captured, &[h(1), h(1)]));
        assert!(!same_verdict_parents(&captured, &[h(1)]));
    }

    #[test]
    fn only_one_explicit_work_or_court_request_owns_the_reopen() {
        for tag in [work::FINAL_TAG, moe3_award::TAG, court::TAG, court::PARAMETER_TAG, split_filing::TAG] {
            let mut group = [tx(work::TAG.to_vec()), tx(tag.to_vec())];
            for _ in 0..2 {
                assert_eq!(recheck_owner(&group).unwrap().payload.as_slice(), tag);
                group.reverse();
            }
        }
        assert!(recheck_owner(&[tx(original::TAG.to_vec())]).is_none());
    }

    fn replies(n: usize) -> Transaction {
        use kaspa_consensus_core::palw_tb1::panel_reply_carrier::{PANEL_REPLY_KEY_BYTES, PANEL_REPLY_SIGNATURE_BYTES, TAG};
        let mut bytes = TAG.to_vec();
        bytes.resize(bytes.len() + n * (PANEL_REPLY_KEY_BYTES + PANEL_REPLY_SIGNATURE_BYTES), 0);
        tx(bytes)
    }

    fn falcon() -> Vec<u8> {
        let mut raw = b"LMC-EVM2".to_vec();
        raw.resize(raw.len() + 64 + 8 + 12 + 64 + 8 + 8 + 20 + 16, 0);
        raw.push(1);
        raw.extend([0; 20 + 32]);
        raw.extend(61_000u64.to_be_bytes());
        raw.extend([0; 32]);
        raw.extend(3u32.to_be_bytes());
        raw.extend([4, 5, 6]);
        raw.resize(raw.len() + 897 + 666, 0);
        raw
    }

    #[test]
    fn retry_only_a_prospective_merge_with_optional_parents_and_complete_sources() {
        let over = || RuleError::EvmPayloadTxInadmissible(3, "source authorization limit".into());
        assert!(retry_single_parent(over(), 2).is_ok());
        assert!(matches!(retry_single_parent(over(), 1), Err(RuleError::LocalNativeCapacityUnavailable(_))));
        assert!(matches!(retry_single_parent(unavailable(), 2), Err(RuleError::LocalNativeCapacityUnavailable(_))));
        let mut meter = AuthBlock::default();
        let coinbase = Transaction::new(0, vec![], vec![], 0, kaspa_consensus_core::subnets::SUBNETWORK_ID_COINBASE, 0, vec![]);
        let body = [coinbase, replies(1)];
        reserve_member(&mut meter, &body, &EvmExecutionPayload::default(), true, source_context()).unwrap();
        assert_eq!(meter.used().checks, 0);
        reserve_member(&mut meter, &body, &EvmExecutionPayload::default(), false, source_context()).unwrap();
        assert_eq!(meter.used().checks, 1);
    }

    #[test]
    fn ibd_speculation_stops_before_the_first_combined_reservation() {
        use EvmPipelineStep::{Inert, Inline, Queue};
        let validator = || TransactionValidator::new_for_tests(10, 15, 65536, 300, 150, 100, 32, Default::default());
        let legacy = validator();
        let metered = validator().with_auth_limits(Some(100));
        assert_eq!(evm_pipeline_step(&legacy, 91, 100), Queue);
        assert_eq!(evm_pipeline_step(&metered, u64::MAX, u64::MAX), Inert);
        let clocks = [90, 91, 92, 93, 94, 95, 96, 97, 99, 100, 102];
        assert_eq!(clocks.map(|daa| evm_pipeline_step(&metered, 91, daa)),
            [Inert, Queue, Queue, Queue, Queue, Queue, Queue, Queue, Queue, Inline, Inline]);
        // A child crossing the cut still pays for both earlier sources.
        // Repeat after a branch change with a fresh accepting allowance.
        let genesis = source_context().0;
        let rows = EvmExecutionPayload { transactions: vec![falcon(); 256], ..Default::default() };
        let coinbase = Transaction::new(0, vec![], vec![], 0, kaspa_consensus_core::subnets::SUBNETWORK_ID_COINBASE, 0, vec![]);
        for daa in [100, 102, 100] {
            let mut block = metered.source_auth_meter(daa).unwrap();
            for original in [99, 97] {
                reserve_member(&mut block, std::slice::from_ref(&coinbase), &rows, false, (genesis, original, daa)).unwrap();
            }
            assert_eq!(block.used().checks, 512);
            assert!(reserve_member(&mut block, &[replies(1)], &Default::default(), false, (genesis, 99, daa)).is_err());
            assert_eq!(block.used().checks, 512);
        }
        assert_eq!(evm_pipeline_step(&metered, 91, 99), Queue);
    }

    #[test]
    fn coinbase_only_round_still_reserves_every_evm_row_and_refuses_a_partial_source() {
        let coinbase = Transaction::new(0, vec![], vec![], 0, kaspa_consensus_core::subnets::SUBNETWORK_ID_COINBASE, 0, vec![]);
        let body = [coinbase, replies(1)];
        let mut evm = EvmExecutionPayload { transactions: vec![falcon(); 3], ..Default::default() };
        let mut block = AuthBlock::default();
        reserve_member(&mut block, &body, &evm, true, source_context()).unwrap();
        assert_eq!(block.used().checks, 3);
        let before = block.used();
        evm.transactions[1].pop();
        for only_coinbase in [true, false] {
            assert!(matches!(
                reserve_member(&mut block, &body, &evm, only_coinbase, source_context()),
                Err(RuleError::EvmPayloadTxInadmissible(1, _))
            ));
            assert_eq!(block.used(), before);
        }
    }

    #[test]
    fn accepting_source_and_delayed_rechecks_share_the_template_and_replay_limit() {
        let evm = EvmExecutionPayload { transactions: vec![falcon()], ..Default::default() };
        let empty = EvmExecutionPayload::default();
        let trigger = replies(1);
        let mut delayed = AuthBlock::default();
        // 18 x 16 checks and an independent recheck of a selected carrier.
        for _ in 0..18 {
            reserve_member(&mut delayed, &[replies(16)], &empty, false, source_context()).unwrap();
        }
        delayed.reserve_court_recheck(&trigger, 1).unwrap();
        let accepting = [trigger];
        let mut template = delayed.clone();
        reserve_member(&mut template, &accepting, &evm, false, source_context()).unwrap();
        assert_eq!(template.used().auth_bytes, 290 * 7219 + 1563);
        let mut replay = AuthBlock::default();
        reserve_member(&mut replay, &accepting, &evm, false, source_context()).unwrap();
        for _ in 0..18 {
            reserve_member(&mut replay, &[replies(16)], &empty, false, source_context()).unwrap();
        }
        replay.reserve_court_recheck(&accepting[0], 1).unwrap();
        assert_eq!(replay.used(), template.used());
        let before = replay.used();
        for meter in [&mut replay, &mut template] {
            assert!(reserve_member(meter, &accepting, &empty, false, source_context()).is_err());
            assert_eq!(meter.used(), before);
        }
        // The same optional transaction would fit an incorrectly empty
        // source meter. Refill starts with the immutable delayed prefix.
        reserve_member(&mut AuthBlock::default(), &accepting, &empty, false, source_context()).unwrap();
        assert_eq!(delayed.used().checks, 289);
    }

    #[test]
    fn mandatory_reopen_precedes_optional_evm_and_supplied_tail_is_not_silently_trimmed() {
        let (genesis, daa, _) = source_context();
        let trigger = replies(1);
        let mut prefix = AuthBlock::default();
        for _ in 0..18 {
            prefix.reserve_native(&replies(16)).unwrap();
        }
        prefix.reserve_native(&trigger).unwrap();
        let mut optional = EvmTemplateData { transactions: vec![falcon(); 3], ..Default::default() };
        reserve_template_system(&mut prefix, &optional).unwrap();
        // 289 checks admit the entire EVM list, leaving too little for
        // the mandatory recheck. That ordering would starve the trigger.
        let mut premature = prefix.clone();
        reserve_evm_rows(&mut premature, &optional.transactions, genesis, daa, daa).unwrap();
        assert!(premature.reserve_court_recheck(&trigger, 1).is_err());

        prefix.reserve_court_recheck(&trigger, 1).unwrap();
        assert!(matches!(
            reserve_evm_rows(&mut prefix.clone(), &optional.transactions, genesis, daa, daa),
            Err(RuleError::EvmPayloadTxInadmissible(2, _))
        ));
        let mut replay = prefix.clone();
        reserve_optional_evm(&mut prefix, &mut optional, genesis, daa).unwrap();
        assert_eq!(optional.transactions.len(), 2);
        let kept = EvmExecutionPayload { transactions: optional.transactions, ..Default::default() };
        reserve_member(&mut replay, &[], &kept, false, (genesis, daa, daa)).unwrap();
        assert_eq!(prefix.used(), replay.used());
        assert_eq!(prefix.used().auth_bytes, 290 * 7219 + 2 * 1563);

        let mut invalid_head = EvmTemplateData { transactions: vec![vec![], falcon()], ..Default::default() };
        let mut next = AuthBlock::default();
        reserve_optional_evm(&mut next, &mut invalid_head, genesis, daa).unwrap();
        assert!(invalid_head.transactions.is_empty());
        assert_eq!(next.used().checks, 0);
        assert_eq!(prefix.used(), replay.used());
    }

    #[test]
    fn cloned_template_prefix_retains_dedicated_internal_reservations() {
        use kaspa_consensus_core::pq_accounts::auth_limits::{Declaration, Scheme, SignedFields};
        let declaration = |n: u64| {
            let bytes = [n, 8192 * n, 4 * n].repeat(2).into_iter().flat_map(u64::to_le_bytes).collect::<Vec<_>>();
            Declaration::read(SignedFields::InternalAndF003, &bytes).unwrap()
        };
        let mut prefix = AuthBlock::default();
        for _ in 0..7 {
            prefix.reserve(Scheme::Falcon512.cost(), declaration(8)).unwrap().finish().unwrap();
        }
        for _ in 0..2 {
            let mut candidate = prefix.clone();
            candidate.reserve(Scheme::Falcon512.cost(), declaration(8)).unwrap().finish().unwrap();
            let retained = candidate.used();
            assert!(candidate.reserve(Scheme::Falcon512.cost(), declaration(1)).is_err());
            assert_eq!(candidate.used(), retained);
            reserve_member(&mut candidate, &[replies(1)], &EvmExecutionPayload::default(), false, source_context()).unwrap();
        }
    }

    #[test]
    fn optional_annex_preserves_f003_and_keeps_the_last_fitting_selection() {
        use kaspa_consensus_core::pq_accounts::auth_limits::{Declaration, Scheme, SignedFields};
        let group = |calls: u64| {
            let bytes = [calls, 8192 * calls, 4 * calls].repeat(2).into_iter().flat_map(u64::to_le_bytes).collect::<Vec<_>>();
            let declaration = Declaration::read(SignedFields::InternalAndF003, &bytes).unwrap();
            let mut block = AuthBlock::default();
            block.reserve(Scheme::Falcon512.cost(), declaration).unwrap().finish().unwrap();
            block
        };
        let mut selected = SourceTotals::default();
        for _ in 0..7 {
            assert!(selected.include(&group(8)));
        }
        assert!(selected.include(&group(7)));
        assert!(!selected.include(&group(2)));
        assert!(selected.include(&group(1)));
        assert!(!selected.include(&group(1)));
        let mut ordinary = AuthBlock::default();
        let mut evm = EvmExecutionPayload { transactions: vec![falcon()], ..Default::default() };
        reserve_member(&mut ordinary, &[replies(1)], &evm, false, source_context()).unwrap();
        assert!(selected.include(&ordinary));
        // A malformed row is an error in the source, never a soft no-fit.
        evm.transactions[0].pop();
        assert!(matches!(
            reserve_member(&mut ordinary, &[], &evm, false, source_context()),
            Err(RuleError::EvmPayloadTxInadmissible(0, _))
        ));
    }

    #[test]
    fn merged_accounts_panel_and_evm_replay_the_same_physical_prefix() {
        let mut command = misaka_pq_auth::account::COMMAND_MAGIC.to_vec();
        command.resize(command.len() + 66 + 2592 + 64 + 4627 + 29792, 0);
        let native = vec![tx(command), replies(1)];
        let evm = EvmExecutionPayload { transactions: vec![falcon()], ..Default::default() };
        let run = |body: &[Transaction], payload: &EvmExecutionPayload| {
            let mut meter = AuthBlock::default();
            for _ in 0..45 {
                reserve_member(&mut meter, body, payload, false, source_context()).unwrap();
            }
            assert_eq!(meter.used().auth_bytes, 45 * (37075 + 7219 + 1563));
            reserve_member(&mut meter, &[replies(4)], &EvmExecutionPayload::default(), false, source_context()).unwrap();
            for _ in 0..3 {
                reserve_member(&mut meter, &[], payload, false, source_context()).unwrap();
            }
            let before = meter.used();
            assert_eq!(before.auth_bytes, 2_097_130);
            assert!(matches!(
                reserve_member(&mut meter, &[], payload, false, source_context()),
                Err(RuleError::EvmPayloadTxInadmissible(..))
            ));
            assert_eq!(meter.used(), before);
            before
        };
        let reopened: Vec<Transaction> = borsh::from_slice(&borsh::to_vec(&native).unwrap()).unwrap();
        let reopened_evm = borsh::from_slice(&borsh::to_vec(&evm).unwrap()).unwrap();
        assert_eq!(run(&native, &evm), run(&reopened, &reopened_evm));
    }
}
