//! Minimal-review public Court. Only owner-signed versioned registrations
//! create these rows. Historical GC2/Court contracts keep their original readers.
//!
//! The selected carrier supplies elapsed RateClock milliseconds; adding the
//! signed origin produces the absolute calendar used by CycleTermsV1. Local
//! time, cache availability and local deletion receipts are never consensus input.
use super::minimal_review::FinalReview;
use super::qf1_terminal_court::TABLE;
use super::{PalwBlockContextV2, PalwChainStateV2, PalwDeltaEntryV2, PalwStateDeltaV2, PalwStateV2Error, TransitionBuilder};
use crate::{Hash64, palw_fast_final600::CycleTermsV1, palw_kernel_route_v1::PalwKernelRouteStateV1};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::io;

const CONTRACT: &[u8] = b"fast600/court-contract/v1/";
const FINAL: &[u8] = b"fast600/native-final/v1/";
const TERMINAL: &[u8] = b"fast600/court-terminal/v1/";
const RELEASE: &[u8] = b"fast600/payload-release/v1/";
const PUBLIC_WINDOW: &[u8] = b"fast600/public-window/v2/";
const NOTICE: &[u8] = b"fast600/public-notice/v2/";
const CLOCK: &[u8] = b"fast600/court-clock/v1";
const ACTIVE_SERVICE: &[u8] = b"fast600/court-service-active/v1/";
const ACTIVE_STOCK: &[u8] = b"fast600/court-stock-active/v1/";
const SERVICE_CURSOR: &[u8] = b"fast600/court-service-cursor/v1";
const MAX_ACTIVE_SCAN: usize = 256;
#[path = "court6h_job_capacity.rs"]
mod job_capacity;
#[path = "court6h_timing.rs"]
mod timing;
pub(super) use timing::DeltaTime;
#[path = "court6h_material.rs"]
mod material;
pub(super) use material::history::{check_supplier_parent, check_supplier_prefix};
pub(super) use job_capacity::{release_job_capacity, reserve_job_capacity, job_capacity_row_growth, check_job_capacity, job_capacity_hold};
pub(super) use material::{accept_material_reply, reserve_material_batch, startup_material_receipt_matches};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid signed FastFinal600 Court state")
}
fn bad(why: impl std::fmt::Display) -> PalwStateV2Error {
    PalwStateV2Error::CarriageInconsistent(format!("FastFinal600 Court: {why}"))
}
fn key(prefix: &[u8], claim: Hash64) -> Vec<u8> {
    [prefix, claim.as_byte_slice()].concat()
}

/// Reversible Original and Court journal rows still own their captures even
/// on a sibling where the current selected ledger has no such Original.
pub fn retained_claim_from_delta(table: u8, raw: &[u8]) -> io::Result<Option<Hash64>> {
    if table != TABLE {
        return Ok(None);
    }
    for prefix in [CONTRACT, FINAL, TERMINAL, RELEASE, PUBLIC_WINDOW, NOTICE, b"R"] {
        if let Some(id) = raw.strip_prefix(prefix) {
            return Ok(Some(Hash64::from_bytes(id.try_into().map_err(|_| invalid())?)));
        }
    }
    Ok(None)
}

impl PalwChainStateV2 {
    pub fn retained_original_checked(&self, claim: Hash64) -> io::Result<Option<(Hash64, u64)>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        read(route, b"R", claim)
    }
}

#[cfg(test)]
#[test]
fn reversible_material_keys_include_original_and_release_but_exclude_clock() {
    let id = Hash64::from_bytes([13; 64]);
    for prefix in [CONTRACT, FINAL, TERMINAL, RELEASE, PUBLIC_WINDOW, NOTICE, b"R"] {
        let encoded = key(prefix, id);
        assert_eq!(retained_claim_from_delta(TABLE, &encoded).unwrap(), Some(id));
        assert!(retained_claim_from_delta(TABLE, &encoded[..encoded.len() - 1]).is_err());
        assert_eq!(retained_claim_from_delta(TABLE - 1, &encoded).unwrap(), None);
    }
    assert_eq!(retained_claim_from_delta(TABLE, CLOCK).unwrap(), None);
}

fn read<T: BorshDeserialize>(route: &PalwKernelRouteStateV1, prefix: &[u8], claim: Hash64) -> io::Result<Option<T>> {
    route.aux.get(&(TABLE, key(prefix, claim))).map(|raw| borsh::from_slice(raw)).transpose()
}
fn digest<T: BorshSerialize>(domain: &[u8], value: &T) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(Sha3_512::new().chain_update(domain).chain_update(borsh::to_vec(value)?).finalize().into()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
struct Contract {
    version: u16,
    claim: Hash64,
    registration: Hash64,
    original_block: Hash64,
    accepted_reservation: Hash64,
    accepted_anchor: Hash64,
    accepted_exec_round: Hash64,
    terms: CycleTermsV1,
    service_phase: u16,
    court: crate::palw_tb1::winner_capacity::fast_court::FastCourtPolicyV1,
}

/// Inspect only native Original insertions in this journal. The Court codec
/// remains the single owner of these terms; retarget validation must not guess
/// an Original from an auxiliary observation supplied by the same journal.
pub(super) fn new_original_terms(delta: &PalwStateDeltaV2) -> io::Result<Vec<(Hash64, CycleTermsV1)>> {
    let mut originals = Vec::new();
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        let Some(raw_claim) = k.strip_prefix(CONTRACT) else { continue };
        if old.is_some() { return Err(invalid()); }
        let claim = Hash64::from_bytes(raw_claim.try_into().map_err(|_| invalid())?);
        let row: Contract = borsh::from_slice(new.as_ref().ok_or_else(invalid)?)?;
        row.terms.validate().map_err(|_| invalid())?;
        if row.version != 1 || row.claim != claim || row.original_block != delta.point.block
            || originals.iter().any(|(seen, _)| *seen == claim) {
            return Err(invalid());
        }
        originals.push((claim, row.terms));
    }
    Ok(originals)
}

