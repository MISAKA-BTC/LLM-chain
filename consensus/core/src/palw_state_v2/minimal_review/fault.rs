//! Ordinary objective CCU Court receipt and individually funded recovery.
use super::*;
use crate::palw_minimal_review_v1::court::{self, IndividualWorkFaultV1, WorkFactsCaseV1, WorkFactsFaultReceiptV1, WorkFaultActorV1};
use crate::palw_offence_v1::PalwOffenceKindV1;
pub(super) const FAULT: &[u8] = b"MinimalReview/v2/work-fault/";
#[derive(Clone, Debug, BorshSerialize, BorshDeserialize)]
pub(super) struct FaultRecord {
    pub lease: Hash64,
    pub case: WorkFactsCaseV1,
    pub fault: WorkFactsFaultReceiptV1,
    pub actors: Vec<IndividualWorkFaultV1>,
    pub accepted: PalwBlockContextV2,
    pub clock_ms: u64,
}
pub(super) fn verify(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    payload: &[u8],
) -> io::Result<FaultRecord> {
    let case = WorkFactsCaseV1::decode(payload)?;
    let work = state.minimal_work_record(case.claim)?.ok_or_else(|| invalid("CCU proof has no actual signed Original facts"))?;
    if state.minimal_failed_review(case.claim)?.is_some()
        || state.minimal_work_fault(case.claim)?.is_some()
        || state.fast_final_payload_release(case.claim)?.is_some()
    {
        return Err(invalid("CCU proof duplicates a judgement or follows native release"));
    }
    validate_work(state, &work)?;
    let lease = state.fast_cycle_lease(work.lease)?.ok_or_else(|| invalid("CCU proof lost original service scope"))?;
    let now = super::super::fast_jobs::inclusion_clock(params, native, state, &lease.profile)?.0;
    let allowed = match state.fast_public_window(case.claim)? {
        Some(w) => w.contains(now) || state.fast_court_window(case.claim)?.is_some_and(|w| w.noticed && w.filing_open()),
        None => now < work.set.original_deadline_ms && point.daa_score <= work.set.original_deadline_daa,
    };
    if !allowed {
        return Err(invalid("CCU evidence has no timely original or pending public opportunity"));
    }
    let checked = state.verify_canonical_job_work(params, case.claim, &work.facts)?;
    let proof = court::verify_native_work_facts_fault(state, &checked, &work.facts, &case.evidence)?
        .ok_or_else(|| invalid("CCU disclosure does not prove a contradiction"))?;
    let mut actors = vec![*court::attribute_native_miner_fault(state, &proof)?.receipt()];
    for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
        if let Some(p) = court::attribute_native_replay_fault(state, role, &proof)? {
            actors.push(*p.receipt());
        }
    }
    Ok(FaultRecord { lease: work.lease, case, fault: *proof.receipt(), actors, accepted: point, clock_ms: now })
}
impl PalwChainStateV2 {
    pub fn minimal_work_fault(&self, claim: Hash64) -> io::Result<Option<WorkFactsFaultReceiptV1>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(row): Option<FaultRecord> = read(route, key(FAULT, claim))? else { return Ok(None) };
        if row.case.claim != claim || row.fault.source.claim != claim || row.actors.is_empty() || row.actors.len() > 3 {
            return Err(invalid("objective CCU Court receipt changes exact source"));
        }
        Ok(Some(row.fault))
    }
}
pub(super) fn bind(b: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, row: &FaultRecord) -> Result<(), PalwStateV2Error> {
    if row.accepted != *point || b.state.minimal_work_fault(row.case.claim).map_err(|_| INVALID)?.is_some() {
        return Err(INVALID);
    }
    let work = b.state.minimal_work_record(row.case.claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let checked = b.state.verify_retained_canonical_job_work(row.case.claim, &work.facts).map_err(|_| INVALID)?;
    let proof = court::verify_native_work_facts_fault(&b.state, &checked, &work.facts, &row.case.evidence)
        .map_err(|_| INVALID)?
        .ok_or(INVALID)?;
    if proof.receipt() != &row.fault || row.lease != work.lease {
        return Err(INVALID);
    }
    super::super::fast_cycle::consume_review_court_stock(
        b,
        row.lease,
        work.offer,
        super::super::fast_cycle::ReviewCourtStockKindV1::Fault,
    )?;
    super::super::court6h::reserve_court_turn(b, point, row.case.claim)?;
    for actor in &row.actors {
        let attributed = match actor.actor {
            WorkFaultActorV1::Miner => court::attribute_native_miner_fault(&b.state, &proof).map_err(|_| INVALID)?,
            WorkFaultActorV1::G14 => {
                court::attribute_native_replay_fault(&b.state, ReviewRoleV1::G14, &proof).map_err(|_| INVALID)?.ok_or(INVALID)?
            }
            WorkFaultActorV1::GateC => {
                court::attribute_native_replay_fault(&b.state, ReviewRoleV1::GateC, &proof).map_err(|_| INVALID)?.ok_or(INVALID)?
            }
        };
        if attributed.receipt() != actor {
            return Err(INVALID);
        }
        super::super::bmr1::qf1::collect_minimal_work_fault(b, point, &attributed, row.fault.evidence, point.daa_score)?;
    }
    write(b, row.lease, key(FAULT, row.case.claim), Some(row))?;
    if b.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE, key(supply::SUPPLY_ACTIVE, row.case.claim))) {
        write::<Hash64>(b, row.lease, key(supply::SUPPLY_ACTIVE, row.case.claim), None)?;
    }
    if b.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE, key(ACTIVE, row.case.claim))) {
        write::<Hash64>(b, row.lease, key(ACTIVE, row.case.claim), None)?;
    }
    Ok(())
}

