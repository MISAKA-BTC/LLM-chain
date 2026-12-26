//! Bounded diagnostic projections of one actual checked native post-state.
//! These views do not construct an issuer, authorize a packet, or infer acceptance
//! from a worker journal. A moving selected point is a retryable unobserved read.
use kaspa_consensus_core::{
    api::ConsensusApi, blockstatus::BlockStatus, config::params::Params,
    hashing::header::hash, palw_minimal_review_v1::{MinimalRandomnessV1, ReviewRoleV1},
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2,
        moe3_order::batch::venue::LISTING_VIEW,
        fast_cycle::FastCycleLeaseReceipt,
        fast_jobs::{AcceptedJobOfferV1, JobPhaseV1},
        fast_vss::{PhaseCutV1, cycle_id}},
    palw_tb1::vss_public::successor_ready::CommonVssEpoch,
    palw_unified_carrier_and_eligibility_v1::schedule::NativeRateClockPolicy,
    Hash64,
};
use serde_json::{Value, json};
use std::io;

mod payout;
pub(crate) const ORDER_VIEW: &str = "moe3-continuous-order-v1";
pub(crate) const LEASE_SOURCE_VIEW: &str = "minimal-resident-lease-source-v2";
const MAX_ROWS: usize = 64;
const MAX_CONFIRMATIONS: u32 = 64;
const MAX_JSON_BYTES: usize = 512 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Query {
    Payout(kaspa_rpc_core::market_payout::Query),
    Listing { tip: Hash64, model: Hash64 },
    Order { tip: Hash64, order: Hash64 },
    State { tip: Hash64 },
    LeaseSource { tip: Hash64 },
    Stop { tip: Hash64, model: Hash64, cause: Hash64, deadline: u64, fee: Option<kaspa_consensus_core::tx::TransactionOutpoint> },
    Cycle { tip: Hash64, lease: Hash64, sequence: u64 },
    Claim { tip: Hash64, claim: Hash64 },
}
impl Query {
    pub(crate) fn tip(self) -> Hash64 {
        match self {
            Self::Payout(q) => q.tip,
            Self::Order { tip, .. } | Self::Listing { tip, .. } | Self::Stop { tip, .. } | Self::State { tip } | Self::LeaseSource { tip }
            | Self::Cycle { tip, .. } | Self::Claim { tip, .. } => tip,
        }
    }
    fn kind(self) -> &'static str {
        match self {
            Self::Payout(_) => kaspa_rpc_core::market_payout::VIEW,
            Self::Listing { .. } => LISTING_VIEW,
            Self::Order { .. } => ORDER_VIEW,
            Self::Stop { .. } => "mad2-model-stop-v1",
            Self::State { .. } => "minimal-resident-state-v1",
            Self::LeaseSource { .. } => LEASE_SOURCE_VIEW,
            Self::Cycle { .. } => "minimal-resident-cycle-v1",
            Self::Claim { .. } => "minimal-resident-claim-v1",
        }
    }
}
fn bad(why: &'static str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, why) }
fn input() -> io::Error { io::Error::new(io::ErrorKind::InvalidInput,
    "expected exact TIP, TIP/MODEL, TIP/ORDER, TIP/LEASE/SEQUENCE, or TIP/CLAIM for the selected resident view") }
fn pending(why: &'static str) -> io::Error { io::Error::new(io::ErrorKind::WouldBlock, why) }
fn other(error: impl std::fmt::Display) -> io::Error { io::Error::other(error.to_string()) }
fn id(text: &str) -> io::Result<Hash64> {
    if text.len() != 128 || !text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) { return Err(input()); }
    let value: Hash64 = text.parse().map_err(|_| input())?;
    if value == Hash64::default() { return Err(input()); }
    Ok(value)
}
pub(crate) fn parse(view: &str, key: &str) -> io::Result<Query> {
    if view == kaspa_rpc_core::market_payout::VIEW { return kaspa_rpc_core::market_payout::Query::decode(key).map(Query::Payout); }
    if view == "mad2-model-stop-v1" {
        let malformed = || io::Error::new(io::ErrorKind::InvalidInput, "invalid stop review key");
        if key.len() > 4 * 128 + 5 + 20 + 10 { return Err(malformed()); }
        let mut parts = key.split('/');
        let tip = id(parts.next().ok_or_else(malformed)?)?;
        let model = id(parts.next().ok_or_else(malformed)?)?;
        let cause = id(parts.next().ok_or_else(malformed)?)?;
        let raw = parts.next().ok_or_else(malformed)?;
        let deadline: u64 = raw.parse().map_err(|_| malformed())?;
        if deadline == 0 || deadline.to_string() != raw { return Err(malformed()); }
        let fee = if let Some(tx) = parts.next() {
            let raw = parts.next().ok_or_else(malformed)?;
            let index: u32 = raw.parse().map_err(|_| malformed())?;
            if raw != index.to_string() { return Err(malformed()); }
            Some(kaspa_consensus_core::tx::TransactionOutpoint::new(id(tx)?, index))
        } else { None };
        if parts.next().is_some() { return Err(malformed()); }
        return Ok(Query::Stop { tip, model, cause, deadline, fee });
    }
    if key.len() > 128 + 1 + 128 + 1 + 20 { return Err(input()); }
    let mut p = key.split('/');
    let tip = id(p.next().ok_or_else(input)?)?;
    let query = match view {
        ORDER_VIEW => Query::Order { tip, order: id(p.next().ok_or_else(input)?)? },
        LISTING_VIEW => Query::Listing { tip, model: id(p.next().ok_or_else(input)?)? },
        "minimal-resident-state-v1" => Query::State { tip },
        LEASE_SOURCE_VIEW => Query::LeaseSource { tip },
        "minimal-resident-cycle-v1" => {
            let lease = id(p.next().ok_or_else(input)?)?;
            let text = p.next().ok_or_else(input)?;
            if text.is_empty() || text.len() > 20 || !text.bytes().all(|b| b.is_ascii_digit())
                || text.len() > 1 && text.starts_with('0') { return Err(input()); }
            let sequence = text.parse().map_err(|_| input())?;
            Query::Cycle { tip, lease, sequence }
        }
        "minimal-resident-claim-v1" => Query::Claim { tip, claim: id(p.next().ok_or_else(input)?)? },
        _ => return Err(input()),
    };
    if p.next().is_some() { return Err(input()); }
    Ok(query)
}
fn bounded(count: usize, why: &'static str) -> io::Result<()> {
    if count > MAX_ROWS { Err(bad(why)) } else { Ok(()) }
}
fn check_sequence(lease: &FastCycleLeaseReceipt, sequence: u64) -> io::Result<()> {
    if sequence < lease.lease.first_sequence || sequence >= lease.lease.end_sequence_exclusive {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "sequence is outside the exact native lease"));
    }
    if lease.profile.max_jobs_per_cycle > MAX_ROWS as u64 { return Err(bad("native cycle exceeds observation offer bound")); }
    Ok(())
}
fn point(p: &PalwBlockContextV2) -> Value {
    json!({"block":p.block,"daa":p.daa_score.to_string(),"blue":p.blue_score.to_string()})
}
fn phase(p: &PhaseCutV1) -> Value {
    json!({"block":p.block,"daa":p.daa_score.to_string(),"blue":p.blue_score.to_string(),"clockMs":p.clock_ms.to_string()})
}
fn randomness(r: &MinimalRandomnessV1) -> Value {
    json!({"role":r.role,"candidateSet":r.candidate_set,"round":r.round,"certificate":r.certificate,
        "commitment":r.commitment,"accepted":point(&r.accepted)})
}
fn lease_view(r: &FastCycleLeaseReceipt) -> Value {
    json!({"id":r.id(),"profile":r.profile.id(),"sourceAnchor":r.lease.source_anchor,
        "roleAssignment":r.lease.role_assignment,"roleEpoch":r.lease.role_epoch.to_string(),
        "firstSequence":r.lease.first_sequence.to_string(),"endSequenceExclusive":r.lease.end_sequence_exclusive.to_string(),
        "acceptedBlock":r.accepted_block,"acceptedDaa":r.accepted_daa.to_string(),"acceptedClockMs":r.accepted_clock_ms.to_string(),
        "coverageUntilMs":r.lease.coverage_until_ms.to_string(),"operationalKeys":r.lease.operational_keys,
        "fundingIntent":r.lease.funding_intent,"capacityReservation":r.lease.capacity_reservation,
        "maxJobsPerCycle":r.profile.max_jobs_per_cycle.to_string(),"originMs":r.profile.origin_ms.to_string(),
        "cycleMs":kaspa_consensus_core::palw_fast_final600::EXECUTION_CYCLE_MS.to_string(),"releasedSeats":r.released_seats,"closed":r.closed()})
}
fn offer_view(state: &PalwChainStateV2, r: &AcceptedJobOfferV1) -> io::Result<Value> {
    // Display only the exact native signing-message extent and digest. The
    // observer need not parse local Borsh or reconstruct its framing/domain.
    let message = r.offer.message()?;
    let signing_message_sha256 = kaspa_consensus_core::config::gc2_input::sha256_reader(message.as_slice())?;
    let phase = match &r.phase {
        JobPhaseV1::Queued => json!({"kind":"queued"}),
        JobPhaseV1::ExecBound { close, slot, reservation } => json!({"kind":"exec-bound","close":close,"slot":slot.to_string(),"reservation":reservation}),
        JobPhaseV1::Unexecuted { block, clock_ms } => json!({"kind":"unexecuted","block":block,"clockMs":clock_ms.to_string()}),
    };
    Ok(json!({"id":r.id(),"version":r.offer.version,"lease":r.offer.lease,"sequence":r.offer.cycle_sequence.to_string(),
        "signingMessageBytes":message.len().to_string(),"signingMessageSha256":signing_message_sha256,
        "profile":r.offer.profile,"publicMinimalContract":state.fast_job_public_contract(r.id())?,"sourceAnchor":r.offer.source_anchor,"job":r.offer.job.job,
        "model":r.offer.job.accepted_model,"class":r.offer.job.class_id,
        "ownerKeyId":kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(&r.offer.job.owner),
        "minimalReview":r.offer.review.is_some(),"accepted":point(&r.accepted),"acceptedClockMs":r.accepted_clock_ms.to_string(),
        "rewardReservation":r.reward_reservation,"reservedRewardSompi":r.reserved_reward_sompi.to_string(),
        "feePayer":r.fee_payer,"originalFeePaid":r.original_fee_paid,"originalFeeReleased":r.original_fee_released,"phase":phase}))
}
fn epoch_view(e: &CommonVssEpoch) -> Value {
    let keys: Vec<_> = e.keys.iter().map(|key|kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(key)).collect();
    let commitments: Vec<_> = e.keys.iter().map(kaspa_consensus_core::palw_fast_final600::permit::owner_key_commitment).collect();
    json!({"epoch":e.epoch_number.to_string(),"assignment":e.assignment,"authority":e.authority_id,
        "capacityPolicy":e.capacity_policy,"activatedAt":e.activated_at,"keyAcceptanceBlocks":e.key_blocks,
        "operationalKeyIds":keys,"operationalKeyCommitments":commitments})
}
fn resident_state(state: &PalwChainStateV2) -> io::Result<Value> {
    let current = CommonVssEpoch::from_state(state)?;
    let handover = match state.tb1_current_common_handover()? {
        None => None,
        Some(round) => {
            let h = state.tb1_common_handover(round)?.ok_or_else(||bad("selected ROLE handover is missing"))?;
            if h.round() != round { return Err(bad("selected ROLE round differs")); }
            let predecessor = CommonVssEpoch::for_role_round(state, h.source_round)?
                .ok_or_else(||bad("selected ROLE handover lost its predecessor"))?;
            let edge = predecessor.authority_id.map(|a|state.tb1_cohort_successor(a)).transpose()?.flatten();
            Some(json!({"round":round,"block":h.block,"parent":h.parent,"sourceRound":h.source_round,
                "assignment":h.assignment,"epoch":h.epoch_number.to_string(),"predecessor":epoch_view(&predecessor),
                "nativeSuccessorEdge":edge}))
        }
    };
    // The native getter itself bounds the active index before loading rows.
    // Closed history is addressed by exact lease ID; it is never silently truncated.
    let leases = state.fast_cycle_leases()?;
    bounded(leases.len(), "active leases exceed observation bound")?;
    Ok(json!({"currentRole":current.as_ref().map(epoch_view),"currentHandover":handover,
        "activeLeases":leases.iter().map(lease_view).collect::<Vec<_>>(),
        "activeLeasesComplete":true,"historicalLeasesEnumerated":false,"rowLimit":MAX_ROWS}))
}
fn global_offers(
    lease: Hash64, local: impl Iterator<Item = Hash64>, members: &[(Hash64, Hash64)],
) -> io::Result<Value> {
    bounded(members.len(), "global offers exceed observation bound")?;
    if !local.eq(members.iter().filter_map(|&(id, owner)| (owner == lease).then_some(id))) {
        return Err(bad("global and lease offer indexes disagree"));
    }
    Ok(Value::Array(members.iter().map(|(id, owner)| json!({"id":id,"lease":owner})).collect()))
}