/// A typed consensus-clock view. None means the authenticated public window
/// has not started; it never falls back to a historical DAA deadline.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FastCourtWindowV1 {
    pub profile: Hash64,
    pub selected_ms: u64,
    pub opened_ms: Option<u64>,
    pub notice_end_ms: Option<u64>,
    pub data_end_ms: Option<u64>,
    pub replay_end_ms: Option<u64>,
    pub filing_end_ms: Option<u64>,
    pub service_target_ms: Option<u64>,
    pub service_interval_ms: u64,
    pub terminal: bool,
    pub noticed: bool,
    pub unresolved: bool,
}
impl FastCourtWindowV1 {
    pub fn public_open(self) -> bool {
        !self.terminal
            && self.opened_ms.is_some_and(|start| self.selected_ms >= start)
            && self.notice_end_ms.is_some_and(|end| self.selected_ms < end)
    }
    pub fn filing_open(self) -> bool {
        self.filing_open_at(self.selected_ms)
    }
    /// Admission uses the candidate carrier time. The selected parent may
    /// still be inside the filing period when its successor is outside.
    pub(crate) fn filing_open_at(self, now: u64) -> bool {
        !self.terminal && self.filing_time_in_range(now)
    }
    pub(super) fn filing_time_in_range(self, now: u64) -> bool {
        self.opened_ms.is_some_and(|start| start <= now)
            && self.notice_end_ms.is_some_and(|end| now < end
                || self.noticed && self.filing_end_ms.is_some_and(|limit| now < limit))
    }
    pub(crate) fn work_facts_open_at(self, now: u64, daa: u64, deadline_ms: u64, deadline_daa: u64) -> bool {
        !self.terminal && match self.opened_ms {
            None => now < deadline_ms && daa <= deadline_daa,
            Some(_) => self.filing_open_at(now),
        }
    }
    pub fn hard_open(self) -> bool {
        !self.terminal && (self.filing_open() || self.unresolved)
    }
    pub fn material_fits(self, count: usize) -> bool {
        self.filing_open()
            && u64::try_from(count)
                .ok()
                .and_then(|n| n.checked_mul(self.service_interval_ms))
                .and_then(|n| self.selected_ms.checked_add(n))
                .zip(self.data_end_ms)
                .is_some_and(|(end, limit)| end < limit)
    }
}
/// Actual dual approval and actual supply acceptance are independently named.
/// The opening is not a cycle timestamp, RPC observation or supplier assertion.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicWindowReceiptV1 {
    pub version: u16,
    pub profile: Hash64,
    pub claim: Hash64,
    pub original_block: Hash64,
    pub approval: Hash64,
    pub supply: Hash64,
    pub clock_policy: Hash64,
    pub opened: PalwBlockContextV2,
    pub opened_ms: u64,
    pub closed_ms: u64,
}
impl PublicWindowReceiptV1 {
    pub fn id(&self) -> io::Result<Hash64> {
        digest(b"MISAKA/PALW/minimal-review/public-window/v1", self)
    }
    pub fn contains(&self, now: u64) -> bool {
        self.opened_ms <= now && now < self.closed_ms
    }
    fn valid(&self) -> bool {
        self.version == 1
            && self.opened_ms.checked_add(crate::palw_tb1::winner_capacity::fast_court::PUBLIC_CHALLENGE_MS) == Some(self.closed_ms)
            && ![self.profile, self.claim, self.original_block, self.approval, self.supply, self.clock_policy, self.opened.block]
                .contains(&Hash64::default())
    }
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayloadPinsV1 {
    pub missing_public_window: bool,
    pub public_window_open: bool,
    pub timely_followup: bool,
    pub unresolved_case_or_supply: bool,
    pub unfinished_split: bool,
    pub unavailable_evidence: bool,
    pub fault_collection: bool,
}
crate::palw_native_resource_v1::native_struct!(PayloadPinsV1; missing_public_window, public_window_open, timely_followup,
    unresolved_case_or_supply, unfinished_split, unavailable_evidence, fault_collection);
crate::palw_native_resource_v1::wire::wire_struct!(PayloadPinsV1; bool, bool, bool, bool, bool, bool, bool);
impl PayloadPinsV1 {
    pub fn required(&self) -> bool {
        self.missing_public_window
            || self.public_window_open
            || self.timely_followup
            || self.unresolved_case_or_supply
            || self.unfinished_split
            || self.unavailable_evidence
            || self.fault_collection
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
struct Clock {
    version: u16,
    profile: Hash64,
    origin_ms: u64,
    block: Hash64,
    elapsed_ms: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
struct Final {
    block: Hash64,
    subject: Hash64,
    accepted_ms: u64,
}

/// Exact native Final accepted after the two independent replay approvals.
/// This is an origin capability, not monetary issuance or economic maturity.
/// It deliberately has no decoder and cannot be made from a public receipt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedMinimalFinalV1 {
    claim: Hash64,
    profile: Hash64,
    original: Hash64,
    registration: Hash64,
    approval: Hash64,
    work: Hash64,
    attempt: Hash64,
    finality: Final,
}
impl VerifiedMinimalFinalV1 {
    pub fn block(&self) -> Hash64 { self.finality.block }
    pub fn subject(&self) -> Hash64 { self.finality.subject }
    pub fn claim(&self) -> Hash64 { self.claim }
    pub fn work(&self) -> Hash64 { self.work }
    pub fn accepted_ms(&self) -> u64 { self.finality.accepted_ms }
    pub fn id(&self) -> Hash64 {
        crate::palw_minimal_review_v1::digest(b"MISAKA/PALW/MinimalGC2/native-final-origin/v1",
            &(self.claim,self.profile,self.original,self.registration,self.approval,self.work,self.attempt,self.finality))
    }
}
impl crate::palw_native_resource_v1::NativeHeapV1 for VerifiedMinimalFinalV1 {
    fn native_heap_v1(&self,_:&str)->crate::palw_native_resource_v1::NativeCoverageV1 {
        crate::palw_native_resource_v1::NativeCoverageV1::zero()
    }
}

/// The historical unresolved discriminator is retained for wire diagnosis.
/// New public-window transitions never emit it because time alone is no verdict.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
pub enum CourtTerminalKindV1 {
    ClosedVerified,
    ClosedRefuted,
    ClosedUnresolved,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CourtTerminalReceiptV1 {
    pub version: u16,
    pub claim: Hash64,
    pub profile: Hash64,
    pub block: Hash64,
    pub closed_ms: u64,
    pub kind: CourtTerminalKindV1,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
pub enum FinancialDispositionV1 {
    /// Original reservation and signed return conditions remain authoritative.
    NoIssuedAward,
    /// No timeout debit. Native custody and vested rights remain authoritative.
    PreserveIssuedCustody,
}

/// The financial disposition is deliberately compact. Existing outpoints,
/// payments, service rights, liabilities and spent permit receipts remain in
/// their original ledgers. This receipt neither refunds nor burns any amount.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayloadReleaseReceiptV1 {
    pub version: u16,
    pub claim: Hash64,
    pub profile: Hash64,
    pub registration: Hash64,
    pub original_block: Hash64,
    pub terminal: CourtTerminalReceiptV1,
    pub public_window: Hash64,
    pub public_window_opened_ms: u64,
    pub public_window_closed_ms: u64,
    pub pins_at_release: PayloadPinsV1,
    pub released_block: Hash64,
    pub released_ms: u64,
    pub compact_obligations_root: Hash64,
    pub financial_disposition: FinancialDispositionV1,
    /// Historical issued value, explicitly not a spendable balance.
    pub original_issued_sompi: u64,
}
impl PayloadReleaseReceiptV1 {
    pub fn id(&self) -> io::Result<Hash64> {
        digest(b"MISAKA/PALW/minimal-review/payload-release/v3", self)
    }
}

fn checked_contract(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<Option<Contract>> {
    Ok(checked_source(route, claim)?.map(|(contract, _)| contract))
}

pub(super) fn is_minimal_court(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<bool> {
    Ok(checked_source(route, claim)?.is_some_and(|(_, minimal)| minimal))
}

fn checked_source(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<Option<(Contract, bool)>> {
    let Some(c): Option<Contract> = read(route, CONTRACT, claim)? else { return Ok(None) };
    c.terms.validate().map_err(|_| invalid())?;
    c.court.validate().map_err(|_| invalid())?;
    if c.terms.court_policy != c.court.id() {
        return Err(invalid());
    }
    let source = super::gc2_original_receipt::read_source(route, claim)?.ok_or_else(invalid)?;
    let original: (Hash64, u64) =
        route.aux_row(TABLE, &super::qf1_terminal_court::key(b'R', &claim.as_bytes())).ok_or_else(invalid)?;
    if c.version != 1
        || c.service_phase >= c.court.max_active_claims
        || c.claim != claim
        || c.original_block != original.0
        || c.registration != source.work.registration_id
        || c.original_block != source.original_block
        || c.terms.network != source.work.network_id
        || c.accepted_anchor != source.work.execution_anchor
        || c.accepted_reservation != source.reservation
        || c.accepted_exec_round != source.work.exec_round
        || c.terms.resource_envelope != source.work.resource_envelope
    {
        return Err(invalid());
    }
    Ok(Some((c, source.version == crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION)))
}

fn absolute_clock(c: &Contract, elapsed: u64) -> io::Result<u64> {
    c.terms.origin_ms.checked_add(elapsed).ok_or_else(invalid)
}

fn accepting_clock(builder: &TransitionBuilder<'_>, point: &PalwBlockContextV2, c: &Contract) -> Result<u64, PalwStateV2Error> {
    let accepted = builder
        .extras
        .exec_carrier
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .filter(|r| r.block() == point.block)
        .ok_or_else(|| bad("missing authenticated carrier clock"))?;
    absolute_clock(c, accepted.inclusion_window().rate_clock_ms).map_err(bad)
}

fn write_clock(b: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, c: &Contract) -> Result<(), PalwStateV2Error> {
    let absolute = accepting_clock(b, point, c)?;
    let next = Clock {
        version: 1,
        profile: c.terms.profile,
        origin_ms: c.terms.origin_ms,
        block: point.block,
        elapsed_ms: absolute.checked_sub(c.terms.origin_ms).ok_or_else(|| bad("clock origin"))?,
    };
    let route = b.state.kernel_route.as_ref().ok_or_else(|| bad("missing route"))?;
    if let Some(raw) = route.aux.get(&(TABLE, CLOCK.to_vec())) {
        let previous: Clock = borsh::from_slice(raw).map_err(bad)?;
        if previous.version != 1
            || previous.profile != next.profile
            || previous.origin_ms != next.origin_ms
            || previous.elapsed_ms > next.elapsed_ms
        {
            return Err(bad("changed or backwards fast clock"));
        }
        if previous == next {
            return Ok(());
        }
    }
    b.write_kernel_row_encoded_v1(TABLE, CLOCK, Some(&next))
}

/// The clock is installed from the authenticated candidate before consumers
/// inspect the candidate state. Legacy states have no clock and remain untouched.
pub(super) fn begin_block(b: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    let previous = b.state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, CLOCK.to_vec())));
    let Some(raw) = previous else { return Ok(()) };
    let mut clock: Clock = borsh::from_slice(raw).map_err(bad)?;
    let accepted = b
        .extras
        .exec_carrier
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .filter(|r| r.block() == point.block)
        .ok_or_else(|| bad("missing fast clock carrier"))?;
    let elapsed = accepted.inclusion_window().rate_clock_ms;
    if clock.version != 1 || elapsed < clock.elapsed_ms {
        return Err(bad("fast clock moved backwards"));
    }
    clock.block = point.block;
    clock.elapsed_ms = elapsed;
    b.write_kernel_row_encoded_v1(TABLE, CLOCK, Some(&clock))
}

fn current_clock(state: &PalwChainStateV2, c: &Contract) -> io::Result<u64> {
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    let raw = route.aux.get(&(TABLE, CLOCK.to_vec())).ok_or_else(invalid)?;
    let clock: Clock = borsh::from_slice(raw)?;
    if clock.version != 1
        || clock.profile != c.terms.profile
        || clock.origin_ms != c.terms.origin_ms
        || clock.block == Hash64::default()
    {
        return Err(invalid());
    }
    absolute_clock(c, clock.elapsed_ms)
}

/// Called only after the signed Original, native source and funding reservation
/// have been accepted by the ordinary transition.
pub(super) fn retain_contract(
    b: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    claim: Hash64,
    registration: Hash64,
    terms: CycleTermsV1,
    court: crate::palw_tb1::winner_capacity::fast_court::FastCourtPolicyV1,
) -> Result<(), PalwStateV2Error> {
    terms.validate().map_err(bad)?;
    let signed = b.state.qf1_signed_local_registration(claim).ok_or_else(|| bad("missing signed native Court policy"))?;
    court
        .check_native_terms(
            signed.0,
            b.state.qf1_local_evidence_policy(claim).ok_or_else(|| bad("missing native opening quota"))?,
            b.state.qf1_split_filing_policy(claim).ok_or_else(|| bad("missing native split fee policy"))?,
            b.state.qf1_winner_service_rate(claim).map_err(bad)?.ok_or_else(|| bad("missing reserved native Court vector"))?,
        )
        .map_err(bad)?;
    if terms.court_policy != court.id() {
        return Err(bad("signed ms Court policy hash differs from adoption"));
    }
    let source = b.state.gc2_original_source(claim).map_err(bad)?.ok_or_else(|| bad("fast contract lost accepted native source"))?;
    let c = Contract {
        version: 1,
        claim,
        registration,
        original_block: point.block,
        accepted_reservation: source.reservation,
        accepted_anchor: source.work.execution_anchor,
        accepted_exec_round: source.work.exec_round,
        terms,
        service_phase: job_capacity::booked_phase(&b.state, &terms).map_err(bad)?,
        court,
    };
    let now = accepting_clock(b, point, &c)?;
    let calendar = terms.calendar().map_err(bad)?;
    if !(calendar.original_start_ms..=calendar.original_end_ms).contains(&now) {
        return Err(bad("Original outside its signed clock window"));
    }
    let route = b.state.kernel_route.as_ref().ok_or_else(|| bad("missing route"))?;
    if let Some(prior) = read::<Contract>(route, CONTRACT, claim).map_err(bad)? {
        return if prior == c { Ok(()) } else { Err(bad("changed original contract")) };
    }
    write_clock(b, point, &c)?;
    b.write_kernel_row_encoded_v1(TABLE, &key(CONTRACT, claim), Some(&c))?;
    checked_contract(b.state.kernel_route.as_ref().ok_or_else(|| bad("missing route"))?, claim)
        .map_err(bad)?
        .ok_or_else(|| bad("missing newly retained contract"))?;
    super::qf1_terminal_court::transfer_fast_expiry_ownership(b, claim)?;
    reserve_native_service(b, point, &c)?;
    Ok(())
}

fn add_service(
    a: crate::palw_tb1::winner_capacity::ServiceVector,
    b: crate::palw_tb1::winner_capacity::ServiceVector,
) -> io::Result<crate::palw_tb1::winner_capacity::ServiceVector> {
    Ok(crate::palw_tb1::winner_capacity::ServiceVector {
        compute_mass: a.compute_mass.checked_add(b.compute_mass).ok_or_else(invalid)?,
        transient_mass: a.transient_mass.checked_add(b.transient_mass).ok_or_else(invalid)?,
        verification_units: a.verification_units.checked_add(b.verification_units).ok_or_else(invalid)?,
    })
}
fn fits_service(used: crate::palw_tb1::winner_capacity::ServiceVector, cap: crate::palw_tb1::winner_capacity::ServiceVector) -> bool {
    used.compute_mass <= cap.compute_mass
        && used.transient_mass <= cap.transient_mass
        && used.verification_units <= cap.verification_units
}
fn reserve_native_service(b: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, c: &Contract) -> Result<(), PalwStateV2Error> {
    job_capacity::rekey(b, point, c)
}

pub(super) fn accept_final(
    b: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    source_subject: &crate::palw_security_certification_v1::Fow1CertificationSubjectV1,
    public: bool,
) -> Result<Option<super::qf1_terminal_court::PublicFinalReceipt>, PalwStateV2Error> {
    let claim = source_subject.source.claim;
    let subject = Hash64::from_bytes(*source_subject.id());
    let Some(route) = b.state.kernel_route.as_ref() else { return Ok(None) };
    let Some(c) = checked_contract(route, claim).map_err(bad)? else { return Ok(None) };
    if read::<Final>(route, FINAL, claim).map_err(bad)?.is_some()
        || read::<CourtTerminalReceiptV1>(route, TERMINAL, claim).map_err(bad)?.is_some()
    {
        return Err(bad("Final after terminal or duplicated"));
    }
    if !b.state.fast_final_original_paid(claim).map_err(bad)? {
        return Err(bad("Final requires the exact native Original payment in its accepted clock window"));
    }
    let now = accepting_clock(b, point, &c)?;
    // Native Final remains its own event. The public window starts only after
    // actual two-role approval and a separately authenticated supply receipt.
    let approval = b
        .state
        .final_review(claim)
        .map_err(bad)?
        .ok_or_else(|| bad("native Final requires the exact two independent approvals"))?;
    let source = b.state.gc2_original_source(claim).map_err(bad)?.ok_or_else(|| bad("native source missing"))?;
    if approval.receipt().profile != c.terms.profile
        || approval.receipt().claim != claim
        || approval.receipt().original_block != c.original_block
        || approval.receipt().work_key != source.subject.work_key
    {
        return Err(bad("native Final source differs from dual approval"));
    }
    // Compute both authorizations against the exact same immutable state.
    // A failed native cut cannot fall through to historical public intake.
    let cut = if public {
        Some(approval.public_cut(source_subject, point.daa_score).map_err(bad)?
            .ok_or_else(|| bad("native Final lacks its public owner or provisional award authority"))?)
    } else {
        None
    };
    b.write_kernel_row_encoded_v1(TABLE, &key(FINAL, claim), Some(&Final { block: point.block, subject, accepted_ms: now }))?;
    Ok(cut)
}

fn window_approval(
    route: &PalwKernelRouteStateV1, claim: Hash64, review: Option<&FinalReview<'_>>,
) -> io::Result<crate::palw_minimal_review_v1::MinimalProvisionalApprovalV1> {
    match review {
        Some(current) => current.approval_on(route, claim),
        None => super::minimal_review::approval_from_route(route, claim)?.ok_or_else(invalid),
    }
}

/// Reopen the exact dual approval and independently selected, paid material
/// receipts. A row with the right shape alone cannot start the public clock.
fn authenticated_public_window(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<Option<PublicWindowReceiptV1>> {
    authenticated_window_for(route, claim, None)
}
fn authenticated_window_for(
    route: &PalwKernelRouteStateV1, claim: Hash64, review: Option<&FinalReview<'_>>,
) -> io::Result<Option<PublicWindowReceiptV1>> {
    let Some(c) = checked_contract(route, claim)? else { return Ok(None) };
    let Some(w) = read::<PublicWindowReceiptV1>(route, PUBLIC_WINDOW, claim)? else { return Ok(None) };
    if !w.valid() || w.profile != c.terms.profile || w.claim != claim || w.original_block != c.original_block {
        return Err(invalid());
    }
    let approval = window_approval(route, claim, review)?;
    if approval.id() != w.approval || approval.profile != w.profile || approval.original_block != w.original_block {
        return Err(invalid());
    }
    let supply=super::minimal_review::authenticated_supply_from_route(route,claim)?.ok_or_else(invalid)?;
    if supply.id()!=w.supply || supply.approval!=w.approval || supply.opened!=w.opened || supply.opened_ms!=w.opened_ms {
        return Err(invalid());
    }
    Ok(Some(w))
}

/// Split headers carry DAA locators even when the original contract uses
/// RateClock. The retained start and first notice must both be authentic;
/// neither a stale DAA deadline nor an unverified window is a substitute.
pub(super) fn split_snapshot_clock(
    route: &PalwKernelRouteStateV1, claim: Hash64, opened_daa: u64, released: bool,
) -> io::Result<bool> {
    if !split_uses_rate_clock(route, claim) { return Ok(false); }
    let window = authenticated_public_window(route, claim)?.ok_or_else(invalid)?;
    let (block, accepted) = read::<(Hash64, u64)>(route, NOTICE, claim)?.ok_or_else(invalid)?;
    if block == Hash64::default() || !window.contains(accepted) || opened_daa < window.opened.daa_score
        || read::<PayloadReleaseReceiptV1>(route, RELEASE, claim)?.is_some() != released
    {
        return Err(invalid());
    }
    Ok(true)
}

pub(super) fn split_uses_rate_clock(route: &PalwKernelRouteStateV1, claim: Hash64) -> bool {
    route.aux.contains_key(&(TABLE, key(CONTRACT, claim)))
}

/// A split can exist only after public opening. Failure before opening
/// cannot authorize discarding paid parts.
pub(super) fn split_release_owner(k: &[u8], raw: Option<&[u8]>, block: Hash64) -> io::Result<Option<Hash64>> {
    let Some(id) = k.strip_prefix(RELEASE) else { return Ok(None) };
    let receipt: PayloadReleaseReceiptV1 = borsh::from_slice(raw.ok_or_else(invalid)?)?;
    if receipt.released_block != block || receipt.claim.as_byte_slice() != id { return Err(invalid()); }
    Ok(Some(receipt.claim))
}

/// Reopen the forward accepting time on either side of a reorg. A first
/// split part needs its own public turn; later parts may use the signed
/// filing tail only under the original timely notice.
pub(super) fn split_replay_clock(
    route: &PalwKernelRouteStateV1, claim: Hash64, delta: &PalwStateDeltaV2, first: bool,
) -> io::Result<bool> {
    let Some(c) = checked_contract(route, claim)? else { return Ok(false) };
    let window = authenticated_public_window(route, claim)?.ok_or_else(invalid)?;
    let mut clock = None;
    let mut turn = None;
    let mut notice = read::<(Hash64, u64)>(route, NOTICE, claim)?;
    let mut inserted = false;
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, new: Some(raw), .. } = entry else { continue };
        if k == CLOCK {
            clock = Some(borsh::from_slice::<Clock>(raw)?);
        } else if k == SERVICE_CURSOR {
            turn = Some(borsh::from_slice::<ServiceCursor>(raw)?);
        } else if k.strip_prefix(NOTICE).is_some_and(|id| id == claim.as_byte_slice()) {
            if !first || inserted { return Err(invalid()); }
            inserted = true;
            notice = Some(borsh::from_slice(raw)?);
        }
    }
    let clock = clock.ok_or_else(invalid)?;
    let now = absolute_clock(&c, clock.elapsed_ms)?;
    let turn = turn.ok_or_else(invalid)?;
    let (block, at) = notice.ok_or_else(invalid)?;
    if clock.block != delta.point.block || clock.profile != c.terms.profile || clock.origin_ms != c.terms.origin_ms
        || turn.claim != claim || turn.block != delta.point.block || turn.profile != c.terms.profile
        || owns_turn(&c, now)? != (true, turn.bucket) || block == Hash64::default() || !window.contains(at) || at > now
        || (inserted && (block, at) != (delta.point.block, now))
        || (first && !window.contains(now)) || now >= c.court.stages(window.opened_ms).map_err(|_| invalid())?.filing_end_ms
    {
        return Err(invalid());
    }
    Ok(true)
}

/// The ordinary material fold calls this only after the last required paid
/// opening and its native service receipt have been persisted in the same delta.
pub(super) fn open_native_supply_window(b:&mut TransitionBuilder<'_>,point:&PalwBlockContextV2,supply:&super::minimal_review::NativeSupplyStartV1)
    ->Result<(),PalwStateV2Error>{
    let route=b.state.kernel_route.as_ref().ok_or_else(||bad("missing supply route"))?;
    let c=checked_contract(route,supply.claim).map_err(bad)?.ok_or_else(||bad("supply has no original Court contract"))?;
    if read::<PublicWindowReceiptV1>(route,PUBLIC_WINDOW,supply.claim).map_err(bad)?.is_some()
        || super::minimal_review::authenticated_supply_from_route(route,supply.claim).map_err(bad)?.as_ref()!=Some(supply)
        || supply.opened!=*point || supply.opened_ms!=accepting_clock(b,point,&c)? {return Err(bad("duplicate or non-native supply start"));}
    let set=b.state.minimal_review_candidate_set(supply.claim).map_err(bad)?.ok_or_else(||bad("supply lost original review"))?;
    let window=PublicWindowReceiptV1 {version:1,profile:c.terms.profile,claim:supply.claim,original_block:c.original_block,
        approval:supply.approval,supply:supply.id(),clock_policy:set.policy.clock_policy,opened:*point,
        opened_ms:supply.opened_ms,closed_ms:supply.opened_ms.checked_add(crate::palw_fast_final600::PUBLIC_REFUTATION_WINDOW_MS)
            .ok_or_else(||bad("public six-hour window overflow"))?};
    if !window.valid(){return Err(bad("invalid exact six-hour window"));}
    b.write_kernel_row_encoded_v1(TABLE,&key(PUBLIC_WINDOW,supply.claim),Some(&window))
}

/// Historical proof components only; a live credit issuer additionally checks
/// current pins, native dual approval, payment and refutation state.
pub(super) fn confirmed_pair_from_route(
    route: &PalwKernelRouteStateV1, claim: Hash64,
) -> io::Result<Option<(CourtTerminalReceiptV1, PublicWindowReceiptV1)>> {
    let Some(contract) = checked_contract(route, claim)? else { return Ok(None) };
    let Some(terminal) = read::<CourtTerminalReceiptV1>(route, TERMINAL, claim)? else { return Ok(None) };
    let window = authenticated_public_window(route, claim)?.ok_or_else(invalid)?;
    if terminal.version != 2 || terminal.claim != claim || terminal.profile != contract.terms.profile
        || terminal.block == Hash64::default() || terminal.closed_ms < window.closed_ms
        || terminal.kind == CourtTerminalKindV1::ClosedUnresolved {
        return Err(invalid());
    }
    Ok((terminal.kind == CourtTerminalKindV1::ClosedVerified).then_some((terminal, window)))
}

pub(super) fn cycle_terms_from_route(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<Option<(CycleTermsV1, Hash64)>> {
    checked_contract(route, claim).map(|c| c.map(|c| (c.terms, c.registration)))
}
impl PalwChainStateV2 {
    /// Bounded live ms Court obligations. Legacy and TB1 reciprocal checks
    /// consume this load too, so they cannot reuse its native Mass.
    pub(crate) fn fast_court_reserved_service(&self) -> io::Result<(usize, crate::palw_tb1::winner_capacity::ServiceVector)> {
        let (mut count, mut used) = job_capacity::pending_load(self)?;
        let Some(route) = self.kernel_route.as_ref() else { return Ok((count, used)) };
        for ((_, k), raw) in route
            .aux
            .range((TABLE, ACTIVE_SERVICE.to_vec())..)
            .take_while(|((table, k), _)| *table == TABLE && k.starts_with(ACTIVE_SERVICE))
        {
            if k.len() != ACTIVE_SERVICE.len() + 64 || borsh::from_slice::<bool>(raw)? != true {
                return Err(invalid());
            }
            let claim = Hash64::from_bytes(k[ACTIVE_SERVICE.len()..].try_into().map_err(|_| invalid())?);
            let c = checked_contract(route, claim)?.ok_or_else(invalid)?;
            count = count.checked_add(1).ok_or_else(invalid)?;
            if count > usize::from(c.court.max_active_claims) || count > 256 {
                return Err(invalid());
            }
            used = add_service(used, c.court.per_turn)?;
            if !fits_service(used, c.court.aggregate_per_interval) {
                return Err(invalid());
            }
        }
        Ok((count, used))
    }

    pub(crate) fn fast_final_ms_duty_held(&self, claim: Hash64) -> io::Result<Option<bool>> {
        if !self.fast_final_contract_exists(claim)? {
            return Ok(None);
        }
        Ok(Some(self.fast_final_payload_release(claim)?.is_none()&&self.minimal_failed_review(claim)?.is_none()))
    }
    pub fn fast_public_window(&self, claim: Hash64) -> io::Result<Option<PublicWindowReceiptV1>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        authenticated_public_window(route, claim)
    }
    pub fn fast_payload_pins(&self, claim: Hash64) -> io::Result<Option<PayloadPinsV1>> {
        self.fast_payload_pins_for(claim, None)
    }
    fn fast_payload_pins_for(&self, claim: Hash64, review: Option<&FinalReview<'_>>) -> io::Result<Option<PayloadPinsV1>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(c) = checked_contract(route, claim)? else { return Ok(None) };
        let now = current_clock(self, &c)?;
        let public = authenticated_window_for(route, claim, review)?;
        let notice = read::<(Hash64, u64)>(route, NOTICE, claim)?;
        let stages = public.map(|w| c.court.stages(w.opened_ms)).transpose().map_err(|_| invalid())?;
        Ok(Some(PayloadPinsV1 {
            missing_public_window: public.is_none(),
            public_window_open: public.is_some_and(|w| now < w.closed_ms),
            timely_followup: notice.is_some() && stages.is_some_and(|s| now < s.filing_end_ms),
            unresolved_case_or_supply: self.qf1_material_obligation_open(claim),
            unfinished_split: self.qf1_split_open(claim),
            unavailable_evidence: self.qf1_opening_exhaustion(claim).is_some(),
            fault_collection: self.gc2_panel_fault_holds(claim).map_err(io::Error::other)?,
        }))
    }
    pub fn fast_court_window(&self, claim: Hash64) -> io::Result<Option<FastCourtWindowV1>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(c) = checked_contract(route, claim)? else { return Ok(None) };
        let window = self.fast_public_window(claim)?;
        let stages = window.map(|w| c.court.stages(w.opened_ms)).transpose().map_err(|_| invalid())?;
        Ok(Some(FastCourtWindowV1 {
            profile: c.terms.profile,
            selected_ms: current_clock(self, &c)?,
            opened_ms: window.map(|w| w.opened_ms),
            notice_end_ms: window.map(|w| w.closed_ms),
            data_end_ms: stages.map(|s| s.data_end_ms),
            replay_end_ms: stages.map(|s| s.replay_end_ms),
            filing_end_ms: stages.map(|s| s.filing_end_ms),
            service_target_ms: stages.map(|s| s.inclusion_end_ms),
            service_interval_ms: c.court.claim_service_interval_ms().map_err(|_| invalid())?,
            terminal: self.fast_final_court_terminal(claim)?.is_some()||self.minimal_failed_review(claim)?.is_some(),
            noticed: read::<(Hash64, u64)>(route, NOTICE, claim)?.is_some(),
            unresolved: self.qf1_unresolved_post_final_duty(claim),
        }))
    }
    /// Quotes use the selected RateClock; actual admission rechecks its own
    /// authenticated carrier clock in check_court_update.
    pub fn qf1_filing_open_at(&self, claim: Hash64, daa: u64) -> bool {
        match self.fast_court_window(claim) {
            Ok(Some(w)) => w.filing_open(),
            Ok(None) => self.qf1_filing_end(claim).is_some_and(|end| daa < end),
            Err(_) => false,
        }
    }
    pub fn qf1_hard_open_at(&self, claim: Hash64, daa: u64) -> bool {
        match self.fast_court_window(claim) {
            Ok(Some(w)) => w.hard_open(),
            Ok(None) => self.qf1_hard_end(claim).is_some_and(|end| daa < end),
            Err(_) => false,
        }
    }
    pub(crate) fn qf1_notice_open_at(&self, claim: Hash64, daa: u64) -> bool {
        match self.fast_court_window(claim) {
            Ok(Some(w)) => w.public_open(),
            Ok(None) => self.qf1_deadlines(claim).is_some_and(|c| daa <= c.notice_until),
            Err(_) => false,
        }
    }
    pub(crate) fn qf1_data_steps_fit_at(&self, claim: Hash64, daa: u64, steps: u64, legacy_interval: u64, legacy_end: u64) -> bool {
        match self.fast_court_window(claim) {
            Ok(Some(w)) => usize::try_from(steps).ok().is_some_and(|n| w.material_fits(n)),
            Ok(None) => steps.checked_mul(legacy_interval).and_then(|n| daa.checked_add(n)).is_some_and(|end| end < legacy_end),
            Err(_) => false,
        }
    }
    pub(crate) fn qf1_case_window_open_at(&self, claim: Hash64, legacy_end: u64, daa: u64) -> bool {
        match self.fast_court_window(claim) {
            Ok(Some(w)) => w.hard_open(),
            Ok(None) => daa < legacy_end,
            Err(_) => false,
        }
    }
    pub fn fast_final_cycle_terms(&self, claim: Hash64) -> io::Result<Option<(CycleTermsV1, Hash64)>> {
        self.kernel_route.as_ref().map_or(Ok(None), |r| checked_contract(r, claim).map(|c| c.map(|c| (c.terms, c.registration))))
    }
    pub fn fast_final_contract_exists(&self, claim: Hash64) -> io::Result<bool> {
        self.kernel_route.as_ref().map_or(Ok(false), |r| checked_contract(r, claim).map(|c| c.is_some()))
    }

    /// Historical origin for source-before-issuance confirmation. The caller
    /// must separately require its current Court closure and confirmed Work.
    pub fn minimal_native_final_receipt(&self,claim:Hash64)->io::Result<Option<VerifiedMinimalFinalV1>> {
        let _operation = crate::pq_accounts::auth_limits::rechecks::operation();
        let Some(route)=self.kernel_route.as_ref() else{return Ok(None)};
        let Some(c)=checked_contract(route,claim)? else{return Ok(None)};
        let Some(finality)=read::<Final>(route,FINAL,claim)? else{return Ok(None)};
        let approval=self.final_review(claim)?.ok_or_else(invalid)?;
        validate_claim_snapshot_for(route,claim,Some(&approval))?;
        let source=self.gc2_original_source(claim)?.ok_or_else(invalid)?;
        let public=self.fow1_public_final_receipt(&finality.subject.as_bytes()).ok_or_else(invalid)?;
        if approval.receipt().claim!=claim || approval.receipt().profile!=c.terms.profile
            ||approval.receipt().original_block!=c.original_block ||source.original_block!=c.original_block
            ||approval.receipt().work_key!=source.subject.work_key ||approval.receipt().registration_id!=c.registration
            ||self.qf1_post_final_subject(claim)!=Some(finality.subject)
            ||self.gc2_final_attempt_owner(source.subject.attempt)?!=Some(finality.subject)
            ||public.claim!=claim ||public.approval!=approval.receipt().accepted.block
            ||self.last_point().is_none_or(|p|public.final_daa>p.daa_score) {
            return Err(invalid())
        }
        Ok(Some(VerifiedMinimalFinalV1{claim,profile:c.terms.profile,original:c.original_block,
            registration:c.registration,approval:approval.receipt().id(),work:source.subject.work_key,
            attempt:source.subject.attempt,finality}))
    }

    pub fn fast_final_court_terminal(&self, claim: Hash64) -> io::Result<Option<CourtTerminalReceiptV1>> {
        self.fast_final_court_terminal_for(claim, None)
    }
    pub(super) fn fast_final_court_terminal_for(
        &self, claim: Hash64, review: Option<&FinalReview<'_>>,
    ) -> io::Result<Option<CourtTerminalReceiptV1>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(c) = checked_contract(route, claim)? else { return Ok(None) };
        let terminal = read::<CourtTerminalReceiptV1>(route, TERMINAL, claim)?;
        if let Some(t) = terminal {
            let window = authenticated_window_for(route, claim, review)?.ok_or_else(invalid)?;
            if t.version != 2
                || t.claim != claim
                || t.profile != c.terms.profile
                || t.block == Hash64::default()
                || t.closed_ms < window.closed_ms
                || t.kind == CourtTerminalKindV1::ClosedUnresolved
            {
                return Err(invalid());
            }
        }
        Ok(terminal)
    }
    pub fn fast_final_payload_release(&self, claim: Hash64) -> io::Result<Option<PayloadReleaseReceiptV1>> {
        let _operation = crate::pq_accounts::auth_limits::rechecks::operation();
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(c) = checked_contract(route, claim)? else { return Ok(None) };
        let release = read::<PayloadReleaseReceiptV1>(route, RELEASE, claim)?;
        if let Some(r) = release {
            let window = self.fast_public_window(claim)?.ok_or_else(invalid)?;
            if r.version != 3
                || r.claim != claim
                || r.profile != c.terms.profile
                || r.registration != c.registration
                || r.original_block != c.original_block
                || Some(r.terminal) != self.fast_final_court_terminal(claim)?
                || r.public_window != window.id()?
                || r.public_window_opened_ms != window.opened_ms
                || r.public_window_closed_ms != window.closed_ms
                || r.released_ms < window.closed_ms
                || r.released_ms < r.terminal.closed_ms
                || r.released_block == Hash64::default()
                || r.compact_obligations_root == Hash64::default()
                || r.pins_at_release.required()
                || self.fast_payload_pins(claim)?.is_none_or(|p| p.required())
                || (r.financial_disposition == FinancialDispositionV1::NoIssuedAward && r.original_issued_sompi != 0)
            {
                return Err(invalid());
            }
        }
        Ok(release)
    }
    pub(crate) fn fast_final_original_paid(&self, claim: Hash64) -> io::Result<bool> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(true) };
        let Some(c) = checked_contract(route, claim)? else { return Ok(true) };
        let Some(offer) = self.fast_cycle_offer_for_terms(&c.terms)? else { return Ok(false) };
        self.fast_job_original_payment_matches(offer.id(), claim)
    }

