//! Compact, immutable CCU and natural-winner observations. The large facts
//! stay in the already retained, Merkle-checked Original body.
use super::*;
use crate::palw_canonical_ccu_v1::{
    CanonicalJobSourceV1, VerifiedCanonicalJobWorkV1, WorkAccountingBindingV1,
    original::{self, VerifiedCanonicalOriginalV1},
};
use crate::palw_state_v2::fast_jobs::JobPhaseV1;
pub(super) const JOB: &[u8] = b"CanonicalCCU/v1/job/";
pub(super) const TIME: &[u8] = b"CanonicalCCU/v1/time/";
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct CanonicalOriginalObservationV1 {
    pub claim: Hash64,
    pub accepted: PalwBlockContextV2,
    /// Authenticated elapsed SCHEDULE milliseconds, never a wall timestamp.
    pub accepted_rate_clock_ms: u64,
    pub lease: Hash64,
    pub offer: Hash64,
    pub target_snapshot: Hash64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct CanonicalJobReceiptV1 {
    version: u16,
    source: CanonicalJobSourceV1,
    work: WorkAccountingBindingV1,
    statement: Hash64,
    model_decision: Hash64,
    observation: CanonicalOriginalObservationV1,
    review: crate::palw_minimal_review_v1::MinimalReviewTermsV1,
}
/// An authenticated historical receipt, not a new full-source meter token.
/// The private marker prevents a public decoder/constructor from issuing it.
#[derive(Clone,Copy,Debug)]
pub struct AcceptedCanonicalJobWorkV1 {
    pub source: CanonicalJobSourceV1,
    pub work: WorkAccountingBindingV1,
    pub statement: Hash64,
    pub model_decision: Hash64,
    pub observation: CanonicalOriginalObservationV1,
    pub review: crate::palw_minimal_review_v1::MinimalReviewTermsV1,
    native: (),
}
fn job_key(claim: Hash64) -> Vec<u8> {
    [JOB, claim.as_byte_slice()].concat()
}
fn time_key(ms: u64, claim: Hash64) -> Vec<u8> {
    [TIME, &ms.to_be_bytes(), claim.as_byte_slice()].concat()
}
fn decode_time(k: &[u8]) -> io::Result<(u64, Hash64)> {
    let s = k.strip_prefix(TIME).filter(|s| s.len() == 72).ok_or_else(|| invalid("malformed CCU observation index"))?;
    Ok((u64::from_be_bytes(s[..8].try_into().unwrap()), Hash64::from_bytes(s[8..].try_into().unwrap())))
}
fn row(state: &PalwChainStateV2, claim: Hash64) -> io::Result<Option<CanonicalJobReceiptV1>> {
    state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, job_key(claim)))).map(|raw| borsh::from_slice(raw)).transpose()
}
fn shape(r: &CanonicalJobReceiptV1) -> io::Result<()> {
    r.source.validate()?;
    r.review.validate()?;
    let o = &r.observation;
    if r.version != VERSION
        || o.claim != r.source.claim
        || o.accepted.block != r.source.original_block
        || [
            r.statement,
            r.model_decision,
            o.lease,
            o.offer,
            o.target_snapshot,
            r.work.model_version,
            r.work.meter,
            r.work.work_profile,
            r.work.facts,
        ]
        .contains(&Hash64::default())
        || r.work.ccu == 0
        || r.work.ccu > r.work.job_max
    {
        return Err(invalid("malformed accepted CCU work receipt"));
    }
    Ok(())
}
/// These links are all compact native receipts. Counting winners never loads
/// a model or source body, nor accepts an independently supplied timestamp.
fn check_compact(state: &PalwChainStateV2, r: &CanonicalJobReceiptV1) -> io::Result<()> {
    let tip = state.last_point().ok_or_else(|| invalid("CCU receipt lacks selected state"))?;
    let now = state.selected_rate_clock_ms()?.ok_or_else(|| invalid("CCU receipt lacks selected clock"))?;
    check_compact_at(state, r, tip, now)
}
fn check_compact_at(state: &PalwChainStateV2, r: &CanonicalJobReceiptV1, tip: &PalwBlockContextV2, now: u64) -> io::Result<()> {
    shape(r)?;
    let o = &r.observation;
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("CCU receipt lacks native route"))?;
    let source = state.gc2_original_source(o.claim)?.ok_or_else(|| invalid("CCU receipt lost actual Original"))?;
    let (terms, registration) =
        state.fast_final_cycle_terms(o.claim)?.ok_or_else(|| invalid("CCU receipt lost signed cycle contract"))?;
    let offer = state.fast_cycle_offer(o.offer)?.ok_or_else(|| invalid("CCU receipt lost funded offer"))?;
    let economics = offer.offer.job.economics.ok_or_else(|| invalid("CCU receipt lost frozen economics"))?;
    economics.validate().map_err(invalid)?;
    let target = state
        .natural_target_snapshot(o.target_snapshot)?
        .ok_or_else(|| invalid("CCU observation lost its pre-EXEC native target snapshot"))?;
    if target.profile != r.source.profile
        || target.target != economics.global_target
        || target.accepted.blue_score > offer.accepted.blue_score
        || target.accepted.daa_score > offer.accepted.daa_score
    {
        return Err(invalid("CCU observation target authority differs from the funded offer"));
    }
    let miner=state.accepted_operator_declaration(r.review.miner_declaration)?
        .ok_or_else(||invalid("CCU receipt lost accepted Miner declaration"))?;
    let declaration=&miner.receipt().declaration;
    let lease=state.fast_cycle_lease(o.lease)?.ok_or_else(||invalid("CCU receipt lost native lease"))?;
    let accepted_ms=lease.profile.origin_ms.checked_add(o.accepted_rate_clock_ms)
        .ok_or_else(||invalid("CCU receipt clock overflow"))?;
    if declaration.profile!=r.source.profile || declaration.network!=r.source.network
        || declaration.lease!=o.lease || declaration.model!=r.source.model
        || declaration.model_admission!=r.model_decision
        || declaration.operational_key!=offer.offer.job.owner
        || miner.receipt().accepted.blue_score>=offer.accepted.blue_score
        || !declaration.covers(crate::palw_minimal_operator_v1::MINER,o.accepted.daa_score,accepted_ms,
            r.review.deadline_daa,r.review.deadline_ms) {
        return Err(invalid("CCU receipt changes the prior Miner identity or signed original horizon"));
    }
    let clock_index: Option<Hash64> =
        route.aux.get(&(TABLE, time_key(o.accepted_rate_clock_ms, o.claim))).map(|raw| borsh::from_slice(raw)).transpose()?;
    if o.accepted.blue_score > tip.blue_score
        || o.accepted.daa_score > tip.daa_score
        || o.accepted_rate_clock_ms > now
        || (o.accepted.block == tip.block && (o.accepted != *tip || o.accepted_rate_clock_ms != now))
        || o.accepted.daa_score < source.open_daa
        || o.accepted.daa_score >= source.deadline
        || clock_index != Some(o.claim)
        || source.original_block != o.accepted.block
        || source.subject.original_id != o.claim
        || source.subject.work_key != r.source.work_key
        || source.subject.roots != r.source.four_roots
        || source.work.registration_id != r.source.registration_id
        || source.work.original_contract != r.source.execution_contract
        || source.work.network_id != r.source.network
        || terms.profile != r.source.profile
        || registration != r.source.registration_id
        || offer.offer.lease != o.lease
        || offer.offer.profile != r.source.profile
        || offer.offer.network != r.source.network
        || offer.offer.job.class_id != r.source.model
        || offer.offer.job.accepted_model != r.model_decision
        || offer.offer.job.review != Some(r.review)
        || offer.offer.job.model_root != source.work.model_artifact
        || economics.target_snapshot != o.target_snapshot
        || economics.target33() != source.work.ticket_target
        || economics.w_job_max != r.work.job_max
        || economics.model_work_profile != r.work.work_profile
        || economics.meter != r.work.meter
        || !matches!(offer.phase, JobPhaseV1::ExecBound{close,slot,reservation}
            if close == source.work.execution_anchor && slot == source.work.exec_slot && reservation == source.reservation)
    {
        return Err(invalid("CCU receipt or observation differs from selected native authority"));
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn retain_job_work(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    verified: &Option<VerifiedCanonicalOriginalV1>,
) -> Result<(), PalwStateV2Error> {
    let Some(v) = verified else { return Ok(()) };
    let carrier = builder.extras.exec_carrier.as_ref().and_then(|r| r.as_ref().ok()).ok_or(INVALID)?;
    if carrier.block() != point.block || v.work.source().original_block != point.block {
        return Err(INVALID);
    }
    let offer = builder.state.fast_cycle_offer(v.offer).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let economics = offer.offer.job.economics.ok_or(INVALID)?;
    let source = builder.state.gc2_original_source(v.work.source().claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
    if source.original_block != point.block
        || source.subject.original_id != v.work.source().claim
        || source.subject.work_key != v.work.source().work_key
        || source.subject.roots != v.work.source().four_roots
    {
        return Err(INVALID);
    }
    let observation = CanonicalOriginalObservationV1 {
        claim: v.work.source().claim,
        accepted: *point,
        accepted_rate_clock_ms: carrier.inclusion_window().rate_clock_ms,
        lease: offer.offer.lease,
        offer: v.offer,
        target_snapshot: economics.target_snapshot,
    };
    let receipt = CanonicalJobReceiptV1 {
        version: VERSION,
        source: *v.work.source(),
        work: v.work.binding(),
        statement: v.signed.statement.signing_id(),
        model_decision: v.model_decision,
        observation,
        review: v.signed.statement.review,
    };
    shape(&receipt).map_err(|_| INVALID)?;
    let route = builder.state.kernel_route.as_ref().ok_or(INVALID)?;
    let k = job_key(observation.claim);
    let t = time_key(observation.accepted_rate_clock_ms, observation.claim);
    if route.aux.contains_key(&(TABLE, k.clone())) || route.aux.contains_key(&(TABLE, t.clone())) {
        return Err(INVALID);
    }
    let start = builder.entries.len();
    builder.write_kernel_row_encoded_v1(TABLE, &k, Some(&receipt))?;
    builder.write_kernel_row_encoded_v1(TABLE, &t, Some(&observation.claim))?;
    super::super::fast_cycle::charge_retained_rows(builder, observation.lease, start)
}

fn full_work(state: &PalwChainStateV2, r: &CanonicalJobReceiptV1) -> io::Result<VerifiedCanonicalJobWorkV1> {
    check_compact(state, r)?;
    let source = state.gc2_original_source(r.source.claim)?.ok_or_else(|| invalid("missing native CCU Original"))?;
    let original = state
        .qf1_retained_source_body(source.original_block)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "CCU Original body no longer retained"))?;
    let close = state
        .qf1_retained_source_body(source.work.execution_anchor)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "CCU EXEC body no longer retained"))?;
    let receipt = state.tb1_exec_close_receipt(source.work.execution_anchor).ok_or_else(|| {
        io::Error::new(io::ErrorKind::Unsupported, "CCU source requires its actual versioned native EXEC close reader")
    })?;
    let (_, registration, _) =
        crate::palw_tb1::exec_close_carrier::ExecCloseCarrier::read_accepted_registration(&close, &receipt, source.work.exec_slot)
            .map_err(|_| invalid("CCU EXEC source differs from the actual accepted registration"))?;
    let (decoder, _) =
        crate::palw_qf1::hex64_input::certified_decoder(&close, source.work.model_descriptor, &registration).map_err(invalid)?;
    let checked = original::recheck(state, &registration, r.source.claim, &original, &decoder)?
        .ok_or_else(|| invalid("legacy Original cannot restore a CCU receipt"))?;
    if checked.work.source() != &r.source
        || checked.work.binding() != r.work
        || checked.signed.statement.signing_id() != r.statement
        || checked.model_decision != r.model_decision
        || checked.offer != r.observation.offer
        || checked.signed.statement.review != r.review
        || checked.signed.statement.work != r.work
    {
        return Err(invalid("CCU receipt differs from recomputed signed Original facts"));
    }
    Ok(checked.work)
}
impl PalwChainStateV2 {
    /// Survives legitimate heavy-body GC. It rechecks immutable native
    /// sources, offer, target, declaration and indices, and grants no fresh
    /// canonical meter authority from a digest.
    pub fn canonical_accepted_job_work(&self, claim: Hash64) -> io::Result<Option<AcceptedCanonicalJobWorkV1>> {
        row(self, claim)?.map(|r| {
            check_compact(self, &r)?;
            Ok(AcceptedCanonicalJobWorkV1 {
                source:r.source,work:r.work,statement:r.statement,model_decision:r.model_decision,
                observation:r.observation,review:r.review,native:(),
            })
        }).transpose()
    }
    /// Full source/body/model/facts authentication. This sealed token is only
    /// available while the actual Court source is retained.
    pub fn verified_canonical_job_work(&self, claim: Hash64) -> io::Result<Option<VerifiedCanonicalJobWorkV1>> {
        row(self, claim)?.map(|r| full_work(self, &r)).transpose()
    }
    pub fn canonical_original_observation(&self, claim: Hash64) -> io::Result<Option<CanonicalOriginalObservationV1>> {
        row(self, claim)?
            .map(|r| {
                check_compact(self, &r)?;
                Ok(r.observation)
            })
            .transpose()
    }
    /// Half-open elapsed-clock interval. The flag means additional valid rows
    /// exist; callers proving a complete window must reject that result.
    pub fn canonical_originals_between(
        &self,
        start_ms: u64,
        end_ms: u64,
        max: u32,
    ) -> io::Result<(Vec<CanonicalOriginalObservationV1>, bool)> {
        if start_ms >= end_ms || max == 0 {
            return Err(invalid("invalid bounded CCU observation query"));
        }
        let Some(route) = &self.kernel_route else { return Ok((Vec::new(), false)) };
        let mut result = Vec::new();
        for ((_, k), raw) in
            route.aux.range((TABLE, time_key(start_ms, Hash64::default()))..(TABLE, time_key(end_ms, Hash64::default())))
        {
            let (ms, claim) = decode_time(k)?;
            let indexed: Hash64 = borsh::from_slice(raw)?;
            if indexed != claim {
                return Err(invalid("CCU observation index changes claim"));
            }
            let r = row(self, claim)?.ok_or_else(|| invalid("orphan CCU observation index"))?;
            check_compact(self, &r)?;
            if r.observation.accepted_rate_clock_ms != ms {
                return Err(invalid("CCU observation index changes accepted clock"));
            }
            if result.len() == usize::try_from(max).map_err(|_| invalid("CCU observation limit exceeds host"))? {
                return Ok((result, true));
            }
            result.try_reserve(1).map_err(io::Error::other)?;
            result.push(r.observation);
        }
        Ok((result, false))
    }
}

