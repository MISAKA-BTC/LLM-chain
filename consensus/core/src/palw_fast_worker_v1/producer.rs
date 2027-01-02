//! Read-only numerical work from an actually bound v2 Job and native EXEC entropy.
//! No candidate, local file or missed Ticket creates an accepted Original.
use crate::{
    Hash64,
    block::Block,
    config::params::Params,
    palw_gc2::runtime::{ProposedInput, Runtime, WorkProposalV1},
    palw_state_v2::{
        PalwBondKeyV2, PalwChainStateV2,
        fast_jobs::{AcceptedJobOfferV1, JobPhaseV1},
    },
    palw_tb1::exec_registration::{ExecRegistrationProfile, bonded_beneficiary},
};
use std::io;
fn invalid(s: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s.to_string())
}
/// Cheap scheduling filter on an already enumerated native offer. Certificate,
/// funding, authority and tip must still be verified by the producer.
pub fn pending_producer_slot(row: &AcceptedJobOfferV1) -> Option<(Hash64, u64, Hash64)> {
    if row.offer.version != 2 || row.offer.review.is_none() || row.original_fee_paid.is_some() || row.original_fee_released {
        return None;
    }
    let JobPhaseV1::ExecBound { close, slot, reservation } = row.phase else { return None };
    Some((close, slot, reservation))
}