    /// The result is conservative on corruption or a missing certified clock.
    /// Callers check consumed permits first so expiry cannot unspend a receipt.
    pub(crate) fn fast_final_new_effects_allowed(&self, claim: Hash64) -> bool {
        self.fast_final_new_effects_checked(claim).unwrap_or(false)
    }

    /// Monetary consumers also enforce their own signed Work/depth maturity
    /// and one-time accounting. Court completion is necessary, not sufficient.
    pub(crate) fn fast_final_new_effects_checked(&self, claim: Hash64) -> io::Result<bool> {
        self.fast_final_confirmation_allowed(claim)
    }

    /// RFC-0015: a work contributes only after its authenticated six-hour window
    /// and timely duties close. Its own economic maturity is intentionally absent:
    /// requiring it here would make later confirmation works wait on one another.
    pub(crate) fn fast_final_confirmation_allowed(&self, claim: Hash64) -> io::Result<bool> {
        let _operation = crate::pq_accounts::auth_limits::rechecks::operation();
        if !self.fast_final_contract_exists(claim)? {
            return Ok(true);
        }
        if !self.fast_final_original_paid(claim)? {
            return Ok(false);
        }
        let Some(review) = self.final_review(claim)? else { return Ok(false) };
        // A ClosedVerified terminal is stricter than the provisional
        // predicate's absent-or-verified terminal. Authenticate it once.
        Ok(!self.qf1_has_valid_refutation(claim)
            && self.fast_final_court_terminal_for(claim, Some(&review))?
                .is_some_and(|terminal| terminal.kind == CourtTerminalKindV1::ClosedVerified)
            && self.fast_payload_pins_for(claim, Some(&review))?.is_some_and(|pins| !pins.required())
            && self.fast_final_disputes_clear(claim))
    }
}

