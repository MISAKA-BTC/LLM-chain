//! RFC-0010 §11.2. Native checks for an explicitly versioned, RequiresR
//! Open only. No codec or signature domain is allocated here. In particular
//! r1 Join alone cannot populate the authenticated predecessor and catalogue.
//! The native fold supplies bounded projections of its selected prefix; none
//! of the types below are wire inputs, persisted flags or spend authorities.

pub(super) mod catalogue;
use super::super::positive_assignment::CheckedInitialFundingRelayV2;
use super::*;
use crate::palw_positive_assignment_funds_v2::{
    AssignmentFeeScheduleV2, assignment_tx_precedes_v2, check_join_owner_v2, qualify_assignment_prover_funding_output_v2,
    relay_origin_precedes_v2,
};
use crate::palw_positive_assignment_material_v2::{AssignmentFixedCatalogueV2 as Fixed, AssignmentJoinInventoryV2};
use misaka_palw_positive_contract::{
    ContractError,
    assignment::{
        AssignmentRoleV2,
        funding_relay::{FundingRelayTermsV2, RelayFundingPurposeV2, RelayTargetV2},
        funding_relay_rows::{FundingRelayAuthorizationRowV2, FundingRelayBindingV2, FundingRelayCustodyRowV2},
        role_actions::AssignmentProverJoinV2,
        rows::{AssignmentProverFundingRow, AssignmentRoleAuthorizationV2, AssignmentRoleRow, AssignmentRow, AssignmentStatusV2},
    },
    identity::{PUBKEY_BYTES, SIGNATURE_BYTES},
    messages::ClaimStatus,
    rows::AcceptedOrigin,
};

/// Shared with the r1 refusal path. An active Case is necessary but can
/// never supply a missing signature, extension or funding registration.
pub(in crate::palw_state_v2) fn case_accepts(status: ClaimStatus, daa: u64, deadline: u64) -> bool {
    matches!(status, ClaimStatus::ResultCommitted | ClaimStatus::Pending) && daa < deadline
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) struct Work {
    pub attempts: u32,
    pub build: u64,
    pub submitted: u64,
    pub retained: u64,
}
impl Work {
    fn fits(self, cap: Self) -> bool {
        self.attempts <= cap.attempts && self.build <= cap.build && self.submitted <= cap.submitted && self.retained <= cap.retained
    }
    fn remaining(self, used: Self) -> Option<Self> {
        Some(Self {
            attempts: self.attempts.checked_sub(used.attempts)?,
            build: self.build.checked_sub(used.build)?,
            submitted: self.submitted.checked_sub(used.submitted)?,
            retained: self.retained.checked_sub(used.retained)?,
        })
    }
    fn check(self, spent: Self, held: Self, personal: Self, required: Self) -> Option<()> {
        let left = self.remaining(spent)?.remaining(held)?;
        (required.attempts > 0 && required.fits(personal) && personal.fits(left)).then_some(())
    }
}

/// Live F admission and the later signed predecessor check must start
/// from the same selected position. In particular a replacement cannot
/// reset any dimension of the Case budget, even before its first attempt.
pub(in crate::palw_state_v2) struct SelectedWork {
    cap: Work,
    used: Work,
    personal: Work,
}

// The same immutable ceilings apply at F and when opening a later snapshot.
// Only a Join signed after BindResult has the Case's narrower ceiling. Its
// present usage and terminal status are not the usage or status before F.
fn contract_work(
    row: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    join: &AssignmentProverJoinV2,
    max_attempts: u32,
    case: Option<&misaka_palw_positive_contract::rows::CaseRow>,
) -> Result<(Work, Work), ContractError> {
    let prover = row.prover_consent;
    let source = row.source_consent.budget;
    let mut deadline = prover.build_before_daa.min(row.source_consent.service_before_daa);
    let mut cap = Work {
        attempts: prover.max_attempts.min(source.witness_attempts).min(max_attempts),
        build: prover.max_build_work.min(source.additional_work),
        submitted: prover.max_submitted_bytes.min(source.transmitted_bytes),
        retained: prover.max_retained_bytes.min(source.retained_bytes),
    };
    match (join.case, case) {
        (None, None) => {}
        (Some((case, result)), Some(c))
            if row.status == (AssignmentStatusV2::Consumed { case, result })
                && c.case == case
                && c.service.case == case
                && c.result == result =>
        {
            let b = c.service.budget;
            deadline = deadline.min(c.service.deadline);
            cap.attempts = cap.attempts.min(b.witness_attempts);
            cap.build = cap.build.min(b.additional_work);
            cap.submitted = cap.submitted.min(b.transmitted_bytes);
            cap.retained = cap.retained.min(b.retained_bytes);
        }
        _ => return Err(ContractError::Identity),
    }
    let personal = Work {
        attempts: join.max_attempts,
        build: join.max_build_work,
        submitted: join.max_submitted_bytes,
        retained: join.max_retained_bytes,
    };
    if join.service_before_daa > deadline || !personal.fits(cap) {
        return Err(ContractError::Budget);
    }
    Ok((cap, personal))
}

// The original Positive policy is checked against the actual archived
// prefix during native replay. Structural restore has only the signed caps.
pub(crate) fn check_retained_join_work_v2(
    row: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    join: &AssignmentProverJoinV2,
    case: Option<&misaka_palw_positive_contract::rows::CaseRow>,
) -> Result<(), ContractError> {
    contract_work(row, join, row.prover_consent.max_attempts, case).map(|_| ())
}

// The signed frames and responses are already in AggregateUsage. Record
// bodies are additional transport even when an attempt did not succeed.
// Reopen the selected commitment without consulting a later Case tip.
fn submitted_at_join(
    case: &misaka_palw_positive_contract::rows::CaseRow,
    frames: u64,
    read: impl FnOnce(NativeRowKey) -> Result<NativeRowBody, PalwStateV2Error>,
) -> Result<u64, PalwStateV2Error> {
    let attempts = u64::from(case.usage.witness_attempts);
    if attempts == 0 {
        return (frames == 0).then_some(0).ok_or_else(bad);
    }
    let NativeRowBody::Result(original) = read(NativeRowKey::Result(case.result))? else { return Err(bad()) };
    if original.result.id() != case.result || original.result.case_id() != case.case {
        return Err(bad());
    }
    misaka_palw_positive_contract::record::wire_size(original.result.decode)
        .map_err(refused)?
        .checked_mul(attempts)
        .and_then(|bytes| bytes.checked_add(frames))
        .ok_or_else(|| refused(ContractError::Budget))
}

pub(in crate::palw_state_v2) fn selected_work(
    row: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    join: &AssignmentProverJoinV2,
    max_attempts: u32,
    case: Option<&misaka_palw_positive_contract::rows::CaseRow>,
    at: AcceptedOrigin,
    read: impl FnOnce(NativeRowKey) -> Result<NativeRowBody, PalwStateV2Error>,
) -> Result<SelectedWork, PalwStateV2Error> {
    let prior = |event| assignment_tx_precedes_v2(event, at);
    if !prior(row.last_event) {
        return Err(refused(ContractError::Identity));
    }
    let now = at.accepted_daa;
    let (mut cap, personal) = contract_work(row, join, max_attempts, case).map_err(refused)?;
    let used = match (row.status, case) {
        (AssignmentStatusV2::Open, None) if now < row.bundle.terms.result_before_daa => Work::default(),
        (AssignmentStatusV2::Consumed { .. }, Some(c)) if prior(c.last_event) && case_accepts(c.status, now, c.service.deadline) => {
            c.usage.validate(&c.service.budget).map_err(refused)?;
            let (frames, limit) = crate::palw_positive_assignment_funds_v2::assignment_submission_window_v2(row, c)
                .ok_or_else(|| refused(ContractError::Budget))?;
            cap.submitted = limit;
            Work {
                attempts: c.usage.witness_attempts,
                build: c.usage.additional_work,
                submitted: submitted_at_join(c, frames, read)?,
                retained: c.usage.retained_bytes,
            }
        }
        _ => return Err(refused(ContractError::Identity)),
    };
    if now >= join.admission_before_daa || !personal.fits(cap.remaining(used).ok_or_else(|| refused(ContractError::Budget))?) {
        return Err(refused(ContractError::Budget));
    }
    Ok(SelectedWork { cap, used, personal })
}

/// Authenticated start and optional final failure for a single unit. An
/// absent failure covers both ongoing and completed work. A missing
/// history must not be projected as an empty slice by the native reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Started {
    pub unit: Digest,
    pub start: AcceptedMaterial,
    pub owner: AcceptedMaterial,
    pub final_failure: Option<AcceptedMaterial>,
}

