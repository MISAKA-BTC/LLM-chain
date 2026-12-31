//! A finite unsuccessful Job is never a six-hour success certificate.
//! Pending disclosures, cases and actual collection obligations still pin it.
use super::*;
use crate::palw_state_v2::court6h::PayloadPinsV1;
pub(super) const FAILED: &[u8] = b"MinimalReview/v2/failed/";
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum MinimalFailureKindV1 {
    UnapprovedDeadline,
    ObjectiveFalseCcu,
    SupplyNotEstablished,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct FailedMinimalReviewV1 {
    pub version: u16,
    pub lease: Hash64,
    pub claim: Hash64,
    pub original_block: Hash64,
    pub offer: Hash64,
    pub snapshot: Hash64,
    pub original_admission: Option<Hash64>,
    pub closed: PalwBlockContextV2,
    pub closed_ms: u64,
    pub kind: MinimalFailureKindV1,
    pub evidence: Option<Hash64>,
    pub pins: PayloadPinsV1,
}
impl FailedMinimalReviewV1 {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/failed-original/v2", self)
    }
}
fn clear(p: PayloadPinsV1) -> bool {
    p.missing_public_window
        && !p.public_window_open
        && !p.timely_followup
        && !p.unresolved_case_or_supply
        && !p.unfinished_split
        && !p.unavailable_evidence
        && !p.fault_collection
}
pub(in crate::palw_state_v2) fn failure_from_route(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
) -> io::Result<Option<FailedMinimalReviewV1>> {
    let Some(row): Option<FailedMinimalReviewV1> = read(route, key(FAILED, claim))? else { return Ok(None) };
    let snapshot: MinimalCandidateSnapshotV1 =
        read(route, key(SNAPSHOT, row.snapshot))?.ok_or_else(|| invalid("failed Job lost immutable snapshot"))?;
    let work = work_from_route(route, claim)?;
    let approval: Option<ApprovalRecord> = read(route, key(APPROVED, claim))?;
    let fault: Option<fault::FaultRecord> = read(route, key(fault::FAULT, claim))?;
    let original =
        super::super::gc2_original_receipt::read_source(route, claim)?.ok_or_else(|| invalid("failed Job lost actual Original"))?;
    if row.version != VERSION
        || row.claim != claim
        || row.original_block != original.original_block
        || row.lease != snapshot.lease
        || snapshot.id() != row.snapshot
        || row.closed.block == Hash64::default()
        || !clear(row.pins)
        || row.original_admission != work.as_ref().map(|w| w.set.source.original_admission)
        || row.closed_ms < snapshot.original_deadline_ms && row.closed.daa_score <= snapshot.original_deadline_daa
        || route.aux.contains_key(&(TABLE, key(supply::READY, claim)))
    {
        return Err(invalid("failed Job changes native source, finite deadline or unresolved obligations"));
    }
    let valid = match row.kind {
        MinimalFailureKindV1::UnapprovedDeadline => approval.is_none() && fault.is_none() && row.evidence.is_none(),
        MinimalFailureKindV1::ObjectiveFalseCcu => fault.as_ref().is_some_and(|f| row.evidence == Some(f.fault.id())),
        MinimalFailureKindV1::SupplyNotEstablished => approval.is_some() && fault.is_none() && row.evidence.is_none(),
    };
    if !valid {
        return Err(invalid("failed Job reason does not match retained native evidence"));
    }
    Ok(Some(row))
}
impl PalwChainStateV2 {
    pub fn minimal_failed_review(&self, claim: Hash64) -> io::Result<Option<FailedMinimalReviewV1>> {
        self.kernel_route.as_ref().map(|r| failure_from_route(r, claim)).transpose().map(Option::flatten)
    }
}