/// Additional absolute ceiling for native Court updates. Existing source,
/// signature, DAA and funding checks are still required by the ordinary route.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
struct ServiceCursor {
    profile: Hash64,
    bucket: u64,
    claim: Hash64,
    block: Hash64,
}
fn owns_turn(c: &Contract, now: u64) -> io::Result<(bool, u64)> {
    let elapsed = now.checked_sub(c.terms.origin_ms).ok_or_else(invalid)?;
    let bucket = elapsed.checked_div(c.court.service_interval_ms).ok_or_else(invalid)?;
    let phases = u64::from(c.court.max_active_claims);
    Ok((bucket % phases == u64::from(c.service_phase), bucket))
}
/// A native marker is assigned to one ms phase and may be consumed once. The
/// actual carrier clock is rechecked after a quote and before any Court write.
pub(super) fn reserve_court_turn(
    b: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    claim: Hash64,
) -> Result<bool, PalwStateV2Error> {
    let Some(route) = b.state.kernel_route.as_ref() else { return Ok(false) };
    let Some(c) = checked_contract(route, claim).map_err(bad)? else { return Ok(false) };
    let now = accepting_clock(b, point, &c)?;
    let (ours, bucket) = owns_turn(&c, now).map_err(bad)?;
    if !ours || read::<bool>(route, ACTIVE_SERVICE, claim).map_err(bad)? != Some(true) {
        return Err(bad("native Court marker outside its ms reservation"));
    }
    if let Some(raw) = route.aux.get(&(TABLE, SERVICE_CURSOR.to_vec())) {
        let old: ServiceCursor = borsh::from_slice(raw).map_err(bad)?;
        if old.profile != c.terms.profile || old.bucket >= bucket {
            return Err(bad("native ms Court marker already consumed or regressed"));
        }
    }
    b.write_kernel_row_encoded_v1(
        TABLE,
        SERVICE_CURSOR,
        Some(&ServiceCursor { profile: c.terms.profile, bucket, claim, block: point.block }),
    )?;
    Ok(true)
}
impl PalwChainStateV2 {
    pub(crate) fn fast_court_marker_available(&self, claim: Hash64) -> io::Result<Option<bool>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(c) = checked_contract(route, claim)? else { return Ok(None) };
        let now = current_clock(self, &c)?;
        let (ours, bucket) = owns_turn(&c, now)?;
        let prior = route.aux.get(&(TABLE, SERVICE_CURSOR.to_vec())).map(|raw| borsh::from_slice::<ServiceCursor>(raw)).transpose()?;
        Ok(Some(
            ours && read::<bool>(route, ACTIVE_SERVICE, claim)? == Some(true)
                && prior.is_none_or(|p| p.profile == c.terms.profile && p.bucket < bucket),
        ))
    }
}