fn check_record(state: &PalwChainStateV2, row: &FaultRecord) -> io::Result<()> {
    let work = state.minimal_work_record(row.case.claim)?.ok_or_else(|| invalid("retained CCU fault lost actual Original"))?;
    validate_work(state, &work)?;
    let checked = state.verify_retained_canonical_job_work(row.case.claim, &work.facts)?;
    let proof = court::verify_native_work_facts_fault(state, &checked, &work.facts, &row.case.evidence)?
        .ok_or_else(|| invalid("saved CCU disclosure is not a contradiction"))?;
    let mut actors = vec![*court::attribute_native_miner_fault(state, &proof)?.receipt()];
    for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
        if let Some(p) = court::attribute_native_replay_fault(state, role, &proof)? {
            actors.push(*p.receipt());
        }
    }
    if row.case.version != VERSION
        || row.accepted.block == Hash64::default()
        || row.lease != work.lease
        || row.fault != *proof.receipt()
        || actors != row.actors
        || row.accepted.blue_score <= work.set.frozen_at.blue_score
        || row.clock_ms < work.frozen_clock_ms
        || state.last_point().is_none_or(|p| row.accepted.blue_score > p.blue_score)
    {
        return Err(invalid("retained CCU judgement changes its original evidence or actors"));
    }
    let original = state.gc2_original_source(row.case.claim)?.ok_or_else(|| invalid("CCU judgement source missing"))?;
    for actor in &actors {
        let offence = super::super::bmr1::qf1::minimal_work_offence_id(actor);
        let receipt = state.qf1_bmr1_recovery(offence).ok_or_else(|| invalid("CCU conviction has no actual collection receipt"))?;
        let used = state.consumed_offence(&offence).ok_or_else(|| invalid("CCU offence lacks once-only native consumption"))?;
        super::super::bmr1::qf1::check_minimal_work_recovery(state, actor, &receipt).map_err(io::Error::other)?;
        if receipt.claim != row.case.claim
            || receipt.decision != row.accepted.block
            || receipt.case != row.fault.id()
            || receipt.evidence_case != row.accepted.block
            || receipt.evidence != row.fault.evidence
            || receipt.funding != actor.responsibility_source
            || receipt.lot != actor.liability_lot
            || receipt.filing_daa != row.accepted.daa_score
            || receipt.principal_debit > receipt.cap
            || receipt.finder_reserve
                != super::super::bmr1::qf1::claim_split(state, row.case.claim)
                    .map_err(io::Error::other)?
                    .reserve(u128::from(receipt.principal_debit)) as u64
            || receipt.initial_burn != receipt.principal_debit - receipt.finder_reserve
            || used.kind != PalwOffenceKindV1::CourtConviction
            || used.accused != actor.responsibility_source.0
            || used.amount != receipt.cap
            || used.collected != receipt.principal_debit
            || used.accepted_daa != row.accepted.daa_score
            || used.execution_root != original.work.execution_anchor
            || used.claim_id != row.case.claim
        {
            return Err(invalid("CCU judgement does not match its individual native principal debit"));
        }
    }
    Ok(())
}
pub(super) fn row_owner(k: &[u8], raw: &[u8]) -> io::Result<Option<Hash64>> {
    Ok(if k.starts_with(FAULT) { Some(borsh::from_slice::<FaultRecord>(raw)?.lease) } else { None })
}
pub(super) fn scan<R: io::Read>(k: &[u8], r: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    k.starts_with(FAULT).then(|| {
        if k.len() == FAULT.len() + 64 { FaultRecord::scan_native_wire_v1(r) } else { Err(invalid("invalid CCU judgement key")) }
    })
}
pub(super) fn validate_row(state: &PalwChainStateV2, k: &[u8], raw: &[u8]) -> io::Result<bool> {
    if !k.starts_with(FAULT) {
        return Ok(false);
    }
    let row: FaultRecord = borsh::from_slice(raw)?;
    if k != key(FAULT, row.case.claim) {
        return Err(invalid("CCU judgement key differs"));
    }
    check_record(state, &row)?;
    Ok(true)
}
pub(super) fn check_new(k: &[u8], raw: &[u8], point: PalwBlockContextV2) -> io::Result<()> {
    if k.starts_with(FAULT) && borsh::from_slice::<FaultRecord>(raw)?.accepted != point {
        return Err(invalid("CCU judgement changes accepting block"));
    }
    Ok(())
}
crate::palw_native_resource_v1::native_struct!(FaultRecord;lease,case,fault,actors,accepted,clock_ms);
crate::palw_native_resource_v1::wire::wire_struct!(FaultRecord;Hash64,WorkFactsCaseV1,WorkFactsFaultReceiptV1,Vec<IndividualWorkFaultV1>,PalwBlockContextV2,u64);

