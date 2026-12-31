//! Native issuers for independently assigned full G14 and Gate C replays.
//! Only selected Original, immutable signed offer, native candidates, actual
//! TB1 certificates and funded BMR1 lots can construct the approval token.
use super::*;
use crate::{
    api::ConsensusApi,
    config::params::Params,
    palw_canonical_ccu_v1::CanonicalExecutionFactsV1,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_minimal_review_v1::{
        miner::{self, MinimalMinerAdmissionV1},
        *,
    },
    palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1, NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

pub const PREFIX: &[u8] = b"MinimalReview/v2/";
const LEGACY_PREFIX: &[u8] = b"MinimalReview/v1/";
const SNAPSHOT: &[u8] = b"MinimalReview/v2/snapshot/";
const WORK: &[u8] = b"MinimalReview/v2/work/";
const ACTIVE: &[u8] = b"MinimalReview/v2/active/";
const ALLOCATION: &[u8] = b"MinimalReview/v2/allocation/";
const CURRENT: &[u8] = b"MinimalReview/v2/current/";
const REPLAY: &[u8] = b"MinimalReview/v2/replay/";
const APPROVED: &[u8] = b"MinimalReview/v2/approved/";
const TABLE: u8 = super::qf1_terminal_court::TABLE;
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("invalid native minimal review authority");
fn key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}
fn role_key(prefix: &[u8], claim: Hash64, role: ReviewRoleV1) -> Vec<u8> {
    [prefix, claim.as_byte_slice(), &[role.index() as u8]].concat()
}
fn read<T: BorshDeserialize>(route: &PalwKernelRouteStateV1, key: Vec<u8>) -> io::Result<Option<T>> {
    route.aux.get(&(TABLE, key)).map(|raw| borsh::from_slice(raw)).transpose()
}
fn write<T: BorshSerialize>(
    builder: &mut TransitionBuilder<'_>,
    lease: Hash64,
    k: Vec<u8>,
    value: Option<&T>,
) -> Result<(), PalwStateV2Error> {
    let next = value.map(borsh::to_vec).transpose().map_err(|_| INVALID)?;
    let previous = builder.state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, k.clone()))).map(Vec::len);
    let size = |n: Option<usize>| n.map_or(Ok(0i64), |n| i64::try_from(9 + k.len() + n).map_err(|_| INVALID));
    let delta = size(next.as_ref().map(Vec::len))?.checked_sub(size(previous)?).ok_or(INVALID)?;
    if delta > 0 {
        let policy = builder.state.fast_cycle_lease(lease).map_err(|_| INVALID)?.and_then(|l| l.profile.review).ok_or(INVALID)?;
        if !can_retain(&builder.state, lease, &policy, delta as u64).map_err(|_| INVALID)? {
            return Err(INVALID);
        }
    }
    super::fast_cycle::charge_retained_stock(builder, lease, delta)?;
    builder.write_kernel_row(TABLE, k, next)
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct ReviewRecord {
    lease: Hash64,
    offer: Hash64,
    snapshot: Hash64,
    frozen_clock_ms: u64,
    set: MinimalCandidateSetV1,
    facts: CanonicalExecutionFactsV1,
    miner_signed: Vec<u8>,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct AllocationRecord {
    lease: Hash64,
    allocated_ms: u64,
    previous: Option<Hash64>,
    allocation: MinimalAllocationV1,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct ReplayRecord {
    lease: Hash64,
    claim: Hash64,
    role: ReviewRoleV1,
    allocation: Hash64,
    signed: Vec<u8>,
    accepted: PalwBlockContextV2,
    accepted_ms: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct ApprovalRecord {
    lease: Hash64,
    receipt: MinimalProvisionalApprovalV1,
    clock_ms: u64,
}

/// No deserializer or public constructor turns an advertised receipt into this
/// native authority. Its evidence remains after bulk payload collection.
#[derive(Clone, Debug)]
pub struct VerifiedMinimalApprovalV1 {
    receipt: MinimalProvisionalApprovalV1,
}
impl VerifiedMinimalApprovalV1 {
    pub fn receipt(&self) -> &MinimalProvisionalApprovalV1 {
        &self.receipt
    }
    /// An issuer token retained by a caller cannot authorize a different selected
    /// branch after reorg. Re-open the exact native evidence before attribution.
    pub(crate) fn check_selected_state(&self, state: &PalwChainStateV2) -> io::Result<()> {
        let current = state
            .verified_minimal_approval(self.receipt.claim)?
            .ok_or_else(|| invalid("work-fault approval is absent from the current selected state"))?;
        if current.receipt != self.receipt {
            return Err(invalid("work-fault approval belongs to a different native branch"));
        }
        Ok(())
    }
}
#[derive(Clone)]
pub struct VerifiedMinimalUpdateV1 {
    parent: Hash64,
    update: MinimalUpdate,
}
#[derive(Clone)]
enum MinimalUpdate {
    Work(ReviewRecord),
    Replay(ReplayRecord),
    Fault(fault::FaultRecord),
}

fn work_from_route(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<Option<ReviewRecord>> {
    let Some(row): Option<ReviewRecord> = read(route, key(WORK, claim))? else {
        return Ok(None);
    };
    row.set.validate()?;
    if row.set.source.claim != claim
        || [row.lease, row.offer, row.snapshot].contains(&Hash64::default())
        || row.frozen_clock_ms >= row.set.original_deadline_ms
        || row.facts.id() != row.set.source.work.facts
    {
        return Err(invalid("minimal review work row changes native source or facts"));
    }
    Ok(Some(row))
}
impl PalwChainStateV2 {
    fn minimal_work_record(&self, claim: Hash64) -> io::Result<Option<ReviewRecord>> {
        self.kernel_route.as_ref().map(|r| work_from_route(r, claim)).transpose().map(Option::flatten)
    }
    pub(super) fn review_slot_owner(&self, claim: Hash64) -> io::Result<Option<(Hash64, Hash64)>> {
        Ok(self.minimal_work_record(claim)?.map(|row| (row.offer, row.lease)))
    }
    pub fn minimal_review_candidate_set(&self, claim: Hash64) -> io::Result<Option<MinimalCandidateSetV1>> {
        Ok(self.minimal_work_record(claim)?.map(|r| r.set))
    }
    pub fn minimal_review_g14_candidates(&self, claim: Hash64) -> io::Result<Option<Vec<MinimalCandidateV1>>> {
        Ok(self.minimal_review_candidate_set(claim)?.map(|s| s.candidates))
    }
    pub fn minimal_review_frozen_clock(&self, claim: Hash64) -> io::Result<Option<u64>> {
        Ok(self.minimal_work_record(claim)?.map(|r| r.frozen_clock_ms))
    }
    pub fn minimal_review_facts(&self, claim: Hash64) -> io::Result<Option<CanonicalExecutionFactsV1>> {
        Ok(self.minimal_work_record(claim)?.map(|r| r.facts))
    }
    pub fn minimal_review_miner_statement(&self, claim: Hash64) -> io::Result<Option<Vec<u8>>> {
        Ok(self.minimal_work_record(claim)?.map(|r| r.miner_signed))
    }
    pub fn minimal_pending_reviews_after(&self, after: Option<Hash64>, limit: u32) -> io::Result<Vec<MinimalCandidateSetV1>> {
        let Some(route) = &self.kernel_route else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        if limit == 0 {
            return Ok(out);
        }
        let start = after.map_or_else(|| ACTIVE.to_vec(), |id| key(ACTIVE, id));
        for ((table, k), _) in route.aux.range((TABLE, start)..) {
            if *table != TABLE || !k.starts_with(ACTIVE) {
                break;
            }
            let claim = Hash64::from_bytes(k[ACTIVE.len()..].try_into().map_err(|_| invalid("invalid active review key"))?);
            if after.is_some_and(|a| claim <= a) {
                continue;
            }
            let row = self.minimal_work_record(claim)?.ok_or_else(|| invalid("active review lost immutable work"))?;
            if out.len() >= limit.min(row.set.policy.max_active_reviews) as usize {
                break;
            }
            out.push(row.set);
        }
        Ok(out)
    }
    pub fn minimal_review_allocation(&self, claim: Hash64, role: ReviewRoleV1) -> io::Result<Option<MinimalAllocationV1>> {
        Ok(self.minimal_review_allocation_with_clock(claim, role)?.map(|(allocation, _)| allocation))
    }
    /// Read the current seat and its actual start from the same selected
    /// record. A replacement can start later than its nominal position.
    pub fn minimal_review_allocation_with_clock(
        &self,
        claim: Hash64,
        role: ReviewRoleV1,
    ) -> io::Result<Option<(MinimalAllocationV1, u64)>> {
        let Some(route) = &self.kernel_route else {
            return Ok(None);
        };
        let Some(id): Option<Hash64> = read(route, role_key(CURRENT, claim, role))? else {
            return Ok(None);
        };
        let row: AllocationRecord =
            read(route, key(ALLOCATION, id))?.ok_or_else(|| invalid("current review allocation lost history"))?;
        if row.allocation.id() != id || row.allocation.claim != claim || row.allocation.role != role {
            return Err(invalid("current review allocation changes exact role scope"));
        }
        Ok(Some((row.allocation, row.allocated_ms)))
    }
    pub fn minimal_review_allocation_by_id(&self, id: Hash64) -> io::Result<Option<MinimalAllocationV1>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(row): Option<AllocationRecord> = read(route, key(ALLOCATION, id))? else { return Ok(None) };
        if row.allocation.id() != id {
            return Err(invalid("review allocation history key differs"));
        }
        let work = self.minimal_work_record(row.allocation.claim)?.ok_or_else(|| invalid("allocation history lost original"))?;
        validate_allocation(self, &work, &row.allocation)?;
        Ok(Some(row.allocation))
    }
    pub fn minimal_review_signed_approval(&self, claim: Hash64, role: ReviewRoleV1) -> io::Result<Option<Vec<u8>>> {
        let Some(route) = &self.kernel_route else {
            return Ok(None);
        };
        let Some(row): Option<ReplayRecord> = read(route, role_key(REPLAY, claim, role))? else {
            return Ok(None);
        };
        if row.claim != claim || row.role != role {
            return Err(invalid("review approval row changes signer role"));
        }
        Ok(Some(row.signed))
    }
    pub fn verified_minimal_approval(&self, claim: Hash64) -> io::Result<Option<VerifiedMinimalApprovalV1>> {
        let Some(route) = &self.kernel_route else {
            return Ok(None);
        };
        let Some(stored): Option<ApprovalRecord> = read(route, key(APPROVED, claim))? else {
            return Ok(None);
        };
        let row = self.minimal_work_record(claim)?.ok_or_else(|| invalid("minimal approval lost native work"))?;
        validate_work(self, &row)?;
        let checked = self.verify_retained_canonical_job_work(claim, &row.facts)?;
        let allocations = [ReviewRoleV1::G14, ReviewRoleV1::GateC].map(|role| self.minimal_review_allocation(claim, role));
        let [g, c] = allocations;
        let g = g?.ok_or_else(|| invalid("minimal approval lost G14 assignment"))?;
        let c = c?.ok_or_else(|| invalid("minimal approval lost Gate C assignment"))?;
        validate_allocation(self, &row, &g)?;
        validate_allocation(self, &row, &c)?;
        let gs = self.minimal_review_signed_approval(claim, ReviewRoleV1::G14)?.ok_or_else(|| invalid("missing G14 signature"))?;
        let cs =
            self.minimal_review_signed_approval(claim, ReviewRoleV1::GateC)?.ok_or_else(|| invalid("missing Gate C signature"))?;
        for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
            let replay: ReplayRecord =
                read(route, role_key(REPLAY, claim, role))?.ok_or_else(|| invalid("missing accepted replay metadata"))?;
            if replay.accepted.blue_score >= stored.receipt.accepted.blue_score || replay.accepted_ms > stored.clock_ms {
                return Err(invalid("dual approval predates a real accepted replay"));
            }
        }
        let receipt =
            calculate_provisional_approval(&row.set, &[g, c], [&gs, &cs], stored.receipt.accepted, stored.clock_ms, &checked)?;
        if receipt != stored.receipt || stored.lease != row.lease {
            return Err(invalid("saved provisional approval differs from its authenticated evidence"));
        }
        Ok(Some(VerifiedMinimalApprovalV1 { receipt }))
    }
}

/// This structural reader is used only on the already validated selected route.
/// Restoring a route additionally calls validate_restored_state before use.
pub(super) fn approval_from_route(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<Option<MinimalProvisionalApprovalV1>> {
    let Some(row): Option<ApprovalRecord> = read(route, key(APPROVED, claim))? else {
        return Ok(None);
    };
    let work = work_from_route(route, claim)?.ok_or_else(|| invalid("approval lost selected source"))?;
    if row.lease != work.lease
        || row.receipt.claim != claim
        || row.receipt.original_admission != work.set.source.original_admission
        || row.receipt.work != work.set.source.work
        || row.clock_ms >= work.set.original_deadline_ms
    {
        return Err(invalid("approval route changes immutable source"));
    }
    for (i, role) in [ReviewRoleV1::G14, ReviewRoleV1::GateC].into_iter().enumerate() {
        let a: AllocationRecord =
            read(route, key(ALLOCATION, row.receipt.allocations[i]))?.ok_or_else(|| invalid("missing approval allocation"))?;
        let s: ReplayRecord = read(route, role_key(REPLAY, claim, role))?.ok_or_else(|| invalid("missing approval signature"))?;
        let c = work
            .set
            .candidates
            .iter()
            .find(|c| Some(c.panel_id) == a.allocation.selected())
            .ok_or_else(|| invalid("missing approval candidate"))?;
        let signed = verify_approval(&s.signed, &c.signing_key)?;
        if a.allocation.id() != row.receipt.allocations[i]
            || signed.id() != row.receipt.approval_ids[i]
            || signed.role != role
            || signed.allocation != a.allocation.id()
            || !signed.matches_source(&work.set.source)
            || signed.verdict != ReplayVerdictV1::Matches
            || s.accepted.blue_score >= row.receipt.accepted.blue_score
            || s.accepted_ms > row.clock_ms
        {
            return Err(invalid("approval route changes exact signed evidence"));
        }
    }
    Ok(Some(row.receipt))
}

pub(super) mod supply;
pub use supply::NativeSupplyStartV1;
pub(super) use supply::{authenticated_startup_probe, authenticated_supply_from_route, record_probe};
mod failure;
mod fault;
mod final_owner;
pub use failure::{FailedMinimalReviewV1, MinimalFailureKindV1};
pub(super) use failure::{close_failed, failure_from_route, release_role_lots};
mod snapshot;
pub(in crate::palw_state_v2) use snapshot::{candidate_snapshot_row_growth, retain_candidate_snapshot};
pub use snapshot::{derive_candidate_snapshot, verify_candidate_snapshot};
mod admission;
pub use admission::verify_admission;
pub(in crate::palw_state_v2) use admission::{active_load, advance, bind};
mod validation;
pub use validation::retained_bytes;
pub(crate) use validation::scan_row;
pub(super) use validation::{check_delta, finish_delta, restored_pointer_count, validate_restored_state};
use validation::{validate_allocation, validate_work};

crate::palw_native_resource_v1::native_struct!(ReviewRecord;lease,offer,snapshot,frozen_clock_ms,set,facts,miner_signed);
crate::palw_native_resource_v1::wire::wire_struct!(ReviewRecord;Hash64,Hash64,Hash64,u64,MinimalCandidateSetV1,CanonicalExecutionFactsV1,Vec<u8>);
crate::palw_native_resource_v1::native_struct!(AllocationRecord;lease,allocated_ms,previous,allocation);
crate::palw_native_resource_v1::wire::wire_struct!(AllocationRecord;Hash64,u64,Option<Hash64>,MinimalAllocationV1);
crate::palw_native_resource_v1::native_struct!(ReplayRecord;lease,claim,role,allocation,signed,accepted,accepted_ms);
crate::palw_native_resource_v1::wire::wire_struct!(ReplayRecord;Hash64,Hash64,ReviewRoleV1,Hash64,Vec<u8>,PalwBlockContextV2,u64);
crate::palw_native_resource_v1::native_struct!(ApprovalRecord;lease,receipt,clock_ms);
crate::palw_native_resource_v1::wire::wire_struct!(ApprovalRecord;Hash64,MinimalProvisionalApprovalV1,u64);
impl NativeHeapV1 for MinimalUpdate {
    fn native_heap_v1(&self, path: &str) -> NativeCoverageV1 {
        match self {
            Self::Work(r) => r.native_heap_v1(path),
            Self::Replay(r) => r.native_heap_v1(path),
            Self::Fault(r) => r.native_heap_v1(path),
        }
    }
}
crate::palw_native_resource_v1::native_struct!(VerifiedMinimalUpdateV1;parent,update);

/// Preview exact owned frame growth before an automatic transition. A lack of
/// quota defers this Job; it does not invalidate an unrelated accepting block.
fn frame_bytes<T: BorshSerialize>(key: &[u8], value: &T) -> io::Result<u64> {
    u64::try_from(
        9usize
            .checked_add(key.len())
            .and_then(|n| n.checked_add(borsh::object_length(value).ok()?))
            .ok_or_else(|| invalid("minimal review frame size overflow"))?,
    )
    .map_err(|_| invalid("minimal review frame size overflow"))
}
fn can_retain(state: &PalwChainStateV2, lease: Hash64, policy: &MinimalReviewPolicyV1, growth: u64) -> io::Result<bool> {
    let row = state.fast_cycle_lease(lease)?.ok_or_else(|| invalid("review quota lost original lease"))?;
    let total = super::fast_cycle::retained_stock(state, lease)?;
    let owned = retained_bytes(state, lease)?;
    let available = super::fast_cycle::available_retained_stock(state, lease)?;
    let reserved = row.lease.resources.0[5]
        .checked_sub(total)
        .and_then(|n| n.checked_sub(available))
        .ok_or_else(|| invalid("review protected stock differs from exact shared lease headroom"))?;
    Ok(!row.closed()
        && growth <= available
        && owned.checked_add(growth).and_then(|n| n.checked_add(reserved)).is_some_and(|n| n <= policy.max_retained_bytes))
}

/// Exact upper bounds for the two retained Court records. The third value is
/// the existing local-proof byte ceiling, so its already reserved bulk owner
/// can be distinguished from the added native metadata without double charge.
/// Placeholder values are used only for Borsh lengths, never as authorities.
pub fn protected_court_row_sizes() -> io::Result<(u64, u64, u64)> {
    use crate::palw_canonical_ccu_v1::{CanonicalJobSourceV1, WorkAccountingBindingV1};
    use crate::palw_minimal_review_v1::court::{
        IndividualWorkFaultV1, WorkFactsCaseV1, WorkFactsEvidenceV1, WorkFactsFaultKindV1, WorkFactsFaultReceiptV1, WorkFaultActorV1,
    };
    let h = Hash64::default();
    let point = PalwBlockContextV2 { block: h, daa_score: 0, blue_score: 0, subsidy: 0 };
    let source = CanonicalJobSourceV1 {
        network: h,
        profile: h,
        registration_id: h,
        claim: h,
        work_key: h,
        original_block: h,
        execution_contract: h,
        model: h,
        four_roots: [h; 4],
    };
    let accounting = WorkAccountingBindingV1 { model_version: h, meter: h, work_profile: h, facts: h, ccu: 0, job_max: 0 };
    let receipt =
        WorkFactsFaultReceiptV1 { version: VERSION, source, work: accounting, evidence: h, kind: WorkFactsFaultKindV1::TerminalFacts };
    let actor = IndividualWorkFaultV1 {
        version: VERSION,
        claim: h,
        fault: h,
        actor: WorkFaultActorV1::Miner,
        operator: h,
        statement: h,
        allocation: h,
        responsibility_source: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h, 0)),
        liability_lot: 0,
    };
    let fault = fault::FaultRecord {
        lease: h,
        case: WorkFactsCaseV1 {
            version: VERSION,
            claim: h,
            evidence: WorkFactsEvidenceV1::Route { route: 0, first: 0, program: Vec::new(), opening: Vec::new() },
        },
        fault: receipt,
        actors: vec![actor; 3],
        accepted: point,
        clock_ms: 0,
    };
    let proof_bytes = u64::try_from(crate::palw_qf1::hex64_terminal::MAX_READOUT_OPENING_BYTES)
        .map_err(|_| invalid("local proof bound overflow"))?;
    let fault_bytes = frame_bytes(&key(fault::FAULT, h), &fault)?
        .checked_add(proof_bytes)
        .ok_or_else(|| invalid("fault metadata bound overflow"))?;
    let failed = failure::FailedMinimalReviewV1 {
        version: VERSION,
        lease: h,
        claim: h,
        original_block: h,
        offer: h,
        snapshot: h,
        original_admission: Some(h),
        closed: point,
        closed_ms: 0,
        kind: failure::MinimalFailureKindV1::ObjectiveFalseCcu,
        evidence: Some(h),
        pins: super::court6h::PayloadPinsV1::default(),
    };
    Ok((fault_bytes, frame_bytes(&key(failure::FAILED, h), &failed)?, proof_bytes))
}

#[cfg(test)]
pub(super) mod tests;