pub(super) fn check_court_update(
    b: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    claim: Hash64,
    first_notice: bool,
) -> Result<(), PalwStateV2Error> {
    let Some(route) = b.state.kernel_route.as_ref() else { return Ok(()) };
    let Some(c) = checked_contract(route, claim).map_err(bad)? else { return Ok(()) };
    let now = accepting_clock(b, point, &c)?;
    if read::<CourtTerminalReceiptV1>(route, TERMINAL, claim).map_err(bad)?.is_some() {
        return Err(bad("Court update after resolved terminal"));
    }
    let window = b
        .state
        .fast_public_window(claim)
        .map_err(bad)?
        .ok_or_else(|| bad("public opportunity has not started from dual approval and authenticated supply"))?;
    let prior = read::<(Hash64, u64)>(route, NOTICE, claim).map_err(bad)?;
    if first_notice {
        if prior.is_none() {
            if !window.contains(now) {
                return Err(bad("first qualified notice outside the public window"));
            }
            b.write_kernel_row_encoded_v1(TABLE, &key(NOTICE, claim), Some(&(point.block, now)))?;
        } else if now >= c.court.stages(window.opened_ms).map_err(bad)?.filing_end_ms {
            return Err(bad("follow-up filing outside its original qualified notice budget"));
        }
    } else if !window.contains(now) && prior.is_none() {
        return Err(bad("continuation has no timely accepted public notice"));
    }
    Ok(())
}
/// DAA service records retain their original accounting, but only an actual
/// attributed opportunity before the signed absolute Court end can settle.
pub(super) fn supplier_assessment_open(
    b: &TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    claim: Hash64,
) -> Result<bool, PalwStateV2Error> {
    let Some(route) = b.state.kernel_route.as_ref() else { return Ok(true) };
    let Some(c) = checked_contract(route, claim).map_err(bad)? else { return Ok(true) };
    let _ = accepting_clock(b, point, &c)?;
    // The old attribution proof names DAA opportunities. Only a separately
    // authenticated ms opportunity may settle a new ms supplier obligation.
    Ok(false)
}

pub(super) fn check_replayed_certification(state: &PalwChainStateV2, claim: Hash64) -> io::Result<()> {
    if !state.fast_final_confirmation_allowed(claim)? {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied,
            "minimal review credit requires its closed six-hour window and resolved timely duties"));
    }
    Ok(())
}
pub(super) fn check_new_certification(
    b: &TransitionBuilder<'_>,
    _: &PalwBlockContextV2,
    claim: Hash64,
) -> Result<(), PalwStateV2Error> {
    check_replayed_certification(&b.state, claim).map_err(bad)
}

/// Private constructor: the Court checks the original payment, current
/// Final, two-role review, pins, disputes, terminal and window on one view.
pub(super) struct VerifiedClose {
    terminal: CourtTerminalReceiptV1,
    window: PublicWindowReceiptV1,
}
impl VerifiedClose {
    pub(super) fn claim(&self) -> Hash64 { self.terminal.claim }
    pub(super) fn window(&self) -> PublicWindowReceiptV1 { self.window }
    pub(super) fn check_written(&self, state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
        let route = state.kernel_route.as_ref().ok_or_else(|| bad("missing closed route"))?;
        if read::<CourtTerminalReceiptV1>(route, TERMINAL, self.claim()).map_err(bad)? != Some(self.terminal)
            || read::<PublicWindowReceiptV1>(route, PUBLIC_WINDOW, self.claim()).map_err(bad)? != Some(self.window)
        {
            return Err(bad("credit write differs from the selected Court closure"));
        }
        Ok(())
    }
}

enum SweepPlan {
    NoWindow,
    Pending,
    Release {
        window: PublicWindowReceiptV1,
        pins: PayloadPinsV1,
        terminal: CourtTerminalReceiptV1,
        write_terminal: bool,
        credit: Option<super::gc2_certification::CreditWrite>,
    },
}

fn plan_sweep(b: &TransitionBuilder<'_>, point: &PalwBlockContextV2, c: &Contract, now: u64) -> Result<SweepPlan, PalwStateV2Error> {
    let claim = c.claim;
    let route = b.state.kernel_route.as_ref().ok_or_else(|| bad("missing sweep route"))?;
    let Some(window) = b.state.fast_public_window(claim).map_err(bad)? else { return Ok(SweepPlan::NoWindow) };
    let pins = b.state.fast_payload_pins(claim).map_err(bad)?.ok_or_else(|| bad("missing active pins"))?;
    if pins.required() { return Ok(SweepPlan::Pending); }
    let refuted = b.state.qf1_has_valid_refutation(claim);
    let verified = b.state.fast_final_original_paid(claim).map_err(bad)?
        && read::<Final>(route, FINAL, claim).map_err(bad)?.is_some()
        && b.state.fast_final_verified_evidence(claim);
    if !refuted && !verified { return Ok(SweepPlan::Pending); }
    let prior = read::<CourtTerminalReceiptV1>(route, TERMINAL, claim).map_err(bad)?;
    let terminal = prior.unwrap_or(CourtTerminalReceiptV1 {
        version: 2, claim, profile: c.terms.profile, block: point.block, closed_ms: now,
        kind: if refuted { CourtTerminalKindV1::ClosedRefuted } else { CourtTerminalKindV1::ClosedVerified },
    });
    let credit = if terminal.kind == CourtTerminalKindV1::ClosedVerified {
        if !verified || refuted || terminal.version != 2 || terminal.claim != claim || terminal.profile != c.terms.profile
            || terminal.block == Hash64::default() || terminal.closed_ms < window.closed_ms {
            return Err(bad("invalid verified terminal for Court credit"));
        }
        Some(super::gc2_certification::prepare_closed(b, point, VerifiedClose { terminal, window })?)
    } else { None };
    Ok(SweepPlan::Release { window, pins, terminal, write_terminal: prior.is_none(), credit })
}