/// Original role and previous successful joins in native acceptance order.
/// Retiring a role must never transfer its attempts, earnings or liability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Seat {
    pub admission: AcceptedMaterial,
    pub bond: NativeOutpoint,
    pub ordinal: u32,
}
fn active_at(seats: &[Seat], at: AcceptedOrigin) -> Option<Seat> {
    // A start inside the handover transaction cannot be assigned to
    // either side by changing an event ordinal. Do not skip a fork or
    // an incomparable position and fall back to the outgoing prover.
    for seat in seats.iter().rev() {
        let since = seat.admission.origin;
        if assignment_tx_precedes_v2(since, at) {
            return Some(*seat);
        }
        if !assignment_tx_precedes_v2(at, since) {
            return None;
        }
    }
    None
}
fn owner_history(seats: &[Seat], attempts: &[Started], at: AcceptedOrigin) -> bool {
    attempts.iter().enumerate().all(|(i, a)| {
        active_at(seats, a.start.origin).is_some_and(|s| s.admission == a.owner)
            && relay_origin_precedes_v2(a.start.origin, at)
            && (i == 0 || relay_origin_precedes_v2(attempts[i - 1].start.origin, a.start.origin))
            && may_assign(a.unit, &attempts[..i], a.start.origin)
            && a.final_failure
                .is_none_or(|f| relay_origin_precedes_v2(a.start.origin, f.origin) && relay_origin_precedes_v2(f.origin, at))
    })
}

fn next_seat(
    head: Seat,
    signed: Seat,
    ordinal: u32,
    admission: AcceptedMaterial,
    bond: NativeOutpoint,
    candidate_limit: u32,
    join_limit: u32,
) -> Option<Seat> {
    if head != signed
        || head.ordinal.checked_add(1)? != ordinal
        || ordinal > join_limit
        || ordinal.checked_add(3)? > candidate_limit
        || head.bond == bond
        || !assignment_tx_precedes_v2(head.admission.origin, admission.origin)
    {
        return None;
    }
    Some(Seat { admission, bond, ordinal })
}

/// The call site must supply the complete earlier attempts for this unit.
/// Never treat a failed attempt as negative consumption of the Case budget.
pub(super) fn may_assign(unit: Digest, previous: &[Started], now: AcceptedOrigin) -> bool {
    let mut last = None;
    for a in previous.iter().filter(|a| a.unit == unit) {
        let Some(failed) = a.final_failure else { return false };
        if !relay_origin_precedes_v2(a.owner.origin, a.start.origin)
            || !relay_origin_precedes_v2(a.start.origin, failed.origin)
            || !relay_origin_precedes_v2(failed.origin, now)
            || last.is_some_and(|p| !relay_origin_precedes_v2(p, a.start.origin))
        {
            return false;
        }
        last = Some(failed.origin);
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) struct Addition {
    pub signatures: u64,
    pub bytes: u64,
    pub retained_bytes: u64,
    pub replay: u64,
    pub writes: u64,
    pub reserved: u64,
    pub liability: u64,
    pub fee: u64,
    pub capital: u64,
}
impl Addition {
    fn debit(self, used: Self) -> Option<Self> {
        Some(Self {
            signatures: self.signatures.checked_sub(used.signatures)?,
            bytes: self.bytes.checked_sub(used.bytes)?,
            retained_bytes: self.retained_bytes.checked_sub(used.retained_bytes)?,
            replay: self.replay.checked_sub(used.replay)?,
            writes: self.writes.checked_sub(used.writes)?,
            reserved: self.reserved.checked_sub(used.reserved)?,
            liability: self.liability.checked_sub(used.liability)?,
            fee: self.fee.checked_sub(used.fee)?,
            capital: self.capital.checked_sub(used.capital)?,
        })
    }
}

/// Incremental fixed material only: exclude already covered items and
/// liabilities, Case resources and the separate registration charge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Measured {
    pub signatures: u64,
    pub replay: u64,
    pub writes: u64,
    pub bytes: u64,
    pub retained_bytes: u64,
    pub reserved: u64,
    pub liability: u64,
}
impl Measured {
    // Personal consent covers this incremental catalogue only. Reuse
    // the original window after retirement, including a failed retention.
    fn covered_by(self, join: &AssignmentProverJoinV2, accepted: u64, window: super::terminal::Window) -> bool {
        accepted < window.check_at
            && (window.check_at..=window.refund_at).contains(&join.retention_until_daa)
            && self.retained_bytes > 0
            && self.retained_bytes <= self.reserved
            && self.reserved <= join.max_retained_bytes
    }

    fn charge(self, prices: AssignmentFeeScheduleV2, accepted: u64, check_at: u64) -> Option<(Addition, u64)> {
        if self.reserved < self.retained_bytes {
            return None;
        }
        let (admission, retention) =
            prices.measured_fees(self.signatures, self.bytes, self.retained_bytes, self.replay, self.writes, accepted, check_at)?;
        let fee = admission.checked_add(retention)?;
        let capital = self.reserved.checked_mul(prices.capital_per_retained_byte)?.checked_add(self.liability)?;
        fee.checked_add(capital)?;
        Some((
            Addition {
                signatures: self.signatures,
                bytes: self.bytes,
                retained_bytes: self.retained_bytes,
                replay: self.replay,
                writes: self.writes,
                reserved: self.reserved,
                liability: self.liability,
                fee,
                capital,
            },
            admission,
        ))
    }
}

/// Only the accepted Open's three-party extension and its matching
/// authenticated J extension can supply these fields. Keep the old r1
/// purpose signature and relay verification independent.
pub(super) struct OriginalJoin<'a> {
    pub material: &'a crate::palw_positive_assignment_material_v2::AssignmentAdmissionMaterialV2,
    pub terminal_bytes: u64,
    pub poster_manifest: Digest,
    pub open: AcceptedMaterial,
    pub bundle: Digest,
    pub limits: Addition,
    pub catalogues: &'a [Digest],
    // Authenticated A followed by every possible J in the signed order.
    pub fixed: &'a [Fixed<'a>],
    pub refund_before: u64,
    pub worker_key: &'a [u8; PUBKEY_BYTES],
}

// Check the unused suffix too. Sorting a borrowed index preserves every
// original ordinal and never reorders the digests used by a new payer.
fn check_catalogues(poster: Digest, list: &[Digest], bound: u32, heap: u64, controls: u64) -> Result<u64, PalwStateV2Error> {
    if poster.0 == [0; 64] || list.len() > bound as usize {
        return Err(bad());
    }
    if list.is_empty() {
        return Ok(0);
    }
    let count = u64::try_from(list.len()).map_err(refused)?;
    let bytes = count.checked_mul(std::mem::size_of::<&Digest>() as u64).ok_or_else(bad)?;
    let work = count.checked_mul(3 + u64::from(count.ilog2())).ok_or_else(bad)?;
    if bytes > heap || work > controls {
        return Err(bad());
    }
    let capacity = || {
        PalwStateV2Error::NativeContextUnavailable(
            crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::CapacityUnavailable,
        )
    };
    let lease = crate::palw_native_resource_v1::reserve_native_pending_requests_v1(bytes)
        .map_err(PalwStateV2Error::NativeResource)?
        .ok_or_else(capacity)?;
    let mut index: Vec<&Digest> = Vec::new();
    index.try_reserve_exact(list.len()).map_err(|_| capacity())?;
    if index.capacity() > list.len() {
        return Err(capacity());
    }
    index.extend(list.iter());
    lease.materialized_v1();
    index.sort_unstable();
    if index.iter().any(|d| d.0 == [0; 64] || **d == poster) || index.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(bad());
    }
    Ok(work)
}

impl OriginalJoin<'_> {
    /// The authenticated Open owner, never a Join or an op12 caller,
    /// supplies this extension. A structurally consistent list is not
    /// evidence of any signature or activation.
    pub(super) fn check_open(
        &self,
        row: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
        rows: &PositiveRowsV2<'_>,
        accepted_joins: usize,
    ) -> Result<(Addition, crate::palw_positive_assignment_material_v2::AssignmentTerminalEstimateV2), PalwStateV2Error> {
        let m = self.material;
        if !m.funding_relay.requires_relay()
            || row.admission_material != self.open
            || row.bundle.id() != self.bundle
            || *self.worker_key != row.worker_key
            || join_refund_before(
                row.source_consent.budget.retention_until,
                m.assignment_policy.refund_window_daa,
                row.bundle.terms.reserve_until_daa,
            ) != Some(self.refund_before)
        {
            return Err(bad());
        }
        m.check_row(row).map_err(refused)?;
        // A new preflight cannot shrink the reservation that actually
        // belongs to this selected contract.
        let terminal = m.terminal_reservation_v2(self.terminal_bytes, self.limits).ok_or_else(bad)?;
        let key = NativeRowKey::AssignmentJournalFrame { assignment: row.id(), ordinal: 0 };
        let Some(NativeRowBody::AssignmentJournalFrame(frame)) = rows.read(key).map_err(refused)?.map(|v| v.body) else {
            return Err(bad());
        };
        let header = misaka_palw_positive_contract::assignment::journal::ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
        let first = header.checked_add(u64::from(frame.header.payload_bytes)).ok_or_else(bad)?;
        let allocation = m.native_join_inventory_v2(
            first,
            &AssignmentJoinInventoryV2 {
                poster_manifest: self.poster_manifest,
                catalogues: self.catalogues,
                fixed: self.fixed,
                additional_retained: self.limits.retained_bytes,
                additional_reserved: self.limits.reserved,
                additional_replay: self.limits.replay,
                terminal_bytes: self.terminal_bytes,
            },
        )?;
        if frame.header.kind != AssignmentJournalEventKindV2::Open
            || frame.header.origin != row.origin
            || allocation.ordinary_retained_bytes < m.custody.retained_bytes
            || allocation.ordinary_replay_bytes < m.custody.replay_bytes
        {
            return Err(bad());
        }
        let prefix = self.check_reserved_suffix(first, row.source_consent.budget.retention_until, accepted_joins).ok_or_else(bad)?;
        Ok((prefix, terminal))
    }
}
pub(super) struct SignedJoin<'a> {
    pub prior: Seat,
    pub ordinal: u32,
    pub join: &'a AssignmentProverJoinV2,
    pub signature: &'a [u8; SIGNATURE_BYTES],
    pub catalogue: Digest,
    pub presented: Fixed<'a>,
}
/// An earlier admission's exact incremental reservation. It must belong
/// to this seat and the original ordinal, not just have an equal price.
#[derive(Clone, Copy)]
pub(super) struct Earlier {
    pub catalogue: Digest,
    pub lease: AcceptedMaterial,
    pub liability: AcceptedMaterial,
    pub measured: Measured,
}