fn cycle(state: &PalwChainStateV2, lease_id: Hash64, sequence: u64) -> io::Result<Option<Value>> {
    let Some(lease) = state.fast_cycle_lease(lease_id)? else { return Ok(None); };
    check_sequence(&lease, sequence)?;
    let offers = state.fast_cycle_collected_offers(lease_id, sequence)?;
    bounded(offers.len(), "collected offers exceed observation bound")?;
    let global = if lease.profile.max_jobs_per_cycle <= MAX_ROWS as u64 {
        let members = state.fast_cycle_profile_occupancy(&lease.profile, sequence, MAX_ROWS)?;
        Some(global_offers(lease_id, offers.iter().map(|row| row.id()), &members)?)
    } else {
        // Retain the old per-lease diagnostic when the full bound is too large.
        None
    };
    let queue = state.fast_cycle_queue(lease_id, sequence)?;
    if let Some(q) = &queue { bounded(q.inner_offer_ids.len(), "frozen offers exceed observation bound")?; }
    let cycle_id = cycle_id(lease_id, sequence);
    let preparation = state.fast_vss_cycle(cycle_id)?;
    let ready = state.fast_vss_ready(lease_id, sequence)?;
    let mut certificates = Vec::new();
    if let Some(row) = &preparation {
        if row.plan.lease != lease_id || row.plan.cycle_sequence != sequence { return Err(bad("cycle preparation crosses query scope")); }
        for round in row.round_refs(state)? {
            if let Some(c) = state.fast_vss_certificate(round.id())? {
                if c.cycle != cycle_id || c.round != round.id() { return Err(bad("cycle certificate crosses query scope")); }
                certificates.push(json!({"round":c.round,"purposeIndex":c.purpose,"close":c.close,"freeze":c.freeze,
                    "accepted":phase(&c.accepted),"parent":c.parent,"releaseRoot":c.release_root}));
            }
        }
    }
    let exec = state.fast_exec_close_for_cycle(cycle_id)?;
    let mut originals = Vec::new();
    if let Some(close) = &exec {
        if close.lease != lease_id || close.close.cycle != cycle_id { return Err(bad("EXEC close crosses query scope")); }
        bounded(close.close.rows.len(), "EXEC slots exceed observation bound")?;
        for (slot, row) in close.close.rows.iter().enumerate() {
            let original = state.qf1_original_for_slot(close.accepted.block, slot as u64)?;
            let claim = if let Some((claim, _)) = original {
                let offer = state.minimal_review_original_offer(claim)?.ok_or_else(||bad("minimal EXEC Original lost its accepted offer"))?;
                if offer.id() != row.offer || offer.offer.lease != lease_id || offer.offer.cycle_sequence != sequence {
                    return Err(bad("EXEC Original crosses exact offer, lease or sequence"));
                }
                Some(claim)
            } else { None };
            originals.push(json!({"slot":slot,"offer":row.offer,"claim":claim}));
        }
    }
    let preparation = preparation.as_ref().map(|r|json!({"version":r.plan.version,"initialized":phase(&r.initialized),
        "cuts":r.cuts.iter().map(|c|c.as_ref().map(phase)).collect::<Vec<_>>(),"reclaimedAt":r.reclaimed_at.as_ref().map(phase)}));
    let ready = ready.as_ref().map(|r|json!({"id":r.id(),"accepted":phase(&r.accepted),
        "rounds":r.rounds.iter().map(|q|json!({"round":q.round,"readyCut":q.ready_cut,
            "qualificationRoot":q.qual_root,"rosterRoot":q.roster_root,"dealerMask":q.dealer_mask})).collect::<Vec<_>>()}));
    let queue = queue.as_ref().map(|q|json!({"acceptedBlock":q.accepted_block,"sourceAnchor":q.source_anchor,
        "acceptedDaa":q.accepted_daa.to_string(),"acceptedBlue":q.accepted_blue.to_string(),
        "acceptedClockMs":q.accepted_clock_ms.to_string(),"registrationSet":q.registration_set,
        "fundingReservation":q.funding_reservation,"resourceEnvelope":q.resource_envelope,"offers":q.inner_offer_ids}));
    let exec = exec.as_ref().map(|e|json!({"accepted":point(&e.accepted),"round":e.close.round,"ready":e.ready,"freeze":e.freeze,
        "parent":e.close.parent,"clockMs":e.clock_ms.to_string(),"slots":originals}));
    Ok(Some(json!({"lease":lease_view(&lease),"sequence":sequence.to_string(),"cycle":cycle_id,
        "cycleStartMs":lease.profile.cycle_start(sequence).map_err(other)?.to_string(),"queue":queue,
        "profileOffers":global,
        "offers":offers.iter().map(|r| offer_view(state, r)).collect::<io::Result<Vec<_>>>()?,"offersComplete":true,"preparation":preparation,
        "ready":ready,"certificates":certificates,"exec":exec,"rowLimit":MAX_ROWS,
        "reviewRandomnessLocation":"the exact Claim view contains independent post-Original G14 and GateC certificates"})))
}