/// Complete only after the full public opportunity and every timely obligation.
/// No elapsed clock abandons a case, creates a refutation, or releases its payload.
pub(super) fn sweep(b: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    let claims: Vec<Hash64> = match b.state.kernel_route.as_ref() {
        None => return Ok(()),
        Some(route) => {
            let mut ids = Vec::new();
            for ((_, k), raw) in
                route.aux.range((TABLE, ACTIVE_STOCK.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(ACTIVE_STOCK))
            {
                if ids.len() >= MAX_ACTIVE_SCAN || !borsh::from_slice::<bool>(raw).map_err(bad)? {
                    return Err(bad("invalid bounded active obligations"));
                }
                ids.push(Hash64::from_bytes(k[ACTIVE_STOCK.len()..].try_into().map_err(bad)?));
            }
            ids
        }
    };
    for claim in claims {
        let _operation = crate::pq_accounts::auth_limits::rechecks::operation();
        let route = b.state.kernel_route.as_ref().ok_or_else(|| bad("missing route"))?;
        let c = checked_contract(route, claim).map_err(bad)?.ok_or_else(|| bad("orphan active obligation"))?;
        let now = accepting_clock(b, point, &c)?;
        let plan = b.state.with_final_reads(|| plan_sweep(b, point, &c, now))?;
        let (window, pins, terminal, write_terminal, credit) = match plan {
            SweepPlan::NoWindow => {
                if super::minimal_review::close_failed(b,point,claim,now)? {
                    b.write_kernel_row(TABLE,key(ACTIVE_SERVICE,claim),None)?;
                    b.write_kernel_row(TABLE,key(ACTIVE_STOCK,claim),None)?;
                    super::qf1_terminal_court::release_fast_winner_material(b,claim,point)?;
                }
                continue;
            }
            SweepPlan::Pending => continue,
            SweepPlan::Release { window, pins, terminal, write_terminal, credit } =>
                (window, pins, terminal, write_terminal, credit),
        };
        if write_terminal {
            b.write_kernel_row_encoded_v1(TABLE, &key(TERMINAL, claim), Some(&terminal))?;
            b.write_kernel_row(TABLE, key(ACTIVE_SERVICE, claim), None)?;
        }
        if let Some(credit) = credit {
            if !credit.apply(b)? { continue; }
        }
        let source = b.state.gc2_original_source(claim).map_err(bad)?.ok_or_else(|| bad("release lost original source"))?;
        let award = b.state.moe3_award_receipt(claim);
        let funding = b.state.moe3_issued_funding(claim);
        let (financial_disposition, original_issued_sompi) = match (&award, &funding) {
            (None, None) => (FinancialDispositionV1::NoIssuedAward, 0),
            (Some(award), Some(funding)) => {
                award.check_conservation().map_err(bad)?;
                if award.reservation != source.reservation
                    || award.work != source.subject.work_key
                    || funding.output_value < super::moe3_award::minimal_review::issued(
                        b.state.kernel_route.as_ref().ok_or_else(||bad("release lost issuance route"))?,claim,award).map_err(bad)?
                {
                    return Err(bad("release custody differs from original source"));
                }
                (FinancialDispositionV1::PreserveIssuedCustody, funding.output_value)
            }
            _ => return Err(bad("incomplete issued custody at release")),
        };
        let root = digest(
            b"MISAKA/PALW/minimal-review/closed-obligations/v1",
            &(c, window, terminal, pins, source, award, funding, b.state.state_root()),
        )
        .map_err(bad)?;
        let release = PayloadReleaseReceiptV1 {
            version: 3,
            claim,
            profile: c.terms.profile,
            registration: c.registration,
            original_block: c.original_block,
            terminal,
            public_window: window.id().map_err(bad)?,
            public_window_opened_ms: window.opened_ms,
            public_window_closed_ms: window.closed_ms,
            pins_at_release: pins,
            released_block: point.block,
            released_ms: now,
            compact_obligations_root: root,
            financial_disposition,
            original_issued_sompi,
        };
        b.write_kernel_row_encoded_v1(TABLE, &key(RELEASE, claim), Some(&release))?;
        super::minimal_review::release_role_lots(b,claim)?;
        b.write_kernel_row(TABLE, key(ACTIVE_STOCK, claim), None)?;
        super::qf1_terminal_court::release_fast_winner_material(b, claim, point)?;
    }
    Ok(())
}

/// A completed selected state must carry the exact clock of its own block.
/// During a transition LastPoint is deliberately written after all consumers;
/// those consumers read the authenticated clock installed by begin_block.
pub(super) fn validate_completed_state(state: &PalwChainStateV2) -> io::Result<()> {
    state.fast_court_reserved_service()?;
    state.fast_court_reserved_stock()?;
    let Some(route) = state.kernel_route.as_ref() else { return Ok(()) };
    for ((table,k),_) in route.aux.range((TABLE,PUBLIC_WINDOW.to_vec())..) {
        if *table!=TABLE || !k.starts_with(PUBLIC_WINDOW){break;}
        let claim=Hash64::from_bytes(k[PUBLIC_WINDOW.len()..].try_into().map_err(|_|invalid())?);
        authenticated_public_window(route,claim)?.ok_or_else(invalid)?;
    }
    if let Some(raw) = route.aux.get(&(TABLE, CLOCK.to_vec())) {
        let clock: Clock = borsh::from_slice(raw)?;
        if state.last_point().map(|p| p.block) != Some(clock.block)
            || state.selected_rate_clock_ms()?.is_some_and(|elapsed| elapsed != clock.elapsed_ms)
        {
            return Err(invalid());
        }
    }
    Ok(())
}

/// Fast terminals and contracts are append-only in the forward journal. Undo
/// applies the exact same journal backwards; it cannot overwrite a terminal or
/// silently discard the clock/index half of a transition.
pub(super) fn check_delta(state: &PalwChainStateV2, delta: &PalwStateDeltaV2, revert: bool) -> Result<(), PalwStateV2Error> {
    let mut changed = false;
    if !revert { check_supplier_parent(state, delta)?; }
    let mut public_final = None;
    let mut native_final = None;
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if let Some(raw) = k.strip_prefix(super::qf1_terminal_court::POST_FINAL_SUBJECT.as_slice()) {
            let claim = Hash64::from_bytes(raw.try_into().map_err(bad)?);
            if state.fast_final_contract_exists(claim).map_err(bad)? {
                let subject: Hash64 = borsh::from_slice(new.as_ref().ok_or_else(|| bad("removed Final subject"))?).map_err(bad)?;
                if public_final.replace((claim, subject)).is_some() {
                    return Err(bad("duplicate minimal Final subject"));
                }
            }
        }
        if !k.starts_with(b"fast600/") {
            continue;
        }
        changed = true;
        if job_capacity::owns(k) {
            job_capacity::check_delta(k, old, new)?;
        } else if material::owns(k) {
            material::check_delta(k, old, new)?;
        } else if k == SERVICE_CURSOR {
            let next: ServiceCursor = borsh::from_slice(new.as_ref().ok_or_else(|| bad("removed ms Court cursor"))?).map_err(bad)?;
            if next.block != delta.point.block {
                return Err(bad("ms Court cursor accepting block mismatch"));
            }
            if let Some(raw) = old {
                let old: ServiceCursor = borsh::from_slice(raw).map_err(bad)?;
                if old.profile != next.profile || old.bucket >= next.bucket {
                    return Err(bad("ms Court cursor regression"));
                }
            }
        } else if k == CLOCK {
            let next: Clock = borsh::from_slice(new.as_ref().ok_or_else(|| bad("removed fast clock"))?).map_err(bad)?;
            if next.version != 1
                || next.block != delta.point.block
                || next.profile == Hash64::default()
                || next.origin_ms.checked_add(next.elapsed_ms).is_none()
            {
                return Err(bad("fast clock differs from accepting point"));
            }
            if let Some(old) = old {
                let prior: Clock = borsh::from_slice(old).map_err(bad)?;
                if prior.version != next.version
                    || prior.profile != next.profile
                    || prior.origin_ms != next.origin_ms
                    || prior.elapsed_ms > next.elapsed_ms
                {
                    return Err(bad("changed or reversed fast clock journal"));
                }
            }
        } else if [CONTRACT, FINAL, TERMINAL, RELEASE, PUBLIC_WINDOW, NOTICE].iter().any(|p| k.starts_with(p)) {
            if old.is_some() || new.is_none() {
                return Err(bad("overwritten immutable fast Court row"));
            }
            if let Some(raw) = k.strip_prefix(FINAL) {
                let claim = Hash64::from_bytes(raw.try_into().map_err(bad)?);
                let row: Final = borsh::from_slice(new.as_ref().ok_or_else(|| bad("removed native Final"))?).map_err(bad)?;
                if row.block != delta.point.block || native_final.replace((claim, row.subject)).is_some() {
                    return Err(bad("duplicate or misplaced native Final"));
                }
            }
        } else if k.starts_with(ACTIVE_SERVICE) || k.starts_with(ACTIVE_STOCK) {
            if old.is_some() == new.is_some() {
                return Err(bad("due index is neither inserted nor consumed"));
            }
        } else {
            return Err(bad("unknown fast Court journal row"));
        }
    }
    if native_final != public_final {
        return Err(bad("native Final and selected public subject must replay together"));
    }
    if changed || state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, CLOCK.to_vec()))) {
        validate_completed_state(state).map_err(bad)?;
        // The parent or child scope is authenticated by the ordinary delta
        // root check. Checking it here also rejects detached local row edits.
        if revert && state.last_point().map(|p| p.block) != Some(delta.point.block) {
            return Err(bad("fast Court undo does not start at its accepting point"));
        }
    }
    Ok(())
}