pub(super) fn check_delta(delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    let new_row = |k: &[u8]| {
        delta.entries.iter().find_map(|e| match e {
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: None, new: Some(raw) } if key == k => Some(raw.as_slice()),
            _ => None,
        })
    };
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if !k.starts_with(JOB) && !k.starts_with(TIME) {
            continue;
        }
        if old.is_some() {
            return Err(INVALID);
        }
        let raw = new.as_ref().ok_or(INVALID)?;
        if let Some(suffix) = k.strip_prefix(JOB) {
            let r: CanonicalJobReceiptV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            shape(&r).map_err(|_| INVALID)?;
            if suffix != r.source.claim.as_byte_slice() || r.observation.accepted != delta.point {
                return Err(INVALID);
            }
            let clock_raw = delta
                .entries
                .iter()
                .find_map(|e| match e {
                    PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, new: Some(raw), .. }
                        if key.as_slice() == super::super::exec_carrier::CURSOR =>
                    {
                        Some(raw.as_slice())
                    }
                    _ => None,
                })
                .ok_or(INVALID)?;
            if super::super::exec_carrier::cursor_clock_for_block(clock_raw, delta.point.block).map_err(|_| INVALID)?
                != Some(r.observation.accepted_rate_clock_ms)
            {
                return Err(INVALID);
            }
            let original_key = super::super::qf1_terminal_court::key(b'R', &r.source.claim.as_bytes());
            let original: (Hash64, u64) = borsh::from_slice(new_row(&original_key).ok_or(INVALID)?).map_err(|_| INVALID)?;
            let source_key = [super::super::gc2_original_receipt::SOURCE_PREFIX, r.source.claim.as_byte_slice()].concat();
            let source: super::super::gc2_original_receipt::OriginalSource =
                borsh::from_slice(new_row(&source_key).ok_or(INVALID)?).map_err(|_| INVALID)?;
            let index: Hash64 =
                borsh::from_slice(new_row(&time_key(r.observation.accepted_rate_clock_ms, r.source.claim)).ok_or(INVALID)?)
                    .map_err(|_| INVALID)?;
            if original.0 != delta.point.block
                || source.original_block != delta.point.block
                || source.subject.original_id != r.source.claim
                || source.subject.work_key != r.source.work_key
                || source.subject.roots != r.source.four_roots
                || index != r.source.claim
            {
                return Err(INVALID);
            }
        } else {
            let (ms, claim) = decode_time(k).map_err(|_| INVALID)?;
            let index: Hash64 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            let r: CanonicalJobReceiptV1 = borsh::from_slice(new_row(&job_key(claim)).ok_or(INVALID)?).map_err(|_| INVALID)?;
            if index != claim || r.source.claim != claim || r.observation.accepted_rate_clock_ms != ms {
                return Err(INVALID);
            }
        }
    }
    Ok(())
}
pub(super) fn finish_delta(state: &PalwChainStateV2, delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, .. } = entry else { continue };
        if let Some(s) = k.strip_prefix(JOB) {
            let claim = Hash64::from_bytes(s.try_into().map_err(|_| INVALID)?);
            if let Some(r) = row(state, claim).map_err(|_| INVALID)? {
                check_compact(state, &r).map_err(|_| INVALID)?;
                // At its original accepting delta all source material must exist.
                full_work(state, &r).map_err(|_| INVALID)?;
            }
        } else if k.starts_with(TIME) {
            let (ms, claim) = decode_time(k).map_err(|_| INVALID)?;
            let has_index = state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, k.clone())));
            let job = row(state, claim).map_err(|_| INVALID)?;
            if has_index != job.is_some() || job.is_some_and(|r| r.observation.accepted_rate_clock_ms != ms) {
                return Err(INVALID);
            }
        }
    }
    Ok(())
}
pub(super) fn validate_restored_state(state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    for ((table, k), raw) in route.aux.range((TABLE, JOB.to_vec())..) {
        if *table != TABLE || !k.starts_with(JOB) {
            break;
        }
        let claim = Hash64::from_bytes(k[JOB.len()..].try_into().map_err(|_| INVALID)?);
        let r: CanonicalJobReceiptV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
        if r.source.claim != claim {
            return Err(INVALID);
        }
        check_compact(state, &r).map_err(|_| INVALID)?;
        let source = state.gc2_original_source(claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
        let retained = state.qf1_has_source_body(source.original_block) && state.qf1_has_source_body(source.work.execution_anchor);
        if retained {
            full_work(state, &r).map_err(|_| INVALID)?;
        } else if state.fast_final_payload_release(claim).map_err(|_| INVALID)?.is_none() {
            return Err(INVALID);
        }
    }
    for ((table, k), raw) in route.aux.range((TABLE, TIME.to_vec())..) {
        if *table != TABLE || !k.starts_with(TIME) {
            break;
        }
        let (ms, claim) = decode_time(k).map_err(|_| INVALID)?;
        let r = row(state, claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
        if r.observation.accepted_rate_clock_ms != ms || borsh::from_slice::<Hash64>(raw).map_err(|_| INVALID)? != claim {
            return Err(INVALID);
        }
    }
    // Completeness runs in the opposite direction too: removing a job and its
    // index cannot make an authenticated winning Original disappear.
    let prefix = super::super::gc2_original_receipt::SOURCE_PREFIX;
    for ((table, k), _) in route.aux.range((TABLE, prefix.to_vec())..) {
        if *table != TABLE || !k.starts_with(prefix) {
            break;
        }
        let claim = Hash64::from_bytes(k[prefix.len()..].try_into().map_err(|_| INVALID)?);
        if let Some((terms,_))=state.fast_final_cycle_terms(claim).map_err(|_| INVALID)? {
            let offer=state.fast_cycle_offer_for_terms(&terms).map_err(|_|INVALID)?.ok_or(INVALID)?;
            if offer.offer.job.economics.is_some() && row(state,claim).map_err(|_|INVALID)?.is_none(){return Err(INVALID);}
        }
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn retained_job_bytes(state: &PalwChainStateV2, lease: Hash64) -> io::Result<u64> {
    let Some(route) = &state.kernel_route else { return Ok(0) };
    let mut sum = 0u64;
    let size = |k: &[u8], raw: &[u8]| {
        u64::try_from(k.len())
            .ok()
            .and_then(|n| n.checked_add(u64::try_from(raw.len()).ok()?))
            .and_then(|n| n.checked_add(9))
            .ok_or_else(|| invalid("CCU retained stock overflows"))
    };
    for ((table, k), raw) in route.aux.range((TABLE, JOB.to_vec())..) {
        if *table != TABLE || !k.starts_with(JOB) {
            break;
        }
        let r: CanonicalJobReceiptV1 = borsh::from_slice(raw)?;
        shape(&r)?;
        if *k != job_key(r.source.claim) {
            return Err(invalid("CCU receipt key differs"));
        }
        if r.observation.lease != lease {
            continue;
        }
        let t = time_key(r.observation.accepted_rate_clock_ms, r.source.claim);
        let index = route.aux.get(&(TABLE, t.clone())).ok_or_else(|| invalid("missing CCU observation stock"))?;
        if borsh::from_slice::<Hash64>(index)? != r.source.claim {
            return Err(invalid("CCU stock index differs"));
        }
        sum = sum
            .checked_add(size(k, raw)?)
            .and_then(|n| n.checked_add(size(&t, index).ok()?))
            .ok_or_else(|| invalid("CCU retained stock overflows"))?;
    }
    Ok(sum)
}
pub(super) fn scan<R: io::Read>(k: &[u8], frame: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    if let Some(s) = k.strip_prefix(JOB) {
        return Some(if s.len() == 64 { CanonicalJobReceiptV1::scan_native_wire_v1(frame) } else { Err(invalid("bad CCU job key")) });
    }
    if k.starts_with(TIME) {
        return Some(decode_time(k).and_then(|_| Hash64::scan_native_wire_v1(frame)));
    }
    None
}
crate::palw_native_resource_v1::native_struct!(CanonicalOriginalObservationV1;claim,accepted,accepted_rate_clock_ms,lease,offer,target_snapshot);
crate::palw_native_resource_v1::wire::wire_struct!(CanonicalOriginalObservationV1;Hash64,PalwBlockContextV2,u64,Hash64,Hash64,Hash64);
crate::palw_native_resource_v1::native_struct!(CanonicalJobReceiptV1;version,source,work,statement,model_decision,observation,review);
crate::palw_native_resource_v1::wire::wire_struct!(CanonicalJobReceiptV1;u16,CanonicalJobSourceV1,WorkAccountingBindingV1,Hash64,Hash64,CanonicalOriginalObservationV1,crate::palw_minimal_review_v1::MinimalReviewTermsV1);

pub(in crate::palw_state_v2) fn observation_in_block(
    builder: &TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    claim: Hash64,
) -> io::Result<Option<CanonicalOriginalObservationV1>> {
    let Some(r) = row(&builder.state, claim)? else { return Ok(None) };
    let carrier = builder
        .extras
        .exec_carrier
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .ok_or_else(|| invalid("Original observation lacks its verified accepting carrier"))?;
    let clock = carrier.inclusion_window().rate_clock_ms;
    if carrier.block() != point.block || r.observation.accepted != *point || r.observation.accepted_rate_clock_ms != clock {
        return Err(invalid("Original observation belongs to another accepting block or clock"));
    }
    check_compact_at(&builder.state, &r, point, clock)?;
    Ok(Some(r.observation))
}