fn claim(state: &PalwChainStateV2, claim: Hash64) -> io::Result<Option<Value>> {
    let Some(offer) = state.minimal_review_original_offer(claim)? else { return Ok(None); };
    if offer.offer.version != 2 || offer.offer.review.is_none() { return Ok(None); }
    let lease = state.fast_cycle_lease(offer.offer.lease)?.ok_or_else(||bad("minimal Original lost its native lease"))?;
    check_sequence(&lease, offer.offer.cycle_sequence)?;
    let original = kaspa_consensus_core::palw_fast_worker_v1::minimal_review::original_observation(state, claim)?
        .ok_or_else(||bad("minimal Original lost its actual native source"))?;
    let reservation_id = match &offer.phase {
        JobPhaseV1::ExecBound { close,slot,reservation }
            if *close == original.execution_anchor() && *slot == original.exec_slot() && *reservation == original.reservation() => *reservation,
        _ => return Err(bad("minimal Original differs from its exact accepted EXEC slot reservation")),
    };
    let Some(set) = state.minimal_review_candidate_set(claim)? else {
        // A natural Original precedes the owner's actual work-facts admission.
        // Absence at this stage is waiting, not a fabricated or corrupt approval.
        return Ok(Some(json!({"claim":claim,"offer":offer_view(state, &offer)?,"lease":lease_view(&lease),
            "original":{"block":original.original_block(),"work":original.work_key(),
                "executionAnchor":original.execution_anchor(),"execSlot":original.exec_slot().to_string(),
                "reservation":reservation_id,"openDaa":original.open_daa().to_string()},
            "ownerWorkAdmissionPending":true,"candidateSet":null,"reviews":[],"dualApproval":null,
            "publicWindow":null,"nativeFinal":null,"actualIssuance":null,"retainedSourceConfirmation":null,
            "expiredUnissuedRight":null,"reason":"native Original accepted; awaiting actual owner work-facts admission"})));
    };
    set.validate()?;
    if set.source.claim != claim || set.source.original_block != original.original_block() || set.source.work_key != original.work_key()
        || set.source.profile != offer.offer.profile || set.source.profile != lease.profile.id() {
        return Err(bad("minimal Original crosses its fixed Claim/profile namespace"));
    }
    bounded(set.candidates.len(), "review candidate set exceeds observation bound")?;
    let mut reviews = Vec::new();
    for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
        let allocation = state.minimal_review_allocation(claim, role)?;
        if let Some(a) = &allocation {
            bounded(a.ordered_candidates.len(), "review order exceeds observation bound")?;
            if a.claim != claim || a.candidate_set != set.id() || a.role != role { return Err(bad("review allocation crosses fixed Claim scope")); }
            // Use the retained-allocation validator, not merely the current-row index.
            if state.minimal_review_allocation_by_id(a.id())?.as_ref() != Some(a) { return Err(bad("review allocation lost its retained owner")); }
        }
        let random = state.minimal_review_randomness(claim, role, set.id())?;
        let signed = state.minimal_review_signed_approval(claim, role)?.is_some();
        let selected_candidate = allocation.as_ref().and_then(|a|a.selected());
        let candidate = selected_candidate.map(|id|set.candidates.iter().find(|c|c.panel_id == id)
            .ok_or_else(||bad("allocated reviewer is absent from fixed candidate set"))).transpose()?;
        reviews.push(json!({"role":role,"randomness":random.as_ref().map(randomness),
            "allocation":allocation.as_ref().map(|a|json!({"id":a.id(),"accepted":point(&a.accepted),
                "candidateSet":a.candidate_set,"position":a.position,"selectedCandidate":a.selected(),
                "randomness":randomness(&a.randomness),"originalDeadlineMs":a.original_deadline_ms.to_string(),
                "originalDeadlineDaa":a.original_deadline_daa.to_string()})),
            "selectedReviewer":candidate.map(|c|json!({"candidate":c.id(),"panel":c.panel_id,
                "operator":c.operator_id,"controlGroup":c.control_group,
                "signingKeyId":kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(&c.signing_key)})),
            "acceptedReplayRowPresent":signed}));
    }
    // Only this existing getter proves both accepted native replays and their exact owners.
    let approved = state.verified_minimal_approval(claim)?;
    let approval = approved.as_ref().map(|a|a.receipt());
    let public = state.fast_public_window(claim)?;
    let finality = state.minimal_native_final_receipt(claim)?;
    let fees = state.minimal_review_fee_finalization(offer.id())?;
    let nominal = if approval.is_some() { state.minimal_review_nominal_reward(claim)? } else { None };
    let economics = match (&nominal, &fees) {
        (Some(n), Some(_)) => state.minimal_review_reward_quote(claim, n.reward)?,
        _ => None,
    };
    let award = state.moe3_minimal_review_award(claim)?;
    let confirmation = state.minimal_source_confirmation_observation(claim, MAX_CONFIRMATIONS)?;
    if award.is_some() != confirmation.is_some() { return Err(bad("minimal issuance and retained confirmation disagree")); }
    let expiry = state.qf1_expired_award(claim);
    if expiry.is_some_and(|(r,_,_)|r != reservation_id) { return Err(bad("expired award changes Original reservation")); }
    let reservation = state.bond_budget().and_then(|b|b.claim_row(&reservation_id));
    let own = state.minimal_confirmed_credit(claim)?;
    if own.as_ref().is_some_and(|r|r.receipt().original != claim || r.subject().work_key != set.source.work_key) {
        return Err(bad("certified Work belongs to another Original"));
    }
    let source = &set.source;
    Ok(Some(json!({"claim":claim,"offer":offer_view(state, &offer)?,"lease":lease_view(&lease),
        "ownerWorkAdmissionPending":false,
        "original":{"block":source.original_block,"accepted":point(&source.accepted),"admission":source.original_admission,
            "executionAnchor":original.execution_anchor(),"execSlot":original.exec_slot().to_string(),"reservation":reservation_id,
            "work":source.work_key,"model":source.model,"registration":source.registration_id,"minerOperator":source.miner_operator,
            "executionContract":source.execution_contract,"fourRoots":source.four_roots,"resultCommitment":source.result_commitment,
            "ccu":source.work.ccu.to_string(),"jobMaximumCcu":source.work.job_max.to_string()},
        "candidateSet":{"id":set.id(),"frozenAt":point(&set.frozen_at),"policy":set.policy.id(),"count":set.candidates.len()},
        "reviews":reviews,"dualApproval":approval.map(|r|json!({"id":r.id(),"accepted":point(&r.accepted),
            "allocations":r.allocations,"approvalIds":r.approval_ids,"operators":r.operators,"work":r.work_key,"ccu":r.work.ccu.to_string()})),
        "publicWindow":public.as_ref().map(|w|->io::Result<Value>{Ok(json!({"id":w.id()?,"claim":w.claim,
            "originalBlock":w.original_block,"approval":w.approval,"supply":w.supply,"opened":point(&w.opened),
            "openedMs":w.opened_ms.to_string(),"closedMs":w.closed_ms.to_string(),"clockPolicy":w.clock_policy}))}).transpose()?,
        "court":state.fast_court_window(claim)?,"courtTerminal":state.fast_final_court_terminal(claim)?,
        "payloadPins":state.fast_payload_pins(claim)?,"payloadRelease":state.fast_final_payload_release(claim)?,
        "nativeFinal":finality.as_ref().map(|f|json!({"id":f.id(),"claim":f.claim(),"block":f.block(),
            "subject":f.subject(),"work":f.work(),"acceptedMs":f.accepted_ms().to_string()})),
        "feeFinalization":fees.as_ref().map(|f|json!({"id":f.id(),"offer":f.offer,"lease":f.lease,
            "point":point(&f.point),"cutoffDaa":f.cutoff_daa.to_string(),"paidServiceSompi":f.paid_service_sompi.to_string(),"paymentRoot":f.payment_root})),
        "nominalReward":nominal.as_ref().map(|n|json!({"reservedSompi":n.reserved.to_string(),"rewardSompi":n.reward.to_string(),"unconsumedSompi":n.unconsumed.to_string()})),
        "finalizedEconomics":economics,
        "actualIssuance":award.as_ref().map(|r|json!({"block":r.block,"source":r.source,"work":r.work,"reservation":r.reservation,"quote":r.quote})),
        "retainedSourceConfirmation":confirmation,
        "expiredUnissuedRight":expiry.map(|(r,d,a)|json!({"reservation":r,"expiryDaa":d.to_string(),"returnedRewardSompi":a.to_string(),"createsWorkConsumption":false})),
        "reservation":reservation.map(|r|json!({"open":r.open,"live":r.live,"inWindow":r.in_window,
            "reservedRewardSompi":r.reserved.reward_sompi.to_string(),"consumedRewardSompi":r.consumed.reward_sompi.to_string(),
            "reservedClaims":r.reserved.claims.to_string(),"consumedClaims":r.consumed.claims.to_string(),
            "consumedBlockUnits":r.consumed.block_units.to_string(),"consumedFinalWeight":r.consumed.final_weight.to_string(),
            "consumedRoundRights":r.consumed.round_rights.to_string()})),
        "ownCertification":own.as_ref().map(|proof|{let r=proof.receipt();json!({"original":r.original,
            "originalBlock":proof.original_block(),"acceptedBlock":proof.history_block(),"attempt":r.attempt,"selection":r.selection,
            "certificate":r.certificate,"executionAnchor":r.execution_anchor,"weightLittleEndianHex":faster_hex::hex_string(&r.weight_le)})}),
        "rowLimit":MAX_ROWS,"confirmationLimit":MAX_CONFIRMATIONS})))
}