fn selected_final(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<Option<Final>> {
    let finality = read::<Final>(route, FINAL, claim)?;
    let selected = read::<Hash64>(route, super::qf1_terminal_court::POST_FINAL_SUBJECT, claim)?;
    if selected != finality.map(|f| f.subject) {
        return Err(invalid());
    }
    Ok(finality)
}

// Read-only cross-check for the already issued reward. This grants no
// approval and cannot replace minimal_native_final_receipt at issuance.
pub(super) fn retained_final_position(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<Option<(Hash64, Hash64)>> {
    Ok(selected_final(route, claim)?.map(|f| (f.block, f.subject)))
}

fn validate_supplier_reservations(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<()> {
    use super::qf1_terminal_court::{MATERIAL_PENDING, supplier_inputs};
    if !supplier_inputs::minimal_source(route, claim)? {
        return Ok(());
    }
    let pending = read::<u64>(route, MATERIAL_PENDING, claim)?.ok_or_else(invalid)?;
    let active = read::<bool>(route, ACTIVE_STOCK, claim)? == Some(true);
    if pending != 0 && !active {
        return Err(invalid());
    }
    supplier_inputs::pair(route, claim, active)?;
    Ok(())
}

fn validate_claim_snapshot(route: &PalwKernelRouteStateV1, claim: Hash64) -> io::Result<()> {
    validate_claim_snapshot_for(route, claim, None)
}
fn validate_claim_snapshot_for(
    route: &PalwKernelRouteStateV1, claim: Hash64, review: Option<&FinalReview<'_>>,
) -> io::Result<()> {
    let _operation = crate::pq_accounts::auth_limits::rechecks::operation();
    let c = checked_contract(route, claim)?.ok_or_else(invalid)?;
    let clock: Clock = borsh::from_slice(route.aux.get(&(TABLE, CLOCK.to_vec())).ok_or_else(invalid)?)?;
    if clock.profile != c.terms.profile || clock.origin_ms != c.terms.origin_ms {
        return Err(invalid());
    }
    let now = absolute_clock(&c, clock.elapsed_ms)?;
    let finality = selected_final(route, claim)?;
    if let Some(f) = finality {
        let approval = window_approval(route, claim, review)?;
        let public = read::<super::qf1_terminal_court::PublicFinalReceipt>(
            route, super::qf1_terminal_court::PUBLIC_FINAL, f.subject,
        )?.ok_or_else(invalid)?;
        if approval.profile != c.terms.profile || approval.claim != claim || approval.original_block != c.original_block
            || public.claim != claim || public.approval != approval.accepted.block
            || public.duty != approval.allocations[0].as_bytes() || public.final_daa < approval.accepted.daa_score
        {
            return Err(invalid());
        }
    }
    if finality.is_some_and(|f| {
        f.accepted_ms < c.terms.cycle_start_ms || f.accepted_ms > now || [f.block, f.subject].contains(&Hash64::default())
    }) {
        return Err(invalid());
    }
    let window = authenticated_window_for(route, claim, review)?;
    if let Some(w) = window {
        if !w.valid() || w.claim != claim || w.profile != c.terms.profile || w.original_block != c.original_block || w.opened_ms > now
        {
            return Err(invalid());
        }
    }
    if let Some((block, accepted)) = read::<(Hash64, u64)>(route, NOTICE, claim)? {
        if block == Hash64::default() || accepted > now || window.is_none_or(|w| !w.contains(accepted)) {
            return Err(invalid());
        }
    }
    let terminal = read::<CourtTerminalReceiptV1>(route, TERMINAL, claim)?;
    if let Some(t) = terminal {
        if t.version != 2
            || t.claim != claim
            || t.profile != c.terms.profile
            || t.block == Hash64::default()
            || t.closed_ms > now
            || window.is_none_or(|w| t.closed_ms < w.closed_ms)
            || t.kind == CourtTerminalKindV1::ClosedUnresolved
            || (t.kind == CourtTerminalKindV1::ClosedVerified && finality.is_none())
        {
            return Err(invalid());
        }
    }
    let release = read::<PayloadReleaseReceiptV1>(route, RELEASE, claim)?;
    let failed=super::minimal_review::failure_from_route(route,claim)?;
    if failed.is_some()&&(window.is_some()||terminal.is_some()||release.is_some()) {return Err(invalid())}
    if read::<bool>(route, ACTIVE_SERVICE, claim)? != (terminal.is_none()&&failed.is_none()).then_some(true)
        || read::<bool>(route, ACTIVE_STOCK, claim)? != (release.is_none()&&failed.is_none()).then_some(true)
    {
        return Err(invalid());
    }
    validate_supplier_reservations(route, claim)?;
    if let Some(r) = release {
        let w = window.ok_or_else(invalid)?;
        if r.version != 3
            || r.claim != claim
            || r.profile != c.terms.profile
            || r.registration != c.registration
            || r.original_block != c.original_block
            || terminal != Some(r.terminal)
            || r.public_window != w.id()?
            || r.public_window_opened_ms != w.opened_ms
            || r.public_window_closed_ms != w.closed_ms
            || r.released_ms < w.closed_ms
            || r.released_ms < r.terminal.closed_ms
            || r.released_ms > now
            || r.compact_obligations_root == Hash64::default()
            || r.pins_at_release.required()
            || (r.financial_disposition == FinancialDispositionV1::NoIssuedAward && r.original_issued_sompi != 0)
            || r.released_block == Hash64::default()
        {
            return Err(invalid());
        }
    }
    Ok(())
}

/// Check only touched claims on journal replay; snapshots use the full scanner.
/// This keeps ordinary block replay proportional to its reserved delta size.
pub(super) fn finish_delta(state: &PalwChainStateV2, delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    validate_completed_state(state).map_err(bad)?;
    state.fast_court_reserved_service().map_err(bad)?;
    let Some(route) = state.kernel_route.as_ref() else { return Ok(()) };
    material::finish_delta(route, delta).map_err(bad)?;
    job_capacity::finish_delta(state, delta).map_err(bad)?;
    let mut supplier_claims = std::collections::BTreeSet::new();
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        material::history::check_assignment(route, k, delta.point.block).map_err(bad)?;
        let touched = super::qf1_terminal_court::supplier_inputs::touched(k, old.as_deref(), new.as_deref()).map_err(bad)?;
        supplier_claims.extend(touched.into_iter().flatten());
        let claim = if let Some(p) =
            [CONTRACT, FINAL, TERMINAL, RELEASE, PUBLIC_WINDOW, NOTICE, ACTIVE_SERVICE, ACTIVE_STOCK].iter().find(|p| k.starts_with(p))
        {
            Some(Hash64::from_bytes(k[p.len()..].try_into().map_err(bad)?))
        } else {
            None
        };
        if let Some(claim) = claim {
            if read::<Contract>(route, CONTRACT, claim).map_err(bad)?.is_some() {
                validate_claim_snapshot(route, claim).map_err(bad)?;
                if k.starts_with(CONTRACT) && old.is_none() {
                    material::history::check_initial(route, claim).map_err(bad)?;
                }
            } else if [FINAL, TERMINAL, RELEASE, PUBLIC_WINDOW, NOTICE, ACTIVE_SERVICE, ACTIVE_STOCK]
                .iter()
                .any(|p| route.aux.contains_key(&(TABLE, key(p, claim))))
            {
                return Err(bad("orphan fast claim after replay"));
            }
        }
    }
    for claim in supplier_claims {
        if route.aux.contains_key(&(TABLE, key(CONTRACT, claim))) {
            validate_supplier_reservations(route, claim).map_err(bad)?;
        }
    }
    Ok(())
}

pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    job_capacity::validate_snapshot(route)?;
    material::validate_snapshot(route)?;
    if let Some(raw) = route.aux.get(&(TABLE, SERVICE_CURSOR.to_vec())) {
        let cursor: ServiceCursor = borsh::from_slice(raw)?;
        let c = checked_contract(route, cursor.claim)?.ok_or_else(invalid)?;
        if cursor.profile != c.terms.profile || cursor.block == Hash64::default() {
            return Err(invalid());
        }
    }
    if let Some(raw) = route.aux.get(&(TABLE, CLOCK.to_vec())) {
        let clock: Clock = borsh::from_slice(raw)?;
        if clock.version != 1
            || clock.profile == Hash64::default()
            || clock.block == Hash64::default()
            || clock.origin_ms.checked_add(clock.elapsed_ms).is_none()
        {
            return Err(invalid());
        }
    }
    for prefix in [CONTRACT, FINAL, TERMINAL, RELEASE, PUBLIC_WINDOW, NOTICE, ACTIVE_SERVICE, ACTIVE_STOCK] {
        for ((_, k), _) in
            route.aux.range((TABLE, prefix.to_vec())..).take_while(|((table, k), _)| *table == TABLE && k.starts_with(prefix))
        {
            let claim = Hash64::from_bytes(k[prefix.len()..].try_into().map_err(|_| invalid())?);
            validate_claim_snapshot(route, claim)?;
        }
    }
    Ok(())
}

pub(super) fn scan<R: io::Read>(
    k: &[u8],
    frame: &mut crate::palw_native_resource_v1::NativeWireReaderV1<R>,
) -> Option<io::Result<crate::palw_native_resource_v1::NativeWireShapeV1>> {
    if !k.starts_with(b"fast600/") {
        return None;
    }
    if job_capacity::owns(k) {
        return Some(job_capacity::scan(k, frame));
    }
    if material::owns(k) {
        return Some(material::scan(k, frame));
    }
    let n = frame.remaining();
    let regular =
        [CONTRACT, FINAL, TERMINAL, RELEASE, PUBLIC_WINDOW, NOTICE].iter().any(|p| k.starts_with(p) && k.len() == p.len() + 64);
    let due = (k.starts_with(ACTIVE_SERVICE) && k.len() == ACTIVE_SERVICE.len() + 64
        || k.starts_with(ACTIVE_STOCK) && k.len() == ACTIVE_STOCK.len() + 64)
        && n == 1;
    Some(
        if (regular && n > 0 && n <= 4096)
            || due
            || (k == CLOCK && n == 2 + 64 + 8 + 64 + 8)
            || (k == SERVICE_CURSOR && n == 64 + 8 + 64 + 64)
        {
            frame.skip(n).map(|_| Default::default())
        } else {
            Err(invalid())
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn fixture(offset: u64) -> (PalwChainStateV2, Contract) {
        let h = Hash64::from_u64_word;
        let manifest = *crate::palw_gc2::profile::fixture_profile_p2(h(42)).manifest();
        let mut route = PalwKernelRouteStateV1::new(
            crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(41), h(42)),
            None,
            Default::default(),
        );
        let claim = super::super::gc2_original_receipt::tests::install_funded_fault_source(
            &mut route,
            &manifest,
            h(7),
            3,
            h(81),
            h(31),
            h(5),
            30,
        );
        let terms = CycleTermsV1 {
            version: 1,
            profile: h(101),
            network: manifest.network,
            origin_ms: 1_700_000_000_000,
            cycle_sequence: 7,
            cycle_start_ms: 1_700_000_000_000 + 7 * crate::palw_fast_final600::EXECUTION_CYCLE_MS,
            role_assignment: h(102),
            role_epoch: 9,
            exec_round: h(103),
            panel_round: h(104),
            source_anchor: h(105),
            registration_set: h(106),
            funding_reservation: h(107),
            resource_envelope: h(19),
            job_class: h(108),
            max_payload_bytes: 1 << 20,
            court_policy: crate::palw_tb1::winner_capacity::fast_court::test_policy().id(),
        };
        terms.validate().unwrap();
        let c = Contract {
            version: 1,
            claim,
            registration: h(5),
            original_block: h(31),
            accepted_reservation: h(81),
            accepted_anchor: h(7),
            accepted_exec_round: h(17),
            terms,
            service_phase: 0,
            court: crate::palw_tb1::winner_capacity::fast_court::test_policy(),
        };
        route.aux.insert((TABLE, key(CONTRACT, claim)), borsh::to_vec(&c).unwrap());
        route.aux.insert((TABLE, key(ACTIVE_SERVICE, claim)), borsh::to_vec(&true).unwrap());
        route.aux.insert((TABLE, key(ACTIVE_STOCK, claim)), borsh::to_vec(&true).unwrap());
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route);
        set_clock(&mut state, &c, offset);
        (state, c)
    }
    pub(super) fn set_clock(state: &mut PalwChainStateV2, c: &Contract, offset: u64) {
        let block = Hash64::from_u64_word(900 + offset);
        let clock = Clock {
            version: 1,
            profile: c.terms.profile,
            origin_ms: c.terms.origin_ms,
            block,
            elapsed_ms: c.terms.cycle_start_ms - c.terms.origin_ms + offset,
        };
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, CLOCK.to_vec()), borsh::to_vec(&clock).unwrap());
        state.last_point = Some(PalwBlockContextV2 { block, daa_score: 30, blue_score: 31, subsidy: 0 });
    }

    /// Temporal fixture only; no supply admission authority is synthesized.
    pub(super) fn window_fixture(state: &mut PalwChainStateV2, c: &Contract, offset: u64) -> PublicWindowReceiptV1 {
        let opened_ms = c.terms.cycle_start_ms + offset;
        let h = Hash64::from_u64_word;
        let w = PublicWindowReceiptV1 {
            version: 1,
            profile: c.terms.profile,
            claim: c.claim,
            original_block: c.original_block,
            approval: h(801),
            supply: h(802),
            clock_policy: h(803),
            opened: *state.last_point().unwrap(),
            opened_ms,
            closed_ms: opened_ms + 21_600_000,
        };
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(PUBLIC_WINDOW, c.claim)), borsh::to_vec(&w).unwrap());
        w
    }
    #[test]
    fn public_opportunity_is_half_open_and_independent_of_cycle_start() {
        let (mut state, c) = fixture(900_000);
        let w = window_fixture(&mut state, &c, 800_000);
        assert!(!w.contains(w.opened_ms - 1));
        assert!(w.contains(w.opened_ms));
        assert!(w.contains(w.closed_ms - 1));
        assert!(!w.contains(w.closed_ms));
        assert_eq!(w.closed_ms - w.opened_ms, 21_600_000);
        let mut changed = w;
        changed.opened_ms = c.terms.cycle_start_ms;
        assert!(!changed.valid());
        assert_ne!(changed.id().unwrap(), w.id().unwrap());
        let mut overflow = w;
        overflow.opened_ms = u64::MAX - 21_599_999;
        assert!(!overflow.valid());
    }
    #[test]
    fn pre_minimal_fast_source_keeps_its_original_supplier_contract() {
        let (state, c) = fixture(0);
        let route = state.kernel_route.as_ref().unwrap();
        assert!(state.fast_final_contract_exists(c.claim).unwrap());
        assert!(!super::super::qf1_terminal_court::supplier_inputs::minimal_source(route, c.claim).unwrap());
        validate_supplier_reservations(route, c.claim).unwrap();
    }

    #[test]
    fn time_alone_never_ends_obligations_or_grants_new_work_credit() {
        let (mut state, c) = fixture(0);
        let original = borsh::to_vec(&state.gc2_original_source(c.claim).unwrap().unwrap()).unwrap();
        set_clock(&mut state, &c, 7 * 24 * 60 * 60 * 1000);
        assert!(state.fast_payload_pins(c.claim).unwrap().unwrap().missing_public_window);
        assert_eq!(state.gc2_trace_cache_release(c.claim).unwrap(), None);
        assert_eq!(state.fast_final_court_terminal(c.claim).unwrap(), None);
        assert_eq!(state.fast_final_payload_release(c.claim).unwrap(), None);
        assert_eq!(state.fast_final_ms_duty_held(c.claim).unwrap(), Some(true));
        assert!(!state.fast_final_new_effects_checked(c.claim).unwrap());
        assert!(!state.fast_final_confirmation_allowed(c.claim).unwrap());
        assert!(check_replayed_certification(&state, c.claim).is_err());
        assert_eq!(original, borsh::to_vec(&state.gc2_original_source(c.claim).unwrap().unwrap()).unwrap());
        assert!(state.fast_final_new_effects_checked(Hash64::from_u64_word(999)).unwrap());
        validate_snapshot(state.kernel_route.as_ref().unwrap()).unwrap();
    }
    #[test]
    fn pending_court_keeps_bond_material_and_service_while_public_opening_is_unavailable() {
        let (mut state, c) = fixture(600_000);
        let route = state.kernel_route.as_mut().unwrap();
        // Native CourtStatus wire: accepted pending case count, refuted flag.
        route.aux.insert((TABLE, [b"O".as_slice(), c.claim.as_byte_slice()].concat()), borsh::to_vec(&(1u32, false)).unwrap());
        set_clock(&mut state, &c, 600_000 + 21_600_000 + 86_400_000);
        let pins = state.fast_payload_pins(c.claim).unwrap().unwrap();
        assert!(pins.missing_public_window);
        assert!(!pins.public_window_open);
        assert!(pins.unresolved_case_or_supply);
        assert!(pins.required());
        assert!(state.qf1_hard_open_at(c.claim, u64::MAX));
        assert_eq!(state.fast_final_ms_duty_held(c.claim).unwrap(), Some(true));
        assert_eq!(state.fast_final_payload_release(c.claim).unwrap(), None);
        assert_eq!(read::<bool>(state.kernel_route.as_ref().unwrap(), ACTIVE_SERVICE, c.claim).unwrap(), Some(true));
    }
    #[test]
    fn planned_credit_requires_the_exact_written_terminal_and_window() {
        let (mut state, c) = fixture(1);
        let window = window_fixture(&mut state, &c, 1);
        let terminal = CourtTerminalReceiptV1 {
            version: 2, claim: c.claim, profile: c.terms.profile, block: Hash64::from_u64_word(812),
            closed_ms: window.closed_ms, kind: CourtTerminalKindV1::ClosedVerified,
        };
        // Structural test of the post-write comparison only.
        let plan = VerifiedClose { terminal, window };
        assert!(plan.check_written(&state).is_err());
        let k = (TABLE, key(TERMINAL, c.claim));
        state.kernel_route.as_mut().unwrap().aux.insert(k.clone(), borsh::to_vec(&terminal).unwrap());
        plan.check_written(&state).unwrap();
        let changed = CourtTerminalReceiptV1 { kind: CourtTerminalKindV1::ClosedRefuted, ..terminal };
        state.kernel_route.as_mut().unwrap().aux.insert(k.clone(), borsh::to_vec(&changed).unwrap());
        assert!(plan.check_written(&state).is_err());
        state.kernel_route.as_mut().unwrap().aux.insert(k, borsh::to_vec(&terminal).unwrap());
        window_fixture(&mut state, &c, 2);
        assert!(plan.check_written(&state).is_err());
    }

    #[test]
    fn row_shape_and_supplier_assertion_cannot_open_or_restore_public_window() {
        let (mut state, c) = fixture(900_000);
        let w = window_fixture(&mut state, &c, 800_000);
        assert!(w.valid());
        assert!(state.fast_public_window(c.claim).is_err());
        assert!(split_snapshot_clock(state.kernel_route.as_ref().unwrap(), c.claim, w.opened.daa_score, false).is_err());
        assert!(state.fast_payload_pins(c.claim).is_err());
        assert!(validate_snapshot(state.kernel_route.as_ref().unwrap()).is_err());
        assert!(validate_completed_state(&state).is_err());
        assert_eq!(state.fast_final_payload_release(c.claim).unwrap(), None);
        let mut policy_view = FastCourtWindowV1 {
            profile: c.terms.profile,
            selected_ms: w.closed_ms + 86_400_000,
            opened_ms: Some(w.opened_ms),
            notice_end_ms: Some(w.closed_ms),
            data_end_ms: None,
            replay_end_ms: None,
            filing_end_ms: None,
            service_target_ms: None,
            service_interval_ms: 1,
            terminal: false,
            noticed: true,
            unresolved: true,
        };
        assert!(!policy_view.public_open());
        assert!(policy_view.hard_open());
        policy_view.unresolved = false;
        assert!(!policy_view.hard_open());
    }
    #[test]
    fn minimal_final_cannot_replay_or_restore_with_a_missing_or_other_public_subject() {
        let (state, c) = fixture(10);
        let point = *state.last_point().unwrap();
        let subject = Hash64::from_u64_word(15);
        let finality = Final { block: point.block, subject, accepted_ms: c.terms.cycle_start_ms + 10 };
        let add = |key, raw| PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: None, new: Some(raw) };
        let marker = key(super::super::qf1_terminal_court::POST_FINAL_SUBJECT, c.claim);
        let mut delta = PalwStateDeltaV2 { point, entries: vec![add(key(FINAL, c.claim), borsh::to_vec(&finality).unwrap())] };
        for reverse in [false, true] {
            assert!(check_delta(&state, &delta, reverse).is_err());
        }
        delta.entries.push(add(marker.clone(), borsh::to_vec(&subject).unwrap()));
        for reverse in [false, true] {
            check_delta(&state, &delta, reverse).unwrap();
            delta.entries[1] = add(marker.clone(), borsh::to_vec(&c.claim).unwrap());
            assert!(check_delta(&state, &delta, reverse).is_err());
            delta.entries[1] = add(marker.clone(), borsh::to_vec(&subject).unwrap());
        }
        delta.entries.remove(0);
        assert!(check_delta(&state, &delta, false).is_err());
        let mut route = state.kernel_route.unwrap();
        validate_claim_snapshot(&route, c.claim).unwrap();
        route.aux.insert((TABLE, marker), borsh::to_vec(&subject).unwrap());
        assert!(validate_claim_snapshot(&route, c.claim).is_err());
    }

    #[test]
    fn ordinary_undo_redo_preserves_obligation_pins_and_rejects_clock_scope_change() {
        use super::super::{PalwStateParamsV2, apply_delta_v2, revert_delta_v2};
        let (parent, c) = fixture(21_599_999);
        let mut child = parent.clone();
        set_clock(&mut child, &c, 21_600_001);
        let clock_key = (TABLE, CLOCK.to_vec());
        let delta = PalwStateDeltaV2 {
            point: child.last_point.unwrap(),
            entries: vec![
                PalwDeltaEntryV2::KernelRouteRow {
                    table: TABLE,
                    key: CLOCK.to_vec(),
                    old: parent.kernel_route.as_ref().unwrap().aux.get(&clock_key).cloned(),
                    new: child.kernel_route.as_ref().unwrap().aux.get(&clock_key).cloned(),
                },
                PalwDeltaEntryV2::LastPoint { old: parent.last_point, new: child.last_point },
            ],
        };
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_u64_word(1), 4, 1000, 100, 1000, 0).unwrap();
        let replayed = apply_delta_v2(&parent, &delta, &params).unwrap();
        assert_eq!(replayed.state_root(), child.state_root());
        assert_eq!(replayed.fast_final_payload_release(c.claim).unwrap(), None);
        let restored = revert_delta_v2(&replayed, &delta, &params).unwrap();
        assert_eq!(restored.state_root(), parent.state_root());
        let mut corrupt = delta.clone();
        if let PalwDeltaEntryV2::KernelRouteRow { new: Some(raw), .. } = &mut corrupt.entries[0] {
            let mut clock: Clock = borsh::from_slice(raw).unwrap();
            clock.profile = Hash64::from_u64_word(667);
            *raw = borsh::to_vec(&clock).unwrap();
        }
        assert!(apply_delta_v2(&parent, &corrupt, &params).is_err());
        let mut premature = delta;
        premature.entries.insert(
            1,
            PalwDeltaEntryV2::KernelRouteRow {
                table: TABLE,
                key: key(ACTIVE_SERVICE, c.claim),
                old: Some(borsh::to_vec(&true).unwrap()),
                new: None,
            },
        );
        assert!(apply_delta_v2(&parent, &premature, &params).is_err());
    }
}