impl Earlier {
    pub(super) fn matches_lease(self, funds: &AssignmentProverFundingRow, window: super::terminal::Window) -> bool {
        self.lease == funds.reservation
            && self.liability == funds.liability
            && self.lease.origin == funds.funding_origin
            && self.liability.origin == funds.funding_origin
            && self.measured.covered_by(&funds.consent, funds.funding_origin.accepted_daa, window)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn consume(
        self,
        catalogues: &[Digest],
        index: usize,
        prices: AssignmentFeeScheduleV2,
        accepted: u64,
        check_at: u64,
        fee: u64,
        capital: u64,
        left: Addition,
    ) -> Option<Addition> {
        if catalogues.get(index)? != &self.catalogue
            || self.catalogue.0 == [0; 64]
            || catalogues[..index].contains(&self.catalogue)
            || self.lease.origin != self.liability.origin
            || self.lease.origin.accepted_daa != accepted
        {
            return None;
        }
        let (exact, _) = self.measured.charge(prices, accepted, check_at)?;
        if fee != exact.fee || capital != exact.capital {
            return None;
        }
        left.debit(exact)
    }
}

/// All quantities are reconstructed at this prefix, not signed requests.
/// held excludes units already present in Case usage. The fixed-material
/// catalogue and lease are for the exact ordinal, never an entire ceiling.
pub(super) struct Prefix<'a> {
    pub seats: &'a [Seat],
    pub earlier: &'a [Earlier],
    pub held: Work,
    pub required: Work,
    pub latest_duty: u64,
    pub last_claim: u64,
    pub earliest_finish: u64,
    pub started: &'a [Started],
    pub unallocated: &'a [Digest],
    pub catalogue: Digest,
    pub measured: Measured,
    pub lease: AcceptedMaterial,
    pub liability: AcceptedMaterial,
    pub admission: AcceptedMaterial,
    pub occupied: &'a [NativeOutpoint],
}

#[must_use]
pub(super) struct Prepared {
    pub retired: AssignmentRoleRow,
    pub successor: AssignmentRoleRow,
    pub account: AssignmentProverFundingRow,
    pub relay: CheckedInitialFundingRelayV2,
    pub next: Seat,
    pub incremental: Addition,
}

pub(in crate::palw_state_v2) fn target(
    terms: &FundingRelayTermsV2,
    join: &AssignmentProverJoinV2,
    bundle: &misaka_palw_positive_contract::assignment::AssignmentAdmissionBundleV2,
    key: &[u8; PUBKEY_BYTES],
    point: NativeOutpoint,
    amount: u64,
    daa: u64,
) -> Result<(), ContractError> {
    terms.validate_shape()?;
    if terms.funding_purpose != RelayFundingPurposeV2::ProverJoin
        || terms.target != (RelayTargetV2::InitialProver { prover: join.prover, join: join.id() })
        || terms.contract_network != bundle.terms.network
        || terms.contract_ruleset != bundle.terms.ruleset
        || terms.contract_anchor != bundle.terms.branch_anchor
        || terms.assignment != join.assignment
        || terms.payer_bond != join.prover
        || terms.payer != join.payer
        || terms.funding_outpoint != point
        || terms.expected_amount != amount
        || terms.refund_payload.0 != kaspa_hashes::blake2b_512_address_payload(key).as_bytes()
        || daa >= terms.funding_admission_before_daa
    {
        return Err(ContractError::Identity);
    }
    Ok(())
}

pub(in crate::palw_state_v2) use crate::palw_positive_assignment_funds_v2::assignment_refund_before_v2 as join_refund_before;

/// R may follow Open in the same accepting block, but F must see
/// the personally signed R in its selected parent. Equal DAA scores
/// alone establish neither order nor the right to spend a rollback tail.
pub(in crate::palw_state_v2) fn prior_relay_covers(
    open: AcceptedOrigin,
    registered: AcceptedOrigin,
    funding: AcceptedOrigin,
    service_cutoff: u64,
    refund_before: u64,
    personal_retention: u64,
) -> bool {
    assignment_tx_precedes_v2(open, registered)
        && crate::palw_positive_assignment_funds_v2::relay_registered_before_funding_v2(registered, funding)
        && service_cutoff >= refund_before.max(personal_retention)
}

/// A retained J belongs to the role which funded it. Shape and linkage
/// only: the selected prefix still supplies signature and spend evidence.
/// Cold row scans lack Open's signed window and can only check its floor.
pub fn check_bound_join_relay_v2(
    a: &AssignmentRow,
    f: &AssignmentProverFundingRow,
    auth: &FundingRelayAuthorizationRowV2,
    custody: &FundingRelayCustodyRowV2,
    refund_before: Option<u64>,
) -> Result<(), ContractError> {
    use crate::palw_positive_assignment_funds_v2::{check_rotation_carriers_v2, relay_covers_refund_v2};
    custody.check_pair(auth)?;
    let binding = custody.binding.ok_or(ContractError::Identity)?;
    let t = &auth.terms;
    let at = f.funding_origin;
    let signed = &a.bundle.terms;
    let margin = auth.policy.rollback_margin_daa;
    if custody.purpose != RelayFundingPurposeV2::ProverJoin
        || auth.payer_key != f.payer_key
        || t.assignment != a.id()
        || f.assignment != t.assignment
        || binding.original_funding != f.original_outpoint
        || binding.original_contract != f.consent.id()
        || !super::settlement::reservation_at(f.reservation, binding.predecessor.map(|_| binding.origin), custody)
        || f.consent.retention_until_daa > a.source_consent.budget.retention_until
        || refund_before.is_some_and(|end| end > signed.reserve_until_daa)
        || !relay_covers_refund_v2(custody.covered_until_daa(auth), margin, a.source_consent.budget.retention_until, refund_before)
    {
        return Err(ContractError::Identity);
    }
    if binding.predecessor.is_none() {
        if binding.origin != at || !assignment_tx_precedes_v2(a.origin, auth.origin) {
            return Err(ContractError::Identity);
        }
        return target(t, &f.consent, &a.bundle, &f.payer_key, f.original_outpoint, f.initial_locked, at.accepted_daa);
    }
    check_rotation_carriers_v2(t, auth.origin)?;
    let last = f.last_settlement.ok_or(ContractError::Identity)?;
    let live = binding.origin == last.origin;
    let left = f.remaining()?;
    join_rotation_contract(a, f, auth)?;
    if live != (f.current_outpoint == Some(custody.funding_outpoint))
        || (live && (t.expected_amount != left || !service_lock(f)))
        || (!live && (!assignment_tx_precedes_v2(binding.origin, last.origin) || t.expected_amount <= left))
    {
        return Err(ContractError::Identity);
    }
    Ok(())
}

fn join_rotation_contract(
    a: &AssignmentRow,
    f: &AssignmentProverFundingRow,
    auth: &FundingRelayAuthorizationRowV2,
) -> Result<(), ContractError> {
    let t = &auth.terms;
    let signed = &a.bundle.terms;
    if t.contract_network != signed.network
        || t.contract_ruleset != signed.ruleset
        || t.contract_anchor != signed.branch_anchor
        || t.payer_bond != f.consent.prover
        || t.payer != f.consent.payer
        || t.refund_payload.0 != kaspa_hashes::blake2b_512_address_payload(&f.payer_key).as_bytes()
        || !assignment_tx_precedes_v2(f.funding_origin, auth.origin)
        || t.expected_amount >= f.initial_locked
    {
        return Err(ContractError::Identity);
    }
    Ok(())
}

impl crate::palw_positive_assignment_material_v2::AssignmentRelayOpenV2 {
    /// A competing R2 may outlive the consumed predecessor. Only the
    /// immutable contract and original capital are authoritative here,
    /// never the latest cursor amount or the currently serving prover.
    pub(crate) fn check_competing_join_rotation_v2(
        a: &AssignmentRow,
        role: &AssignmentRoleRow,
        f: &AssignmentProverFundingRow,
        next: &FundingRelayAuthorizationRowV2,
    ) -> Result<(), ContractError> {
        use crate::palw_positive_assignment_funds_v2::{check_rotation_registration, relay_covers_refund_v2};
        let t = &next.terms;
        let RelayTargetV2::Continuation { original_funding, original_contract, .. } = t.target else {
            return Err(ContractError::Identity);
        };
        check_join_owner_v2(a, role, f)?;
        check_rotation_registration(t, f.funding_origin, next.origin)?;
        if original_funding != f.original_outpoint
            || original_contract != f.consent.id()
            || t.expected_amount < f.capital.initial
            || !relay_covers_refund_v2(
                t.custody_until_daa,
                next.policy.rollback_margin_daa,
                a.source_consent.budget.retention_until,
                None,
            )
        {
            return Err(ContractError::Identity);
        }
        join_rotation_contract(a, f, next)
    }