pub fn producer_locator(state: &PalwChainStateV2, offer: Hash64) -> io::Result<Option<(Hash64, u64, Hash64)>> {
    let Some(row) = state.fast_cycle_offer(offer)? else { return Ok(None) };
    let Some((close, slot, reservation)) = pending_producer_slot(&row) else { return Ok(None) };
    if state.fast_exec_certificate(close)?.is_none() {
        return Ok(None);
    }
    Ok(Some((close, slot, reservation)))
}
pub struct ProducerWorkV1 {
    pub offer: AcceptedJobOfferV1,
    pub context: Vec<u8>,
    pub proposal: WorkProposalV1,
    pub runtime: Runtime,
    pub input: ProposedInput,
    pub class: crate::palw_tir_class_v1::PalwTirClassV1,
    pub layout: Vec<u8>,
    pub base: Vec<u8>,
    pub frame: Vec<u8>,
    pub producer: PalwBondKeyV2,
    pub producer_key: [u8; 2592],
    pub producer_operator: Hash64,
    pub producer_lot: u64,
    pub producer_principal: u64,
    pub close_daa: u64,
    _workspace: Option<crate::palw_native_resource_v1::NativeDemandLeaseV1>,
    _retained_source: Option<crate::palw_native_resource_v1::NativeDemandLeaseV1>,
}
impl ProducerWorkV1 {
    pub fn read(
        params: &Params,
        state: &PalwChainStateV2,
        selected_header: Hash64,
        offer_id: Hash64,
        proposal: &WorkProposalV1,
        close: &Block,
        prompt: &[u32],
    ) -> io::Result<Option<Self>> {
        use crate::palw_model_market_v1::moe2::{award_reference::Moe2AwardReference, settlement::Moe2ExecSlot};
        use crate::palw_tb1::qf1_original_carrier::{check_winner_funding, check_winner_intake_authority};
        let Some((expected, slot, reservation)) = producer_locator(state, offer_id)? else { return Ok(None) };
        if close.hash() != expected {
            return Err(invalid("producer changes native EXEC locator"));
        }
        let offer = state.fast_cycle_offer(offer_id)?.ok_or_else(|| invalid("producer lost original Job"))?;
        let terms = offer.offer.review.as_ref().ok_or_else(|| invalid("producer lost original review terms"))?;
        let lease = state.fast_cycle_lease(offer.offer.lease)?.ok_or_else(|| invalid("producer lost original lease"))?;
        let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        let clock = lease
            .profile
            .origin_ms
            .checked_add(state.selected_rate_clock_ms()?.ok_or(io::ErrorKind::WouldBlock)?)
            .ok_or_else(|| invalid("producer native clock overflow"))?;
        if clock >= terms.original_deadline_ms || point.daa_score >= terms.original_deadline_daa {
            return Ok(None);
        }
        let (context, registration, _) = state.execution_registration(close, slot)?;
        let ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, accepted, .. } = registration.profile else {
            return Err(invalid("producer EXEC has no actual registered HEX64 job"));
        };
        let cycle = registration.fast_final.ok_or_else(|| invalid("producer lost original FastFinal terms"))?;
        if state.fast_cycle_offer_for_terms(&cycle)?.as_ref().map(|r| r.id()) != Some(offer_id)
            || registration.owner != &offer.offer.job.owner
            || registration.target != offer.offer.job.target
        {
            return Err(invalid("producer registration changes the immutable pre-randomness Job"));
        }
        let gc2 = params.isolated_gc2_profile_at(registration.open_daa).ok_or_else(|| invalid("producer GC2 profile unavailable"))?;
        proposal
            .check_selected(params, state, selected_header, close, &registration, slot, reservation)
            .map_err(|e| invalid(format!("producer selected proposal: {e:?}")))?;
        let quote = registration.quote.ok_or_else(|| invalid("producer lost original reward quote"))?;
        let exec_slot =
            Moe2ExecSlot { registration: registration.key, slot, close: close.hash(), close_daa: close.header.daa_score, quote };
        if exec_slot.reservation_key() != reservation {
            return Err(invalid("producer reservation differs"));
        }
        let producer = terms.miner_bond;
        let bond = state.bond(&producer).ok_or_else(|| invalid("producer original Bond missing"))?;
        let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            return Err(invalid("producer needs native consensus authority"));
        };
        check_winner_intake_authority(
            state,
            &bundle.state,
            params.palw_current_protocol_cut(),
            point.daa_score,
            (registration.class_id, accepted, descriptor),
            producer,
        )
        .map_err(invalid)?;
        if bonded_beneficiary(&producer, bond.payout_payload) != registration.beneficiary {
            return Err(invalid("producer payout differs"));
        }
        let record = state.tir_class_v1(&registration.class_id).ok_or_else(|| invalid("producer registered TIR unavailable"))?;
        record.check_program_v1().map_err(invalid)?;
        let (layout, base, frame) = crate::palw_qf1::certified_hex64_program(close, descriptor).map_err(invalid)?;
        let capacity = |e: crate::palw_native_resource_v1::NativeCoverageV1| io::Error::new(io::ErrorKind::WouldBlock, e.to_string());
        let mut requests = crate::palw_native_resource_v1::TirNativeRequestsV1::new();
        for n in [context.len(), layout.len(), base.len(), frame.len(), proposal.work_context.len()] {
            requests.exact_v1::<u8>(n as u64).map_err(capacity)?;
        }
        let mut retained_source =
            crate::palw_native_resource_v1::reserve_native_pending_requests_v1(requests.bytes_v1()).map_err(capacity)?;
        let mut workspace = crate::palw_gc2::runtime::reserve_input_workspace(&record.program, layout, registration.job_tokens)
            .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e.to_string()))?;
        let class = crate::palw_tir_class_v1::PalwTirClassV1 {
            version: crate::palw_tir_class_v1::PALW_TIR_CLASS_VERSION_V1,
            program: record.program.as_ref().clone(),
            layout: borsh::from_slice(layout)?,
            tokenizer_id: record.tokenizer_id,
        };
        if class.layout_digest() != record.layout_digest || record.prim_set_id != crate::palw_tir_v1::palw_tir_prim_set_id_v1() {
            return Err(invalid("producer layout or numerical primitive source differs"));
        }
        let runtime = Runtime::open(gc2, context, &class, base, frame).map_err(|e| invalid(format!("producer runtime: {e:?}")))?;
        let input = runtime.propose_input(proposal, state, prompt).map_err(|e| invalid(format!("producer input: {e:?}")))?;
        check_winner_funding(
            Moe2AwardReference::for_slot(Hash64::default(), input.container_label(), &exec_slot),
            state,
            point.daa_score,
            &registration,
            close.header.daa_score,
        )
        .map_err(invalid)?;
        if state.winner_work_material_bytes(reservation)
            != Some(runtime.winner_reserved_bytes().map_err(|e| invalid(format!("producer material: {e:?}")))?)
        {
            return Err(invalid("producer actual retained material budget differs"));
        }
        let policy = params.palw_bmr1_policy.ok_or_else(|| invalid("producer lacks Miner responsibility policy"))?;
        let budget =
            state.bond_budget().and_then(|b| b.claim_row(&reservation)).ok_or_else(|| invalid("producer funded liability missing"))?;
        let producer_principal = u64::try_from(budget.liability_sompi.min(u128::from(policy.miner_cap))).map_err(invalid)?;
        let producer_lot = state
            .bmr1_source(producer)
            .map_or(0, |s| s.sequence)
            .checked_add(1)
            .ok_or_else(|| invalid("producer responsibility lot overflow"))?;
        let producer_key = bond.pubkey.as_slice().try_into().map_err(|_| invalid("producer Bond has no ML87 key"))?;
        let producer_operator = bond.operator_id;
        let result = Self {
            offer,
            context: context.to_vec(),
            proposal: proposal.clone(),
            runtime,
            input,
            class,
            layout: layout.to_vec(),
            base: base.to_vec(),
            frame: frame.to_vec(),
            producer,
            producer_key,
            producer_operator,
            producer_lot,
            producer_principal,
            close_daa: close.header.daa_score,
            _workspace: workspace.take(),
            _retained_source: retained_source.take(),
        };
        let mut result = result;
        if let Some(lease) = result._workspace.as_mut() {
            lease.materialized_v1();
        }
        if let Some(lease) = result._retained_source.as_mut() {
            lease.materialized_v1();
        }
        Ok(Some(result))
    }
}