impl PalwChainStateV2 {
    pub(crate) fn minimal_work_fault_reporter_independent(
        &self,
        offence: Hash64,
        claim: Hash64,
        reporter: PalwBondKeyV2,
    ) -> io::Result<Option<bool>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(row): Option<FaultRecord> = read(route, key(FAULT, claim))? else { return Ok(None) };
        if !row.actors.iter().any(|a| super::super::bmr1::qf1::minimal_work_offence_id(a) == offence) {
            return Ok(None);
        }
        let Some(who) = self.bond(&reporter) else { return Ok(Some(false)) };
        let Some(group) = self.minimal_operator_control_group(reporter)? else { return Ok(Some(false)) };
        let work = self.minimal_work_record(claim)?.ok_or_else(|| invalid("CCU reporter lost exact signed work"))?;
        for actor in &row.actors {
            if actor.responsibility_source == reporter || actor.operator == who.operator_id {
                return Ok(Some(false));
            }
            let Some(other) = self.bond(&actor.responsibility_source) else { return Ok(Some(false)) };
            if other.pubkey == who.pubkey
                || other.payout_payload == who.payout_payload
                || self.minimal_operator_control_group(actor.responsibility_source)? == Some(group)
            {
                return Ok(Some(false));
            }
            if let Some(candidate) = work.set.candidates.iter().find(|c| c.operator_id == actor.operator) {
                if who.pubkey.as_slice() == candidate.signing_key || who.payout_payload == candidate.payout_payload {
                    return Ok(Some(false));
                }
            }
        }
        Ok(Some(true))
    }
    /// The exact once-only offences for an already accepted objective proof.
    pub fn minimal_work_fault_decision(&self, claim: Hash64) -> io::Result<Option<PalwBlockContextV2>> {
        if self.minimal_work_fault(claim)?.is_none() {
            return Ok(None);
        }
        let row: FaultRecord = read(self.kernel_route.as_ref().ok_or_else(|| invalid("missing CCU Court route"))?, key(FAULT, claim))?
            .ok_or_else(|| invalid("missing CCU Court acceptance"))?;
        if row.accepted.block == Hash64::default() {
            return Err(invalid("CCU Court has no actual accepting block"));
        }
        Ok(Some(row.accepted))
    }
    pub fn minimal_work_fault_offences(&self, claim: Hash64) -> io::Result<Vec<Hash64>> {
        let Some(route) = &self.kernel_route else { return Ok(Vec::new()) };
        let Some(row): Option<FaultRecord> = read(route, key(FAULT, claim))? else { return Ok(Vec::new()) };
        check_record(self, &row)?;
        Ok(row.actors.iter().map(super::super::bmr1::qf1::minimal_work_offence_id).collect())
    }
}