    /// Check the original R2 registration prefix. No authority to admit
    /// a new Join, consume the predecessor, or skip the literal signatures.
    pub fn check_join_predecessor_v2(
        self,
        a: &AssignmentRow,
        role: &AssignmentRoleRow,
        f: &AssignmentProverFundingRow,
        next: &FundingRelayTermsV2,
        registration: AcceptedOrigin,
        margin: u64,
        auth: &FundingRelayAuthorizationRowV2,
        custody: &FundingRelayCustodyRowV2,
    ) -> Result<(), ContractError> {
        if self.material != a.admission_material {
            return Err(ContractError::Identity);
        }
        Self::check_join_rotation_at_cursor_v2(a, role, f, next, registration, margin, (auth, custody), Some(self.refund_before))
    }

    // A row-only delta has the signed source horizon but not the complete
    // Open policy. Only intake and the archive may accept an R2, and both
    // additionally require the exact original refund deadline above.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn check_join_rotation_at_cursor_v2(
        a: &AssignmentRow,
        role: &AssignmentRoleRow,
        f: &AssignmentProverFundingRow,
        next: &FundingRelayTermsV2,
        registration: AcceptedOrigin,
        margin: u64,
        (auth, custody): (&FundingRelayAuthorizationRowV2, &FundingRelayCustodyRowV2),
        refund_before: Option<u64>,
    ) -> Result<(), ContractError> {
        use crate::palw_positive_assignment_funds_v2::{
            check_predecessor_package_v2, check_rotation_registration, relay_covers_refund_v2,
        };
        next.validate_shape()?;
        check_join_owner_v2(a, role, f)?;
        check_bound_join_relay_v2(a, f, auth, custody, refund_before)?;
        let at = f.last_settlement.map_or(f.funding_origin, |last| last.origin);
        if Some(auth.terms.funding_outpoint) != f.current_outpoint
            || !protected_capital(f.capital, f.liability_floor)
            || next.expected_amount < f.liability_floor
            || !relay_covers_refund_v2(next.custody_until_daa, margin, a.source_consent.budget.retention_until, refund_before)
        {
            return Err(ContractError::Identity);
        }
        check_rotation_registration(next, at, registration)?;
        check_predecessor_package_v2(next, auth, custody, &f.payer_key, at, f.remaining()?)
    }
}

impl PalwStateCarriageV2 {
    /// Only for duplicate-payload GC on a verified pruning snapshot. The
    /// caller also verifies the archived bytes, signatures, fee and clocks.
    /// Never grants a debit, discharges liability or removes a rooted row.
    pub fn drained_join_relay_v2(
        &self,
        auth: &FundingRelayAuthorizationRowV2,
        custody: &FundingRelayCustodyRowV2,
    ) -> Option<(AcceptedOrigin, u64, u64)> {
        Self::drained_join_in_aux_v2(&self.kernel_route.as_ref()?.aux, auth, custody)
    }

    /// Reopen the same retained receipts at cold restore without cloning
    /// a full carriage. No release or signature authority is returned.
    pub fn drained_join_in_aux_v2(
        aux: &crate::palw_positive_rows_v2::restore::PositiveAuxRowsV2,
        auth: &FundingRelayAuthorizationRowV2,
        custody: &FundingRelayCustodyRowV2,
    ) -> Option<(AcceptedOrigin, u64, u64)> {
        let read = |key: NativeRowKey| {
            let key = (KERNEL_AUX_TABLE, key.encode());
            Some(NativeRowValue::decode(&key.1, aux.get(&key)?).ok()?.body)
        };
        let assignment = auth.terms.assignment;
        let prover = auth.terms.payer_bond;
        let purpose = RelayFundingPurposeV2::ProverJoin;
        let NativeRowBody::AssignmentProverFunding(f) = read(NativeRowKey::AssignmentProverFunding { assignment, prover })? else {
            return None;
        };
        let last = f.last_settlement?;
        if f.current_outpoint.is_some()
            || f.remaining().ok()? != 0
            || f.capital.initial == 0
            || f.capital.refunded != f.capital.initial
            || f.surplus.refunded != f.surplus.initial
            || f.fee.burned != 0
            || last != super::super::positive_assignment_case::source::source_material(last.origin).ok()?
        {
            return None;
        }
        let NativeRowBody::Assignment(a) = read(NativeRowKey::Assignment(assignment))? else { return None };
        let NativeRowBody::AssignmentRole(role) =
            read(NativeRowKey::AssignmentRole { assignment, role: AssignmentRoleV2::Prover, bond: prover })?
        else {
            return None;
        };
        check_join_owner_v2(&a, &role, &f).ok()?;

        // The full capital return names the last input. The other return
        // legs use that same input. Keep ambiguous or split returns.
        let mut input = None;
        let mut returned = 0u64;
        for (index, leg) in [(2, f.capital), (1, f.fee), (3, f.surplus)] {
            let obligation =
                PalwSettlementObligationV1::assignment_return_v2(assignment, f.original_outpoint, index, f.consent.payer, 0);
            let id = obligation.id_v1();
            let raw = aux.get(&(PALW_SETTLEMENT_ONCE_TABLE_V1, id.to_vec()));
            if leg.refunded == 0 {
                if raw.is_some() {
                    return None;
                }
                continue;
            }
            let marker: PalwSettlementOnceRowV1 = borsh::from_slice(raw?).ok()?;
            let PalwSettlementDebitV1::NativeUtxo { outpoint, .. } = marker.debit else { return None };
            let point = NativeOutpoint {
                transaction: misaka_palw_positive_contract::rows::NativeHash64(outpoint.transaction_id.as_bytes()),
                index: outpoint.index,
            };
            if *input.get_or_insert(point) != point
                || marker != assignment_marker(obligation, point, leg.refunded, last.origin.accepted_daa)
            {
                return None;
            }
            returned = returned.checked_add(leg.refunded)?;
        }

        // Admission is directly addressable from the original role.
        // If another service also earned a payment we need its signed
        // retention proof. Do not guess that subject or scan the ledger.
        if last.origin.accepted_daa < a.source_consent.budget.retention_until || f.fee.paid == 0 {
            return None;
        }
        let (provider, _) = fixed_provider(aux, assignment)?;
        let service = PalwSettlementObligationV1::assignment_service_v2(assignment, role.admission.digest, provider);
        let service_id = service.id_v1();
        let receipt = aux.get(&(PALW_SETTLEMENT_ONCE_TABLE_V1, service_id.to_vec()))?;
        let mut funding = input?;
        let mut successor = last.origin;
        let mut next: Option<(FundingRelayTermsV2, AcceptedOrigin)> = None;
        let mut found = false;
        let mut retention = 0u64;
        let mut margin = 0u64;
        // Full directly or one prior Admission followed by Full.
        for _ in 0..=1 {
            let NativeRowBody::FundingRelayAuthorization(r) = read(NativeRowKey::FundingRelayAuthorization { funding, purpose })?
            else {
                return None;
            };
            let NativeRowBody::FundingRelayCustody(c) = read(NativeRowKey::FundingRelayCustody { funding, purpose })? else {
                return None;
            };
            check_bound_join_relay_v2(&a, &f, &r, &c, None).ok()?;
            let binding = c.binding?;
            if !assignment_tx_precedes_v2(binding.origin, successor) {
                return None;
            }
            if !crate::palw_positive_assignment_funds_v2::relay_registered_before_funding_v2(r.origin, binding.origin) {
                return None;
            }
            if let Some((terms, at)) = next {
                crate::palw_positive_assignment_funds_v2::check_rotation_registration(&terms, binding.origin, at).ok()?;
                crate::palw_positive_assignment_funds_v2::check_predecessor_package_v2(
                    &terms,
                    &r,
                    &c,
                    &f.payer_key,
                    binding.origin,
                    r.terms.expected_amount,
                )
                .ok()?;
            }
            if binding.predecessor.is_some() && r.terms.expected_amount != returned {
                return None;
            }
            retention = retention.max(c.retention_until_daa);
            margin = margin.max(r.policy.rollback_margin_daa);
            found |= &r == auth && &c == custody;
            let Some(previous) = binding.predecessor else {
                let paid = checked_assignment_marker(&service_id, receipt, funding, successor.accepted_daa)?;
                return (found
                    && funding == f.original_outpoint
                    && paid.obligation == service
                    && paid.amount == f.fee.paid
                    && returned.checked_add(paid.amount)? == f.initial_locked)
                    .then_some((last.origin, retention, margin));
            };
            next = Some((r.terms, r.origin));
            funding = previous;
            successor = binding.origin;
        }
        None
    }
}