/// Called from the existing bounded Court stock sweep after its authenticated clock.
pub(in crate::palw_state_v2) fn close_failed(
    b: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    claim: Hash64,
    now: u64,
) -> Result<bool, PalwStateV2Error> {
    if b.state.minimal_failed_review(claim).map_err(|_| INVALID)?.is_some() {
        return Ok(true);
    }
    if b.state.fast_public_window(claim).map_err(|_| INVALID)?.is_some() {
        return Ok(false);
    }
    let Some(offer) = b.state.minimal_review_original_offer(claim).map_err(|_| INVALID)? else { return Ok(false) };
    let Some(terms) = offer.offer.review.as_ref() else { return Ok(false) };
    let snapshot = b.state.minimal_review_candidate_snapshot(terms.candidate_snapshot).map_err(|_| INVALID)?.ok_or(INVALID)?;
    if now < terms.original_deadline_ms && point.daa_score <= terms.original_deadline_daa {
        return Ok(false);
    }
    let pins = b.state.fast_payload_pins(claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
    if !clear(pins) {
        return Ok(false);
    }
    let fault = b.state.minimal_work_fault(claim).map_err(|_| INVALID)?;
    let approved = b.state.verified_minimal_approval(claim).map_err(|_| INVALID)?;
    let kind = if fault.is_some() {
        MinimalFailureKindV1::ObjectiveFalseCcu
    } else if approved.is_some() {
        MinimalFailureKindV1::SupplyNotEstablished
    } else {
        MinimalFailureKindV1::UnapprovedDeadline
    };
    let original = b.state.gc2_original_source(claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let work = b.state.minimal_work_record(claim).map_err(|_| INVALID)?;
    let row = FailedMinimalReviewV1 {
        version: VERSION,
        lease: offer.offer.lease,
        claim,
        original_block: original.original_block,
        offer: offer.id(),
        snapshot: snapshot.id(),
        original_admission: work.map(|w| w.set.source.original_admission),
        closed: *point,
        closed_ms: now,
        kind,
        evidence: fault.map(|f| f.id()),
        pins,
    };
    super::super::fast_cycle::consume_review_court_stock(
        b,
        row.lease,
        row.offer,
        super::super::fast_cycle::ReviewCourtStockKindV1::Failure,
    )?;
    write(b, row.lease, key(FAILED, claim), Some(&row))?;
    for prefix in [ACTIVE, supply::SUPPLY_ACTIVE] {
        if b.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE, key(prefix, claim))) {
            write::<Hash64>(b, row.lease, key(prefix, claim), None)?;
        }
    }
    release_role_lots(b, claim)?;
    Ok(true)
}
/// Every actual replacement lot is released separately; a newer seat never
/// inherits the previous person's exposure or collected amount.
pub(in crate::palw_state_v2) fn release_role_lots(b: &mut TransitionBuilder<'_>, claim: Hash64) -> Result<(), PalwStateV2Error> {
    let Some(offer) = b.state.minimal_review_original_offer(claim).map_err(|_| INVALID)? else { return Ok(()) };
    if offer.offer.review.is_none() {
        return Ok(());
    }
    if let Some(work) = b.state.minimal_work_record(claim).map_err(|_| INVALID)? {
        for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
            let mut next = b.state.minimal_review_allocation(claim, role).map_err(|_| INVALID)?.map(|a| a.id());
            let mut visited = 0u32;
            while let Some(id) = next {
                if visited > u32::from(work.set.policy.max_replacements) {
                    return Err(INVALID);
                }
                visited += 1;
                let row: AllocationRecord =
                    read(b.state.kernel_route.as_ref().ok_or(INVALID)?, key(ALLOCATION, id)).map_err(|_| INVALID)?.ok_or(INVALID)?;
                if row.allocation.claim != claim || row.allocation.role != role || row.allocation.id() != id {
                    return Err(INVALID);
                }
                let candidate = work.set.candidates.iter().find(|c| Some(c.panel_id) == row.allocation.selected()).ok_or(INVALID)?;
                super::super::bmr1::minimal_review::release(
                    b,
                    &row.allocation,
                    candidate,
                    work.set.policy.role_liability_sompi[role.index()],
                )?;
                next = row.previous;
            }
        }
    }
    super::super::fast_cycle::release_review_court_stock(b, offer.offer.lease, offer.id())
}

pub(super) fn row_owner(k: &[u8], raw: &[u8]) -> io::Result<Option<Hash64>> {
    Ok(if k.starts_with(FAILED) { Some(borsh::from_slice::<FailedMinimalReviewV1>(raw)?.lease) } else { None })
}
pub(super) fn scan<R: io::Read>(k: &[u8], r: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    k.starts_with(FAILED).then(|| {
        if k.len() == FAILED.len() + 64 {
            FailedMinimalReviewV1::scan_native_wire_v1(r)
        } else {
            Err(invalid("invalid failed Job key"))
        }
    })
}
pub(super) fn validate_row(state: &PalwChainStateV2, k: &[u8], raw: &[u8]) -> io::Result<bool> {
    if !k.starts_with(FAILED) {
        return Ok(false);
    }
    let row: FailedMinimalReviewV1 = borsh::from_slice(raw)?;
    if k != key(FAILED, row.claim) {
        return Err(invalid("failed Job key differs"));
    }
    let expected = state.minimal_failed_review(row.claim)?.ok_or_else(|| invalid("missing native failed Job"))?;
    let offer = state.minimal_review_original_offer(row.claim)?.ok_or_else(|| invalid("failed Job lost original signed Offer"))?;
    let terms = offer.offer.review.as_ref().ok_or_else(|| invalid("legacy Job cannot use minimal failure release"))?;
    if row != expected
        || row.offer != offer.id()
        || row.lease != offer.offer.lease
        || row.snapshot != terms.candidate_snapshot
        || state.last_point().is_none_or(|p| row.closed.blue_score > p.blue_score)
        || state.fast_court_window(row.claim)?.is_none_or(|w| row.closed_ms > w.selected_ms)
        || state.fast_payload_pins(row.claim)?.is_none_or(|p| !clear(p))
    {
        return Err(invalid("failed Job release changes its signed contract or unresolved duties"));
    }
    Ok(true)
}
pub(super) fn check_new(k: &[u8], raw: &[u8], point: PalwBlockContextV2) -> io::Result<()> {
    if k.starts_with(FAILED) && borsh::from_slice::<FailedMinimalReviewV1>(raw)?.closed != point {
        return Err(invalid("failed Job accepting block differs"));
    }
    Ok(())
}
crate::palw_native_resource_v1::native_enum!(MinimalFailureKindV1;UnapprovedDeadline,ObjectiveFalseCcu,SupplyNotEstablished);
impl NativeWireScanV1 for MinimalFailureKindV1 {
    fn scan_native_wire_v1<R: io::Read>(r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        r.step()?;
        if r.byte()? > 2 {
            return Err(invalid("unknown failed Job reason"));
        }
        Ok(Default::default())
    }
}
crate::palw_native_resource_v1::native_struct!(FailedMinimalReviewV1;version,lease,claim,original_block,offer,snapshot,original_admission,closed,closed_ms,kind,evidence,pins);
crate::palw_native_resource_v1::wire::wire_struct!(FailedMinimalReviewV1;u16,Hash64,Hash64,Hash64,Hash64,Hash64,Option<Hash64>,PalwBlockContextV2,u64,MinimalFailureKindV1,Option<Hash64>,PayloadPinsV1);