pub(crate) fn import_epoch(native: &dyn ConsensusApi) -> io::Result<u64> {
    let (status, stable) = native.pruning_import_status().map_err(other)?;
    if !stable || status.active.is_some() || status.utxos_started || status.utxos_imported
        || !native.is_pruning_point_anticone_fully_synced() {
        return Err(pending("resident observation import owner is not stable"));
    }
    Ok(status.epoch)
}
pub(crate) fn check_point(expected: Hash64, actual: Hash64, before_epoch: u64, after_epoch: u64) -> io::Result<()> {
    if actual != expected || before_epoch != after_epoch { return Err(pending("resident observation selected point or import epoch advanced")); }
    Ok(())
}
pub(crate) fn inspect(native: &dyn ConsensusApi, params: &Params, query: Query) -> io::Result<(u64, bool, Value)> {
    if matches!(query, Query::Listing { .. } | Query::Order { .. })
        && (!params.is_paid_devnet() || params.palw_batch_auction.and_then(|p| p.listing).is_none())
    {
        return Err(bad("listing view requires a paid devnet listing profile"));
    }
    if matches!(query, Query::LeaseSource { .. }) && !params.is_paid_devnet() {
        return Err(bad("lease source view requires a genesis-pinned paid devnet"));
    }
    let tip = query.tip();
    let epoch = import_epoch(native)?;
    if matches!(query, Query::LeaseSource { .. }) {
        kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
    }
    check_point(tip, native.get_checked_sink_v1().map_err(other)?, epoch, epoch)?;
    let header = native.get_header(tip).map_err(other)?;
    if header.hash != tip || hash(&header) != tip { return Err(bad("resident observation header differs from actual selected block")); }
    if native.get_block_status(tip) != Some(BlockStatus::StatusUTXOValid) { return Err(pending("resident observation selected block is not natively accepted")); }
    if let Query::Payout(q) = query {
        let answer = payout::observe(native, params, header.daa_score, q)?;
        check_point(tip, native.get_checked_sink_v1().map_err(other)?, epoch, import_epoch(native)?)?;
        return Ok((header.daa_score, true, json!({"kind":query.kind(),"key":q.encode()?,"observation":answer.encode()?})));
    }
    let mut result = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if result.is_some() { return Err(bad("resident observation callback repeated")); }
        let p = state.last_point().ok_or_else(||bad("resident observation native point is missing"))?;
        if (p.block,p.daa_score,p.blue_score) != (tip,header.daa_score,header.blue_score) { return Err(bad("resident observation state/header owner differs")); }
        if let Query::Listing { model, .. } = query {
            let quote = state.selected_listing(params, model).map_err(|_| bad("selected listing is unavailable"))?;
            let found = quote.market["phase"] != "not-listed";
            let value = serde_json::to_value(quote)?;
            if serde_json::to_vec(&value)?.len() > MAX_JSON_BYTES {
                return Err(bad("market aggregate exceeds bounded JSON extent"));
            }
            result = Some((p.daa_score, found, value));
            return Ok(());
        }
        if let Query::Stop { model, cause, deadline, fee, .. } = query {
            use kaspa_consensus_core::palw_tb1::mad2_admission::control::stop_review::Review;
            let review = Review::read(state, params, model, cause, deadline, fee);
            result = Some((p.daa_score, review.is_some(), json!({
                "kind":query.kind(), "selectedBlock":tip, "genesis":params.genesis.hash, "fee":fee,
                "review":review.map(|r| r.view())
            })));
            return Ok(());
        }
        let native_activation = state.gc2_minimal_contract()?;
        let configured_activation = params.isolated_gc2_profile().and_then(kaspa_consensus_core::palw_state_v2::gc2_protocol_profile::MinimalContract::configured);
        if native_activation.as_ref().is_some_and(|a| Some(*a) != configured_activation
            || params.palw_fast_final600 != Some(a.profile) || params.palw_exec_schedule != Some(a.schedule)) {
            return Err(bad("retained minimal activation differs from actual node configuration"));
        }
        let elapsed = state.selected_rate_clock_ms()?;
        let absolute_clock = match (params.palw_exec_schedule,elapsed) {
            (Some(s),Some(e)) => match s.rate_clock {
                NativeRateClockPolicy::SelectedPrefixMonotonicV2 {origin_ms} => Some(origin_ms.checked_add(e).ok_or_else(||bad("native clock overflow"))?),
                _ => return Err(bad("resident cursor has no selected-prefix clock policy")),
            },
            (None,Some(_)) => return Err(bad("resident cursor has no adopted schedule")),
            (_,None) => None,
        };
        let body = match query {
            Query::Payout(_) | Query::Listing { .. } | Query::Stop { .. } => return Err(bad("unexpected query in resident view")),
            Query::Order { order, .. } => {
                let profile = params.palw_batch_auction.filter(|a| p.daa_score >= a.activation_daa)
                    .ok_or_else(||pending("continuous market is not active at the selected point"))?;
                let cursor = elapsed.ok_or_else(||pending("selected market has no authenticated carrier cursor"))?;
                state.continuous_order_snapshot(profile, order, cursor)
                    .map_err(|_|bad("selected continuous order or market clock is inconsistent"))?
            }
            Query::State { .. } => Some(resident_state(state)?),
            Query::LeaseSource { .. } => {
                if native_activation.is_none() || params.palw_fast_final600_at(p.daa_score).and_then(|f| f.review).is_none() {
                    return Err(pending("lease source requires active native Minimal adoption"));
                }
                let source = kaspa_consensus_core::palw_fast_worker_v1::lease_source::read(native, params, state, tip)?;
                let owners = source.owners.each_ref().map(|k| kaspa_consensus_core::mldsa87_primitives::mldsa87_key_id(k));
                Some(json!({
                    "currentRole": epoch_view(&source.epoch),
                    "ownerKeyIds": owners,
                    "profileId": source.profile.id(),
                    "profile": serde_json::to_value(source.profile)?,
                    "source": source.facts,
                    "inclusionClockMs": source.clock.0.to_string(),
                }))
            }
            Query::Cycle { lease,sequence,.. } => cycle(state,lease,sequence)?,
            Query::Claim { claim:id,.. } => claim(state,id)?,
        };
        let found = body.is_some();
        let mut value = json!({"version":1,"kind":query.kind(),"selectedBlock":tip,"selectedDaa":p.daa_score.to_string(),
            "selectedBlue":p.blue_score.to_string(),"nativePostStateRoot":state.state_root(),
            "acceptedTimestampMs":header.timestamp.to_string(),"importEpoch":epoch.to_string(),
            "genesis":params.genesis.hash,"consensusParamsId":params.consensus_params_id(),"consensusScheduleId":params.consensus_schedule_id(),
            "configuredMinimalActivation":configured_activation.map(|a|a.id()).transpose()?,
            "nativeMinimalActivation":native_activation.map(|a|a.id()).transpose()?,
            "rateClockElapsedMs":elapsed.map(|n|n.to_string()),"rateClockAbsoluteMs":absolute_clock.map(|n|n.to_string()),
            "found":found,"state":body,"reason":if found {None}else{Some("subject has no native receipt at this checked selected post-state")},
            "readOnly":true});
        if let Query::Order { order, .. } = query {
            value["orderId"] = json!(order);
            if !found {
                value["reason"] = json!("no visible continuous order at this selected point");
            }
        }
        if serde_json::to_vec(&value)?.len() > MAX_JSON_BYTES { return Err(bad("resident observation exceeds bounded JSON extent")); }
        result = Some((p.daa_score,found,value));
        Ok(())
    })?;
    check_point(tip, native.get_checked_sink_v1().map_err(other)?, epoch, import_epoch(native)?)?;
    if matches!(query, Query::LeaseSource { .. }) {
        kaspa_consensus_core::palw_fast_worker_v1::current(native, tip, epoch)?;
    }
    result.ok_or_else(||pending("resident observation native callback unavailable"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dag_global_offers_bind_the_exact_local_subset() {
        let members = [(h(1), h(10)), (h(2), h(20)), (h(3), h(10))];
        let result = global_offers(h(10), [h(1), h(3)].into_iter(), &members).unwrap();
        assert_eq!(result[1], json!({"id":h(2),"lease":h(20)}));
        assert!(global_offers(h(10), [h(1)].into_iter(), &members).is_err());
        assert!(global_offers(h(10), [h(3), h(1)].into_iter(), &members).is_err());
        assert!(global_offers(h(20), [h(1)].into_iter(), &members).is_err());
        assert!(global_offers(h(30), std::iter::empty(), &members).is_ok());
        assert!(global_offers(h(30), std::iter::empty(), &[(h(1), h(10)); MAX_ROWS + 1]).is_err());
    }

    fn h(n:u64)->Hash64 { Hash64::from_u64_word(n) }
    #[test]
    fn continuous_order_is_exact_and_never_reads_public_state() {
        use kaspa_consensus_core::network::{NetworkId, NetworkType};
        struct NoReads;
        impl ConsensusApi for NoReads {}
        let (tip, order) = (h(1), h(2));
        let key = format!("{tip}/{order}");
        let query = parse(ORDER_VIEW, &key).unwrap();
        assert_eq!(query, Query::Order { tip, order });
        assert_eq!(query.kind(), ORDER_VIEW);
        assert_eq!(query.tip(), tip);
        for bad in [tip.to_string(), format!("{tip}/{}", Hash64::default()), format!("{key}/0"), format!("{key}/")] {
            assert!(parse(ORDER_VIEW, &bad).is_err());
        }
        let public = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        assert_eq!(inspect(&NoReads, &public, query).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn listing_read_requires_only_tip_and_market() {
        let tip = h(1);
        let model = h(2);
        let key = format!("{tip}/{model}");
        let query = parse(LISTING_VIEW, &key).unwrap();
        assert_eq!(query, Query::Listing { tip, model });
        assert_eq!(query.tip(), tip);
        assert_eq!(query.kind(), LISTING_VIEW);
        for bad in [tip.to_string(), format!("{tip}/{}", Hash64::default()), format!("{key}/{}", h(3)), format!("{key}/")] {
            assert!(parse(LISTING_VIEW, &bad).is_err());
        }
    }

    #[test]
    fn stop_review_is_bounded_and_binds_optional_fee_outpoint() {
        let key = format!("{}/{}/{}/42",h(1),h(2),h(3));
        let name = "mad2-model-stop-v1";
        assert_eq!(parse(name,&key).unwrap(),Query::Stop{tip:h(1),model:h(2),cause:h(3),deadline:42,fee:None});
        let tx = h(4);
        assert!(matches!(parse(name,&format!("{key}/{tx}/0")),Ok(Query::Stop{fee:Some(_),..})));
        for suffix in ["/", &format!("/{tx}"), &format!("/{tx}/00"), &format!("/{tx}/4294967296"), &format!("/{tx}/1/x")] {
            assert!(parse(name,&format!("{key}{suffix}")).is_err());
        }
        assert!(parse(name,&key.replace("/42","/042")).is_err());
    }
    #[test]
    fn lease_source_needs_a_pinned_paid_genesis_before_native_reads() {
        use kaspa_consensus_core::network::{NetworkId, NetworkType};
        struct NoReads;
        impl ConsensusApi for NoReads {}
        let tip = h(19);
        let query = parse(LEASE_SOURCE_VIEW, &tip.to_string()).unwrap();
        assert_eq!(query, Query::LeaseSource { tip });
        assert_eq!(query.tip(), tip);
        assert_eq!(query.kind(), LEASE_SOURCE_VIEW);
        assert!(parse(LEASE_SOURCE_VIEW, &format!("{tip}/1")).is_err());
        assert!(parse(LEASE_SOURCE_VIEW, &Hash64::default().to_string()).is_err());
        let public = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        let err = inspect(&NoReads, &public, query).unwrap_err();
        assert!(err.to_string().contains("genesis-pinned paid devnet"));
    }

    #[test]
    fn resident_query_is_exact_bounded_and_namespace_specific() {
        let tip=h(1);let lease=h(2);let claim=h(3);
        assert_eq!(parse("minimal-resident-state-v1",&tip.to_string()).unwrap(),Query::State{tip});
        assert_eq!(parse("minimal-resident-cycle-v1",&format!("{tip}/{lease}/0")).unwrap(),Query::Cycle{tip,lease,sequence:0});
        assert_eq!(parse("minimal-resident-claim-v1",&format!("{tip}/{claim}")).unwrap(),Query::Claim{tip,claim});
        for (view,key) in [
            ("minimal-resident-state-v1",format!("{tip}/{lease}")),
            ("minimal-resident-claim-v1",format!("{tip}/{claim}/0")),
            ("minimal-resident-cycle-v1",format!("{tip}/{lease}/01")),
            ("minimal-resident-cycle-v1",format!("{tip}/{lease}/18446744073709551616")),
            ("minimal-resident-cycle-v1",format!("{tip}/{lease}/-1")),
            ("minimal-resident-state-v1","0".repeat(128)),
            ("minimal-resident-state-v1","f".repeat(1024)),
            ("unknown",tip.to_string())] { assert!(parse(view,&key).is_err(),"{view}: {key}"); }
    }
    #[test]
    fn resident_progress_race_is_retryable_and_not_absent_success() {
        assert!(check_point(h(1),h(1),7,7).is_ok());
        for result in [check_point(h(1),h(2),7,7),check_point(h(1),h(1),7,8)] {
            assert_eq!(result.unwrap_err().kind(),io::ErrorKind::WouldBlock);
        }
    }
    #[test]
    fn resident_observation_refuses_extent_overflow_instead_of_truncating() {
        assert!(bounded(MAX_ROWS,"too many").is_ok());
        assert_eq!(bounded(MAX_ROWS+1,"too many").unwrap_err().kind(),io::ErrorKind::InvalidData);
        assert_eq!(point(&PalwBlockContextV2{block:h(1),daa_score:u64::MAX,blue_score:u64::MAX,subsidy:0})["daa"],u64::MAX.to_string());
    }
}