/// A bound continuation never replaces the original Join undertaking.
/// Use the same selected rows for Full preflight and capital release.
/// Only the latter authenticates the purpose signature and authorizes use.
pub(super) fn original_join_relay(
    rows: &PositiveRowsV2<'_>,
    a: &AssignmentRow,
    f: &AssignmentProverFundingRow,
    refund_before: Option<u64>,
) -> Option<(FundingRelayAuthorizationRowV2, u64)> {
    let purpose = RelayFundingPurposeV2::ProverJoin;
    let funding = f.original_outpoint;
    let NativeRowBody::FundingRelayAuthorization(auth) =
        rows.read(NativeRowKey::FundingRelayAuthorization { funding, purpose }).ok()??.body
    else {
        return None;
    };
    let NativeRowBody::FundingRelayCustody(custody) = rows.read(NativeRowKey::FundingRelayCustody { funding, purpose }).ok()??.body
    else {
        return None;
    };
    if custody.binding?.predecessor.is_some() {
        return None;
    }
    check_bound_join_relay_v2(a, f, &auth, &custody, refund_before).ok()?;
    let cutoff = custody.covered_until_daa(&auth).checked_sub(auth.policy.rollback_margin_daa)?;
    Some((auth, cutoff))
}

/// Resolve the original, immutable personal lock before allowing another
/// admission or preparing a terminal distribution. The role is the one
/// that accepted the work, including retired seats, never today's winner.
/// Account::selected_relay separately authenticates the live spend template.
/// An unavailable old package cannot be replaced by a later R2 or a clock.
pub(in crate::palw_state_v2) fn selected_join_capital(
    rows: &PositiveRowsV2<'_>,
    a: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    refund_before: u64,
    role: &AssignmentRoleRow,
    f: &AssignmentProverFundingRow,
) -> Option<()> {
    let (initial, rotated) = join_capital_links(rows, a, refund_before, role, f)?;
    for auth in std::iter::once(&initial).chain(rotated.as_ref()) {
        auth.terms.authenticate_purpose(&auth.payer_key, &auth.purpose_signature).ok()?;
    }
    Some(())
}

// Structural half only. Live callers above check both purposes. The
// archive reader verifies the complete signed pairs at the original
// prefixes instead, including each intermediate R2.
pub(in crate::palw_state_v2) fn join_capital_links(
    rows: &PositiveRowsV2<'_>,
    a: &AssignmentRow,
    refund_before: u64,
    role: &AssignmentRoleRow,
    f: &AssignmentProverFundingRow,
) -> Option<(FundingRelayAuthorizationRowV2, Option<FundingRelayAuthorizationRowV2>)> {
    check_join_owner_v2(a, role, f).ok()?;
    let purpose = RelayFundingPurposeV2::ProverJoin;
    let funding = f.original_outpoint;
    let at = f.funding_origin;
    if !service_lock(f) {
        return None;
    }
    let (auth, _) = original_join_relay(rows, a, f, Some(refund_before))?;
    // R can never relabel A or C as a J. Read the actual consumed Case
    // instead of trusting a caller-supplied list of occupied outpoints.
    let selected = rows.assignment(a.id()).ok()?;
    let current = f.current_outpoint?;
    let rotated = if let Some(last) = f.last_settlement {
        let NativeRowBody::FundingRelayAuthorization(next) =
            rows.read(NativeRowKey::FundingRelayAuthorization { funding: current, purpose }).ok()??.body
        else {
            return None;
        };
        let NativeRowBody::FundingRelayCustody(hold) =
            rows.read(NativeRowKey::FundingRelayCustody { funding: current, purpose }).ok()??.body
        else {
            return None;
        };
        check_bound_join_relay_v2(a, f, &next, &hold, Some(refund_before)).ok()?;
        if hold.binding?.origin != last.origin || hold.binding?.predecessor.is_none() {
            return None;
        }
        Some(next)
    } else {
        None
    };
    let aliases = |p| p == funding || p == current;
    if &selected.assignment != a
        || aliases(selected.funding.original_outpoint)
        || selected.funding.current_outpoint.is_some_and(aliases)
    {
        return None;
    }
    if let Some(used) = selected.use_row {
        let NativeRowBody::Funding(case_funds) = rows.read(NativeRowKey::Funding(used.case)).ok()??.body else { return None };
        if aliases(case_funds.original_outpoint) || case_funds.current_outpoint.is_some_and(aliases) {
            return None;
        }
        if f.consent.case.is_some() {
            if !assignment_tx_precedes_v2(used.origin, at) {
                return None;
            }
        } else if !assignment_tx_precedes_v2(at, used.origin) {
            return None;
        }
    }
    Some((auth, rotated))
}

/// Only actual service fees can have left a live R-backed J cursor.
/// A previously released reserve cannot be repaired by making both
/// sides of a later partial debit agree. Registration is not a debit.
pub(super) fn service_lock(f: &AssignmentProverFundingRow) -> bool {
    f.current_outpoint.is_some()
        && protected_capital(f.capital, f.liability_floor)
        && f.surplus.remaining == f.surplus.initial
        && f.fee.remaining.checked_add(f.fee.paid) == Some(f.fee.initial)
        && f.earned_service_due <= f.fee.remaining
        && f.remaining().ok().and_then(|n| n.checked_add(f.fee.paid)) == Some(f.initial_locked)
}

/// A partial payment cannot release any part of the personal capital.
/// Actual recovery is a separate authenticated terminal operation.
fn protected_capital(leg: misaka_palw_positive_contract::rows::BalanceLeg, floor: u64) -> bool {
    leg.validate().is_ok() && leg.initial > 0 && leg.initial == floor && leg.remaining == floor
}

fn bad() -> PalwStateV2Error {
    refused("missing or inconsistent selected T13 successor history")
}

impl TransitionBuilder<'_> {
    /// Non-mutating preparation for the *new* Open writer. No legacy action
    /// can supply the three-party extension or the signed predecessor. Do
    /// not install a subset: the successor, retired role, new lock, relay,
    /// original frame and reservation must share the native checkpoint.
    pub(super) fn prepare_successor(
        &mut self,
        ctx: &PalwBlockContextV2,
        action: &PositiveAssignmentRawActionV2,
        extension: Option<&OriginalJoin<'_>>,
        signed: &SignedJoin<'_>,
        prefix: &Prefix<'_>,
    ) -> Result<Prepared, PalwStateV2Error> {
        let open = extension.ok_or_else(bad)?;
        if (open.material.version, open.material.revision) == (2, 1) {
            return Err(bad());
        }
        let join = signed.join;
        let rules = action.rules();
        let policy = rules.assignment_policy();
        let origin = action.origin();
        let now = ctx.daa_score;
        if !rules.funding_relay_profile().requires_relay()
            || origin.accepting_block.0 != ctx.block.as_bytes()
            || origin.accepted_daa != now
            || origin.accepted_blue_score != ctx.blue_score
            || origin.carrier_transaction.0 != action.transaction().id().as_bytes()
            || [prefix.lease, prefix.liability, prefix.admission].iter().any(|x| x.origin != origin)
        {
            return Err(bad());
        }
        // Reuse live eligibility, purpose signature, physical capacity,
        // cancellation, fresh output and predecessor lease checks.
        let (relay, SelectedWork { cap, used, personal }) =
            self.check_assignment_prover_join_v2(ctx, action, join, signed.signature)?;
        let mut relay = relay.ok_or_else(bad)?;
        let rows = PositiveRowsV2::new(&self.state);
        let rooted = rows.assignment(join.assignment).map_err(refused)?;
        let row = &rooted.assignment;
        let (_, joins) = self.assignment_role_accounts_v2(row, policy.max_role_candidates, policy.max_prover_joins)?;
        if row.assignment_policy != policy.id()
            || prefix.seats.len() != usize::try_from(joins).ok().and_then(|n| n.checked_add(1)).ok_or_else(bad)?
            || prefix.earlier.len() != joins as usize
            || prefix.seats.first().is_none_or(|s| s.bond != row.bundle.terms.prover || s.admission.origin != row.origin)
            || !relay_origin_precedes_v2(rooted.journal.origin, origin)
        {
            return Err(bad());
        }
        let body = action.transaction().payload.strip_prefix(&[1, 0, 176]).ok_or_else(bad)?;
        let payload = u64::try_from(body.len())
            .map_err(refused)?
            .checked_add(misaka_palw_positive_contract::assignment::control_material::ASSIGNMENT_CONTROL_OVERHEAD_BYTES_V2 as u64)
            .ok_or_else(bad)?;
        let before = catalogue::before_join(
            open.material,
            open.catalogues.len(),
            prefix.seats.len(),
            rooted.use_row.is_none(),
            rooted.journal.next_ordinal,
            payload,
        )
        .ok_or_else(bad)?;
        if rows
            .check_assignment_projection_v2(
                &rooted,
                policy,
                before.min(rules.original_history_storage_limit_v2().ok_or_else(bad)?),
                prefix.seats.iter().skip(1).map(|s| Some(s.admission.origin)),
            )
            .map_err(refused)?
            .is_some()
        {
            return Err(bad());
        }
        let head = *prefix.seats.last().ok_or_else(bad)?;
        let next = next_seat(
            head,
            signed.prior,
            signed.ordinal,
            prefix.admission,
            join.prover,
            policy.max_role_candidates,
            policy.max_prover_joins,
        )
        .ok_or_else(bad)?;
        let prices = rules.native_preimages().ok_or_else(bad)?.assignment_fees;
        if prices.id() != policy.assignment_fee_schedule || prices.reserve_id() != policy.reserve_schedule {
            return Err(bad());
        }
        let source = row.source_consent.budget;
        let window = super::terminal::Window::new(
            source.retention_until,
            open.refund_before,
            policy.refund_window_daa,
            policy.check_window_daa,
            row.bundle.terms.reserve_until_daa,
            prefix.latest_duty,
            prefix.last_claim,
        )
        .ok_or_else(bad)?;
        let check_at = window.check_at;
        // Include this admission in the measured prefix. Later signed
        // catalogues must still fit after all live and retired charges.
        let (mut left, _) = open.check_open(row, &rows, next.ordinal as usize)?;
        let mut last = None;
        let mut current = None;
        for (i, s) in prefix.seats.iter().enumerate() {
            if s.ordinal as usize != i
                || s.bond == join.prover
                || last.is_some_and(|x| !relay_origin_precedes_v2(x, s.admission.origin))
            {
                return Err(bad());
            }
            let Some(NativeRowBody::AssignmentRole(role)) = rows
                .read(NativeRowKey::AssignmentRole { assignment: row.id(), role: AssignmentRoleV2::Prover, bond: s.bond })
                .map_err(refused)?
                .map(|v| v.body)
            else {
                return Err(bad());
            };
            if role.admission != s.admission || role.origin != s.admission.origin || role.retired != (s.ordinal != head.ordinal) {
                return Err(bad());
            }
            if i > 0 {
                let Some(NativeRowBody::AssignmentProverFunding(prior)) = rows
                    .read(NativeRowKey::AssignmentProverFunding { assignment: row.id(), prover: s.bond })
                    .map_err(refused)?
                    .map(|v| v.body)
                else {
                    return Err(bad());
                };
                selected_join_capital(&rows, row, window.refund_before, &role, &prior).ok_or_else(bad)?;
                let original = prefix.earlier[i - 1];
                open.incremental(i, original.catalogue, original.measured).ok_or_else(bad)?;
                if !original.matches_lease(&prior, window) || prior.current_outpoint.is_none_or(|p| !prefix.occupied.contains(&p)) {
                    return Err(bad());
                }
                left = original
                    .consume(
                        open.catalogues,
                        i - 1,
                        prices,
                        prior.funding_origin.accepted_daa,
                        check_at,
                        prior.fee.initial,
                        prior.capital.initial,
                        left,
                    )
                    .ok_or_else(bad)?;
            }
            last = Some(role.origin);
            current = Some(role);
        }
        let mut retired = current.ok_or_else(bad)?;
        if prefix
            .started
            .iter()
            .any(|a| rooted.use_row.is_none_or(|binding| !relay_origin_precedes_v2(binding.origin, a.start.origin)))
        {
            return Err(bad());
        }
        cap.check(used, prefix.held, personal, prefix.required).ok_or_else(bad)?;
        if prefix.started.len() != used.attempts.checked_add(prefix.held.attempts).ok_or_else(bad)? as usize
            || prefix.unallocated.len() != prefix.required.attempts as usize
            || !owner_history(prefix.seats, prefix.started, origin)
            || prefix
                .unallocated
                .iter()
                .enumerate()
                .any(|(i, unit)| prefix.unallocated[..i].contains(unit) || !may_assign(*unit, prefix.started, origin))
        {
            return Err(bad());
        }
        if prefix.earliest_finish < now
            || prefix.earliest_finish >= join.service_before_daa
            || join.retention_until_daa < prefix.latest_duty
            || !prefix.measured.covered_by(join, now, window)
        {
            return Err(bad());
        }
        let catalogue = open.catalogues.get(joins as usize).ok_or_else(bad)?;
        let ordinal = next.ordinal as usize;
        let presented = signed.presented;
        open.incremental(ordinal, signed.catalogue, prefix.measured).ok_or_else(bad)?;
        if *catalogue != signed.catalogue
            || signed.catalogue != prefix.catalogue
            || !open.fixed.get(ordinal).ok_or_else(bad)?.matches(
                presented.manifest,
                presented.items,
                presented.split,
                presented.retained_bytes,
            )
            || prefix.measured.bytes != u64::try_from(body.len()).map_err(refused)?
        {
            return Err(bad());
        }
        let (addition, admission) = prefix.measured.charge(prices, now, check_at).ok_or_else(bad)?;
        left.debit(addition).ok_or_else(bad)?;
        let bond = self.state.bond(&PalwBondKeyV2(native_assignment_outpoint_v2(join.prover))).ok_or_else(bad)?;
        let key: &[u8; PUBKEY_BYTES] = bond.pubkey.as_slice().try_into().map_err(refused)?;
        let tx = action.transaction();
        let output = qualify_assignment_prover_funding_output_v2(
            &row.bundle,
            join,
            key,
            tx,
            action.current_output(),
            addition.fee,
            addition.capital,
            now,
        )
        .map_err(refused)?;
        if rooted.funding.current_outpoint.is_some_and(|p| !prefix.occupied.contains(&p))
            || output.amount() == 0
            || output.outpoint() == rooted.funding.original_outpoint
            || prefix.occupied.contains(&output.outpoint())
            || tx.inputs.iter().any(|i| prefix.occupied.iter().any(|p| i.previous_outpoint == native_assignment_outpoint_v2(*p)))
        {
            return Err(bad());
        }
        if relay.custody.funding_outpoint != output.outpoint() || relay.service_cutoff < open.refund_before {
            return Err(bad());
        }
        relay.custody.binding = Some(FundingRelayBindingV2 {
            origin,
            original_funding: output.outpoint(),
            predecessor: None,
            original_contract: join.id(),
            reservation: prefix.lease,
        });
        let successor = AssignmentRoleRow {
            assignment: row.id(),
            role: AssignmentRoleV2::Prover,
            bond: join.prover,
            key: *key,
            signature: *signed.signature,
            bundle: row.bundle.id(),
            authorization: AssignmentRoleAuthorizationV2::Joined(*join),
            admission: prefix.admission,
            funding: Some(AcceptedMaterial { origin, digest: join.id() }),
            lease: prefix.lease,
            origin,
            retired: false,
        };
        let [_, fee, capital, surplus] = output.initial_legs();
        let account = AssignmentProverFundingRow {
            assignment: row.id(),
            consent: *join,
            payer_key: *key,
            payer_signature: *signed.signature,
            funding_origin: origin,
            original_outpoint: output.outpoint(),
            current_outpoint: Some(output.outpoint()),
            initial_locked: output.amount(),
            fee,
            capital,
            surplus,
            earned_service_due: admission,
            liability_floor: addition.capital,
            reservation: prefix.lease,
            liability: prefix.liability,
            last_settlement: None,
        };
        check_join_owner_v2(row, &successor, &account).map_err(refused)?;
        retired.retired = true;
        Ok(Prepared { retired, successor, account, relay, next, incremental: addition })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_palw_positive_contract::rows::NativeHash64;

    fn point(i: u8) -> NativeOutpoint {
        NativeOutpoint { transaction: NativeHash64([i; 64]), index: 1 }
    }
    fn accepted(i: u8) -> AcceptedMaterial {
        AcceptedMaterial {
            digest: Digest([i; 64]),
            origin: AcceptedOrigin {
                accepting_block: NativeHash64([88; 64]),
                carrier_block: NativeHash64([88; 64]),
                carrier_transaction: NativeHash64([i; 64]),
                accepted_tx_ordinal: i.into(),
                event_ordinal: 0,
                accepted_daa: 100,
                accepted_blue_score: 51,
            },
        }
    }
    fn first() -> Seat {
        Seat { admission: accepted(1), bond: point(1), ordinal: 0 }
    }

    #[test]
    fn signed_catalogue_checks_unused_suffix_and_keeps_the_original_join_order() {
        let poster = Digest([5; 64]);
        let a = Digest([3; 64]);
        let b = Digest([1; 64]);
        let valid = |list: &[Digest]| check_catalogues(poster, list, 2, 1024, 100).is_ok();
        let order = [a, b];
        assert!(valid(&order));
        assert_eq!(order, [a, b]);
        assert!(valid(&[]));
        assert!(!valid(&[a, b, Digest([6; 64])]));
        assert!(!valid(&[a, a]));
        assert!(!valid(&[a, poster]));
        assert!(!valid(&[a, Digest([0; 64])]));
        assert!(check_catalogues(poster, &order, 2, 1, 100).is_err());
        assert!(check_catalogues(poster, &order, 2, 1024, 1).is_err());
    }

    #[test]
    fn prior_join_must_still_cover_refunds_when_the_next_prover_takes_over() {
        let open = accepted(1).origin;
        let r = accepted(2).origin;
        let f = AcceptedOrigin { accepting_block: NativeHash64([89; 64]), accepted_blue_score: 52, ..accepted(3).origin };
        let end = join_refund_before(160, 10, 170).unwrap();
        assert!(!prior_relay_covers(open, r, f, 160, end, 158));
        assert!(prior_relay_covers(open, r, f, 170, end, 158));
        assert!(!prior_relay_covers(open, r, AcceptedOrigin { carrier_transaction: r.carrier_transaction, ..f }, 170, end, 158));
        assert_eq!(join_refund_before(160, 10, 169), None);
        assert_eq!(join_refund_before(160, 0, 170), None);
        assert_eq!(join_refund_before(u64::MAX, 1, u64::MAX), None);
    }

    #[test]
    fn initial_prover_requires_parent_custody_covering_both_retention_floors() {
        let open = accepted(1).origin;
        let r = accepted(2).origin;
        let f = AcceptedOrigin { accepting_block: NativeHash64([89; 64]), accepted_blue_score: 52, ..accepted(3).origin };
        assert!(prior_relay_covers(open, r, f, 170, 170, 160));
        assert!(!prior_relay_covers(open, AcceptedOrigin { carrier_transaction: open.carrier_transaction, ..r }, f, 170, 170, 160));
        assert!(!prior_relay_covers(open, r, accepted(3).origin, 170, 170, 160));
        assert!(!prior_relay_covers(open, r, f, 169, 170, 160));
        assert!(!prior_relay_covers(open, r, f, 169, 160, 170));
        assert!(!prior_relay_covers(r, open, f, 170, 170, 160));
        assert!(!prior_relay_covers(open, r, AcceptedOrigin { accepted_blue_score: 51, ..f }, 170, 170, 160));
    }

    #[test]
    fn only_live_assigned_case_before_original_cutoff_passes_the_join_window() {
        use ClaimStatus::*;
        for status in [ResultCommitted, Pending] {
            assert!(case_accepts(status, 99, 100));
            assert!(!case_accepts(status, 100, 100));
            assert!(!case_accepts(status, 101, 100));
        }
        for status in [PositivePassed, ClaimRefuted, EndedUnverified, Revoked] {
            assert!(!case_accepts(status, 99, 100));
        }
    }

    #[test]
    fn all_six_join_orders_keep_retired_work_and_reject_same_daa_stale_heads() {
        for order in [[2u8, 3, 4], [2, 4, 3], [3, 2, 4], [3, 4, 2], [4, 2, 3], [4, 3, 2]] {
            let mut seats = vec![first()];
            let unit = Digest([10; 64]);
            let mut attempts = [Started { unit, start: accepted(2), owner: first().admission, final_failure: None }];
            for (i, n) in order.into_iter().enumerate() {
                let head = seats[i];
                let admission = accepted(i as u8 + 3);
                let ordinal = i as u32 + 1;
                let next = next_seat(head, head, ordinal, admission, point(n), 6, 3).unwrap();
                assert!(next_seat(head, head, ordinal + 1, admission, point(n), 6, 3).is_none());
                assert!(next_seat(next, head, ordinal + 1, accepted(9), point(6), 6, 3).is_none());
                assert!(next_seat(head, head, ordinal, head.admission, point(n), 6, 3).is_none());
                assert!(next_seat(head, head, ordinal, admission, head.bond, 6, 3).is_none());
                seats.push(next);
                assert_eq!(active_at(&seats, accepted(8).origin), Some(next));
                assert!(owner_history(&seats, &attempts, accepted(8).origin));
                assert!(!may_assign(unit, &attempts, accepted(8).origin));
            }
            assert!(next_seat(seats[3], seats[3], 4, accepted(9), point(7), 6, 4).is_none());
            assert!(next_seat(seats[3], seats[3], 4, accepted(9), point(7), 7, 3).is_none());
            attempts[0].final_failure = Some(accepted(6));
            assert!(!may_assign(unit, &attempts, accepted(6).origin));
            assert!(may_assign(unit, &attempts, accepted(7).origin));
            let mut retry = Started { unit, start: accepted(7), owner: seats[3].admission, final_failure: None };
            assert!(owner_history(&seats, &[attempts[0], retry], accepted(8).origin));
            retry.owner = seats[2].admission;
            assert!(!owner_history(&seats, &[attempts[0], retry], accepted(8).origin));
        }
    }

    #[test]
    fn assignment_start_must_be_strictly_outside_the_handover_transaction() {
        let prior = first();
        let joined = next_seat(prior, prior, 1, accepted(3), point(2), 4, 1).unwrap();
        let seats = [prior, joined];
        let unit = Digest([64; 64]);
        let allowed = |start, owner| owner_history(&seats, &[Started { unit, start, owner, final_failure: None }], accepted(6).origin);
        assert!(allowed(accepted(2), prior.admission));
        assert!(allowed(accepted(4), joined.admission));
        for owner in [prior.admission, joined.admission] {
            let mut at = joined.admission;
            assert!(!allowed(at, owner));
            at.origin.event_ordinal = 1;
            assert!(!allowed(at, owner));
            at.origin.accepting_block.0[0] ^= 1;
            assert!(!allowed(at, owner));
        }
    }

    #[test]
    fn retired_attempts_and_held_bytes_reduce_the_same_remnants() {
        let cap = Work { attempts: 5, build: 30, submitted: 18, retained: 22 };
        let spent = Work { attempts: 2, build: 10, submitted: 6, retained: 7 };
        let held = Work { attempts: 1, build: 10, submitted: 6, retained: 8 };
        let exact = Work { attempts: 2, build: 10, submitted: 6, retained: 7 };
        assert_eq!(cap.check(spent, held, exact, exact), Some(()));
        for increased in
            [Work { attempts: 3, ..exact }, Work { build: 11, ..exact }, Work { submitted: 7, ..exact }, Work { retained: 8, ..exact }]
        {
            assert!(cap.check(spent, held, increased, exact).is_none());
            assert!(cap.check(spent, held, exact, increased).is_none());
        }
        assert!(cap.check(spent, Work { attempts: u32::MAX, ..held }, exact, exact).is_none());
    }

    #[test]
    fn retired_personal_capital_stays_reserved_through_partial_payments() {
        use misaka_palw_positive_contract::rows::BalanceLeg;
        let leg = BalanceLeg { initial: 9, paid: 0, refunded: 0, burned: 0, remaining: 9 };
        assert!(protected_capital(leg, 9));
        assert!(!protected_capital(leg, 8));
        for moved in [
            BalanceLeg { refunded: 1, remaining: 8, ..leg },
            BalanceLeg { paid: 1, remaining: 8, ..leg },
            BalanceLeg { burned: 1, remaining: 8, ..leg },
        ] {
            moved.validate().unwrap();
            assert!(!protected_capital(moved, 8));
        }
    }

    fn personal_join(
        row: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
        key: &[u8; PUBKEY_BYTES],
    ) -> AssignmentProverJoinV2 {
        let now = row.origin.accepted_daa;
        AssignmentProverJoinV2 {
            version: 2,
            revision: 1,
            assignment: row.id(),
            original_bundle: row.bundle.id(),
            case: None,
            prover: point(42),
            payer: misaka_palw_positive_contract::identity::principal(key),
            funding_output_index: 0,
            max_fee: 4,
            max_capital: 5,
            max_locked: 10,
            max_attempts: 1,
            max_build_work: 1,
            max_submitted_bytes: 1,
            max_retained_bytes: 1,
            admission_before_daa: now + 1,
            service_before_daa: now + 2,
            retention_until_daa: now + 3,
            cancellation_policy: row.bundle.cancellation_policy,
        }
    }

    #[test]
    fn join_counts_all_prior_record_bodies_once_and_requires_the_bound_result() {
        let (_, result, mut case, ..) = crate::palw_positive_rows_v2::tests::signed_bundle();
        let bytes = misaka_palw_positive_contract::record::wire_size(result.result.decode).unwrap();
        case.usage.witness_attempts = 0;
        assert_eq!(submitted_at_join(&case, 0, |_| panic!("no prior records")).unwrap(), 0);
        assert!(submitted_at_join(&case, 1, |_| panic!("no prior records")).is_err());
        case.usage.witness_attempts = 2;
        let read = |_| Ok(NativeRowBody::Result(result.clone()));
        assert_eq!(submitted_at_join(&case, 7, read).unwrap(), 7 + 2 * bytes);
        let mut wrong = result.clone();
        wrong.result.decode += 1;
        assert!(submitted_at_join(&case, 7, |_| Ok(NativeRowBody::Result(wrong))).is_err());
        let exact = u64::MAX - 2 * bytes;
        assert_eq!(submitted_at_join(&case, exact, read).unwrap(), u64::MAX);
        assert!(submitted_at_join(&case, exact + 1, read).is_err());
    }

    #[test]
    fn join_replay_uses_the_original_case_prefix_at_the_same_daa_as_a_prior_debit() {
        use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture;
        let (mut row, ..) = journal_fixture();
        let mut join = personal_join(&row, &[39; PUBKEY_BYTES]);
        let at = |n: u32| AcceptedOrigin { accepted_tx_ordinal: n, carrier_transaction: NativeHash64([n as u8; 64]), ..row.origin };
        let first = at(2);
        let debit = at(3);
        let handover = at(4);
        let absent = |_| Err(bad());
        assert!(selected_work(&row, &join, 2, None, handover, absent).is_ok());
        assert!(selected_work(&row, &join, 2, None, row.origin, absent).is_err());
        let (_, result, mut case, ..) = crate::palw_positive_rows_v2::tests::signed_bundle();
        let bytes = misaka_palw_positive_contract::record::wire_size(result.result.decode).unwrap();
        row.source_consent.budget.transmitted_bytes = bytes + 15;
        row.prover_consent.max_submitted_bytes = bytes + 10;
        let read = |key| {
            assert_eq!(key, NativeRowKey::Result(result.result.id()));
            Ok(NativeRowBody::Result(result.clone()))
        };
        row.status = AssignmentStatusV2::Consumed { case: case.case, result: case.result };
        row.last_event = first;
        case.status = ClaimStatus::Pending;
        case.last_event = debit;
        case.service.budget = row.source_consent.budget;
        case.service.deadline = join.service_before_daa;
        case.usage = Default::default();
        case.usage.witness_attempts = 1;
        case.usage.transmitted_bytes = 9;
        join.case = Some((case.case, case.result));
        let check = |case: &misaka_palw_positive_contract::rows::CaseRow, at| selected_work(&row, &join, 2, Some(case), at, read);
        let selected = check(&case, handover).unwrap();
        assert_eq!(selected.used.attempts, 1);
        assert_eq!(selected.used.submitted, bytes + 9);
        // Five bytes of source traffic fit the larger aggregate envelope.
        // The next byte cannot be borrowed from the prover or vice versa.
        let mut mixed = case.clone();
        mixed.usage.transmitted_bytes += 5;
        mixed.usage.retained_bytes = 5;
        assert_eq!(check(&mixed, handover).unwrap().used.submitted, bytes + 9);
        mixed.usage.transmitted_bytes += 1;
        mixed.usage.retained_bytes += 1;
        assert!(check(&mixed, handover).is_err());
        mixed.usage.retained_bytes = mixed.usage.transmitted_bytes + 1;
        assert!(check(&mixed, handover).is_err());
        assert!(selected_work(&row, &join, 2, Some(&case), handover, absent).is_err());
        // Restore sees the later immutable contract, not a replacement's
        // start-time allowance. Only native prefix replay deducts its usage.
        let retained = |c: &misaka_palw_positive_contract::rows::CaseRow| check_retained_join_work_v2(&row, &join, Some(c));
        retained(&case).unwrap();
        assert!(check_retained_join_work_v2(&row, &join, None).is_err());
        for index in 0..5 {
            let mut changed = case.clone();
            let budget = &mut changed.service.budget;
            match index {
                0 => budget.witness_attempts = 0,
                1 => budget.additional_work = 0,
                2 => budget.transmitted_bytes = 0,
                3 => budget.retained_bytes = 0,
                _ => changed.service.deadline = join.service_before_daa - 1,
            }
            assert!(retained(&changed).is_err());
        }
        assert!(check(&case, debit).is_err());
        assert!(check(&case, AcceptedOrigin { event_ordinal: 1, ..debit }).is_err());
        assert!(selected_work(&row, &join, 2, None, handover, read).is_err());
        assert!(selected_work(&row, &join, 1, Some(&case), handover, read).is_err());
        case.usage.transmitted_bytes = 10;
        assert!(check(&case, handover).is_err());
        case.usage.transmitted_bytes = 9;
        case.usage.retained_bytes = 10;
        assert!(check(&case, handover).is_err());
        case.usage.retained_bytes = 0;
        case.usage.additional_work = 10;
        assert!(check(&case, handover).is_err());
        case.usage.additional_work = 0;
        case.status = ClaimStatus::EndedUnverified;
        assert!(check(&case, handover).is_err());
        case.usage.witness_attempts = case.service.budget.witness_attempts;
        retained(&case).unwrap();
    }

    #[test]
    fn personal_funding_requires_a_positive_output_to_the_exact_registered_payer() {
        use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture;
        use crate::tx::{TransactionOutput, UtxoEntry};
        let (row, _, mut tx, _) = journal_fixture();
        let key = [39; PUBKEY_BYTES];
        let now = row.origin.accepted_daa;
        let join = personal_join(&row, &key);
        let mut qualifies = |value, owner: &[u8; PUBKEY_BYTES], fee, capital| {
            let recipient = kaspa_hashes::blake2b_512_address_payload(owner);
            let script = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&recipient.as_bytes());
            tx.outputs[0] = TransactionOutput::new(value, script.clone());
            tx.finalize();
            let entry = UtxoEntry::new(value, script, now, false);
            qualify_assignment_prover_funding_output_v2(&row.bundle, &join, &key, &tx, Some(&entry), fee, capital, now)
        };
        let actual = qualifies(10, &key, 4, 5).unwrap();
        assert_eq!(actual.initial_legs().map(|leg| leg.initial), [0, 4, 5, 1]);
        assert!(qualifies(10, &row.worker_key, 4, 5).is_err());
        assert!(qualifies(0, &key, 0, 0).is_err());
        assert!(qualifies(8, &key, 4, 5).is_err());
        assert!(qualifies(11, &key, 4, 5).is_err());
        assert!(qualifies(10, &key, 5, 4).is_err());
    }

    #[test]
    fn every_retired_catalogue_keeps_its_own_storage_limit_and_original_check_window() {
        use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture;
        use crate::palw_state_v2::positive_assignment_funds::terminal::Window;
        let (row, ..) = journal_fixture();
        let mut join = personal_join(&row, &[39; PUBKEY_BYTES]);
        let now = row.origin.accepted_daa;
        let window = Window::new(now + 5, now + 7, 2, 2, now + 8, now + 3, now + 2).unwrap();
        let m = Measured { signatures: 1, replay: 9, writes: 1, bytes: 8, retained_bytes: 1, reserved: 1, liability: 0 };
        assert!(m.covered_by(&join, now, window));
        assert!(!m.covered_by(&join, window.check_at, window));
        assert!(!Measured { reserved: 2, ..m }.covered_by(&join, now, window));
        assert!(!Measured { retained_bytes: 2, ..m }.covered_by(&join, now, window));
        assert!(!Measured { retained_bytes: 0, ..m }.covered_by(&join, now, window));
        for (until, valid) in [(now + 2, false), (now + 3, true), (now + 5, true), (now + 6, false)] {
            join.retention_until_daa = until;
            assert_eq!(m.covered_by(&join, now, window), valid);
        }
    }

    #[test]
    fn earlier_admissions_reprice_at_the_selected_original_ordinal() {
        let prices = AssignmentFeeScheduleV2 {
            version: 2,
            revision: 1,
            admission: 2,
            per_signature: 3,
            per_admission_byte: 2,
            per_retained_byte_daa: 2,
            per_replay_byte: 1,
            per_utxo_write: 3,
            capital_per_retained_byte: 5,
        };
        let measured = Measured { signatures: 2, bytes: 4, retained_bytes: 4, replay: 3, writes: 1, reserved: 7, liability: 6 };
        let prior = Earlier { catalogue: Digest([3; 64]), lease: accepted(3), liability: accepted(3), measured };
        let (budget, _) = measured.charge(prices, 100, 104).unwrap();
        let consume = |earlier: Earlier, at, catalogue: &[Digest]| {
            earlier.consume(catalogue, 1, prices, at, 104, budget.fee, budget.capital, budget)
        };
        let list = [Digest([2; 64]), prior.catalogue];
        assert_eq!(consume(prior, 100, &list), Some(Addition::default()));
        assert!(consume(prior, 101, &list).is_none());
        assert!(consume(Earlier { liability: accepted(4), ..prior }, 100, &list).is_none());
        assert!(consume(prior, 100, &[prior.catalogue, prior.catalogue]).is_none());
        assert!(consume(prior, 100, &[prior.catalogue, list[0]]).is_none());
        // Equal sompi cannot replace a consumed byte / signature allowance.
        let changed = Measured { signatures: 1, writes: 2, ..measured };
        let (equal_fee, _) = changed.charge(prices, 100, 104).unwrap();
        assert_eq!(equal_fee.fee, budget.fee);
        assert!(consume(Earlier { measured: changed, ..prior }, 100, &list).is_none());
    }

    #[test]
    fn incremental_join_excludes_relay_and_case_and_charges_only_until_check_start() {
        let rates = AssignmentFeeScheduleV2 {
            version: 2,
            revision: 1,
            admission: 2,
            per_signature: 3,
            per_admission_byte: 2,
            per_retained_byte_daa: 2,
            per_replay_byte: 1,
            per_utxo_write: 3,
            capital_per_retained_byte: 5,
        };
        let item = Measured { signatures: 2, bytes: 4, retained_bytes: 4, replay: 3, writes: 1, reserved: 7, liability: 6 };
        let (cost, earned) = item.charge(rates, 101, 104).unwrap();
        assert_eq!((earned, cost.fee, cost.capital), (22, 46, 41));
        let mut total = Addition {
            signatures: 4,
            bytes: 8,
            retained_bytes: 8,
            replay: 6,
            writes: 2,
            reserved: 14,
            liability: 12,
            fee: 92,
            capital: 82,
        };
        total = total.debit(cost).unwrap();
        assert_eq!(total.debit(cost), Some(Addition::default()));
        assert!(total.debit(Addition { fee: 47, ..cost }).is_none());
        assert!(total.debit(Addition { liability: 7, ..cost }).is_none());
        // An admission includes framing. Bill only the actual fixed
        // material for retention and use the reserved extent for capital.
        let (smaller, same) = Measured { retained_bytes: 2, ..item }.charge(rates, 101, 104).unwrap();
        assert_eq!((same, smaller.fee, smaller.capital), (22, 34, 41));
        assert!(total.debit(Addition { retained_bytes: 5, ..cost }).is_none());
        for retained_bytes in [0, 8] {
            assert!(Measured { retained_bytes, ..item }.charge(rates, 101, 104).is_none());
        }
        assert!(item.charge(rates, 103, 104).is_some());
        assert!(item.charge(rates, 104, 104).is_none());
        assert!(item.charge(rates, 105, 104).is_none());
        assert!(Measured { reserved: u64::MAX, ..item }.charge(rates, 101, 104).is_none());
        assert!(Measured { liability: u64::MAX, ..item }.charge(rates, 101, 104).is_none());
    }
}
