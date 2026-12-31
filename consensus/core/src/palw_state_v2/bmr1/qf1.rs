//! Public QF1 responsibilities. All persistent writes use the selected branch's
//! kernel journal, including the opportunity to release a hold on its original clock.
use super::*;
use crate::palw_bmr1_consent::Responsibility;
use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1, wire::wire_struct};
use crate::palw_offence_v1::{PalwConsumedOffenceV1, PalwOffenceKindV1};
use crate::palw_tb1::exec_registration::PostFinalTerms;
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};

pub(crate) const PREFIX: &[u8] = b"BMR1/QF1/1/";
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("QF1 liability differs from accepted contract");
mod gc2_signer;
pub(in crate::palw_state_v2) use gc2_signer::{
    collect_position, filing_debits, filing_debits_from_route, filing_for_gc2, filing_from_route, recovery_from_route,
};
const MINER: u8 = 1;
const PANEL: u8 = 2;
const BALANCE: u8 = 3;
const EXPIRY: u8 = 4;
const FILING: u8 = 5;
const COLLECTION: u8 = 6;
const REVIEW_LIMIT: u8 = 7;
const REGISTRATION: u8 = 8;
const PRIORITY: u8 = 9;
const SERVICE: u8 = 10;
const TOTALS: u8 = 11;
const EXEC_RIGHT: u8 = 12;
const FILED_BY: u8 = 13;
const SUPPLIER: u8 = 14;
const AWARD_SERVICE: u8 = 15;
const MINING_SUSPENSION: u8 = 16;
const DEFERRED_RELEASE: u8 = 17;
const RELEASE_CURSOR: u8 = 18;
const MS_DUTY: u8 = 19;
const FINDER40: u8 = 20;
pub(super) const SERVICE40: u8 = 21;
pub(super) const PRODUCER40: u8 = 22;
const PRODUCER_RECOVERY: u8 = 23;
mod producer_award;
pub(in crate::palw_state_v2) use producer_award::open_producer;
mod accounting;
use crate::palw_bmr1::{APPROVED_FINDER40, CourtSplit, Finder40Fence};
pub(super) use accounting::bind_producer;
pub(in crate::palw_state_v2) use accounting::{bind_service, service_split, validate_recoveries};

// Bind every role (including later G14 and GC2 duties) to the accepted
// funding contract. No new row for historical obligations. A reorg removes
// the binding together with the Original via the native kernel journal.
fn bind_court_split(
    b: &mut TransitionBuilder<'_>,
    claim: Hash64,
    accepted: u64,
    profile: Hash64,
    fence: Option<Finder40Fence>,
) -> Result<(), PalwStateV2Error> {
    bind_split(b, FINDER40, claim, accepted, profile, fence)
}

fn bind_split(
    b: &mut TransitionBuilder<'_>,
    tag: u8,
    claim: Hash64,
    accepted: u64,
    profile: Hash64,
    fence: Option<Finder40Fence>,
) -> Result<(), PalwStateV2Error> {
    let Some(rule) = fence else { return Ok(()) };
    let cut = rule.activation_daa;
    if accepted < cut {
        return Ok(());
    }
    let route = b.state.kernel_route.as_ref().ok_or(INVALID)?;
    if route.header.policy.network_domain != rule.network_domain.as_bytes() {
        return Ok(());
    }
    if rule.responsibility_profile != profile {
        return Err(INVALID);
    }
    let k = row(tag, claim.as_byte_slice());
    if read::<(u64, u64)>(&b.state, k.clone())?.is_some() {
        return Err(INVALID);
    }
    b.write_kernel_row_encoded_v1(TABLE, &k, Some(&(cut, accepted)))
}

pub(in crate::palw_state_v2) fn split_from_route(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    claim: Hash64,
) -> std::io::Result<CourtSplit> {
    split_for(route, FINDER40, claim)
}

pub(super) fn split_for(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    tag: u8,
    claim: Hash64,
) -> std::io::Result<CourtSplit> {
    let Some(raw) = route.aux.get(&(TABLE, row(tag, claim.as_byte_slice()))) else {
        return Ok(CourtSplit::Legacy49);
    };
    let (cut, accepted): (u64, u64) = borsh::from_slice(raw)?;
    if accepted < cut {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(CourtSplit::Finder40)
}

pub(in crate::palw_state_v2) fn claim_split(state: &PalwChainStateV2, claim: Hash64) -> Result<CourtSplit, PalwStateV2Error> {
    split_from_route(state.kernel_route.as_ref().ok_or(INVALID)?, claim).map_err(|_| INVALID)
}
use crate::palw_tb1::fast_court_consent::{DutyRoleV1, DutyTermsV1, VerifiedDutyConsentV1};

fn deferred_key(claim: Hash64, role: u8) -> Vec<u8> {
    row(DEFERRED_RELEASE, &[claim.as_byte_slice().as_slice(), &[role]].concat())
}

pub(in crate::palw_state_v2) fn schedule_final_release(
    b: &mut TransitionBuilder<'_>,
    claim: Hash64,
    notice_until: u64,
) -> Result<(), PalwStateV2Error> {
    let next = notice_until.checked_add(1).ok_or(INVALID)?;
    for role in [MINER, PANEL] {
        let c: Contract = read(&b.state, row(role, claim.as_byte_slice()))?.ok_or(INVALID)?;
        // New owner consent retains the original DAA contract and adds the
        // signed ms obligation. Its early notice shortcut cannot release it.
        if read::<DutyTermsV1>(&b.state, ms_duty_key(claim, role))?.is_some() {
            continue;
        }
        let original = expiry(c.deadline, claim, role);
        if next > c.deadline || read::<bool>(&b.state, original.clone())? != Some(true) {
            return Err(INVALID);
        }
        if next < c.deadline {
            b.write_kernel_row(TABLE, original, None)?;
            b.write_kernel_row_encoded_v1(TABLE, &expiry(next, claim, role), Some(&true))?;
        }
    }
    Ok(())
}

fn suspension_key(operator: Hash64, claim: Hash64, role: u8) -> Vec<u8> {
    row(MINING_SUSPENSION, &[operator.as_byte_slice().as_slice(), claim.as_byte_slice(), &[role]].concat())
}

pub(super) fn mining_suspended(state: &PalwChainStateV2, operator: Hash64) -> bool {
    let prefix = row(MINING_SUSPENSION, operator.as_byte_slice());
    state.kernel_route.as_ref().is_some_and(|r| {
        r.aux.range((TABLE, prefix.clone())..).next().is_some_and(|((table, key), _)| *table == TABLE && key.starts_with(&prefix))
    })
}

/// Every suspension has one objective verdict and an accepted role contract.
/// A convicted Miner always has a contract. A Panel owes a suspension only if it approved.
pub(in crate::palw_state_v2) fn check_suspensions(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1) -> std::io::Result<()> {
    use super::super::qf1_terminal_court::{POST_FINAL_CONTRACT, post_final_refutation};
    let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "inconsistent post-Final Court mining suspension");
    if let Some(raw) = route.aux.get(&(TABLE, row(RELEASE_CURSOR, &[]))) {
        let (_, role): (Hash64, u8) = borsh::from_slice(raw)?;
        if !matches!(role, MINER | PANEL | SUPPLIER) {
            return Err(bad());
        }
    }
    let deferred = row(DEFERRED_RELEASE, &[]);
    for ((_, key), raw) in
        route.aux.range((TABLE, deferred.clone())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(&deferred))
    {
        let id = &key[deferred.len()..];
        if id.len() != 65 || !matches!(id[64], MINER | PANEL | SUPPLIER) {
            return Err(bad());
        }
        let claim = Hash64::from_bytes(id[..64].try_into().map_err(|_| bad())?);
        let role = id[64];
        let c: Contract = route.aux_row(TABLE, &row(role, claim.as_byte_slice())).ok_or_else(bad)?;
        let due: u64 = borsh::from_slice(raw)?;
        if due != c.deadline
            || route.aux.contains_key(&(TABLE, expiry(due, claim, role)))
            || !route.aux.contains_key(&(TABLE, [POST_FINAL_CONTRACT.as_slice(), claim.as_byte_slice()].concat()))
        {
            return Err(bad());
        }
    }
    let ms_prefix = row(MS_DUTY, &[]);
    for ((_, key), raw) in
        route.aux.range((TABLE, ms_prefix.clone())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(&ms_prefix))
    {
        let id = &key[ms_prefix.len()..];
        if id.len() != 65 || !matches!(id[64], MINER | PANEL | SUPPLIER) {
            return Err(bad());
        }
        let claim = Hash64::from_bytes(id[..64].try_into().map_err(|_| bad())?);
        let c: Contract = route.aux_row(TABLE, &row(id[64], claim.as_byte_slice())).ok_or_else(bad)?;
        let terms: DutyTermsV1 = borsh::from_slice(raw)?;
        let (cycle, registration) = super::super::court6h::cycle_terms_from_route(route, claim)?.ok_or_else(bad)?;
        terms.check_cycle(cycle, registration, claim).map_err(|_| bad())?;
        if !matches_ms_contract(terms, id[64], c) {
            return Err(bad());
        }
    }
    let prefix = row(MINING_SUSPENSION, &[]);
    for ((_, key), raw) in
        route.aux.range((TABLE, prefix.clone())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(&prefix))
    {
        let parts = key.strip_prefix(prefix.as_slice()).ok_or_else(bad)?;
        if parts.len() != 129 || !matches!(parts[128], MINER | PANEL) {
            return Err(bad());
        }
        let claim = Hash64::from_bytes(parts[64..128].try_into().map_err(|_| bad())?);
        let c: Contract = route.aux_row(TABLE, &row(parts[128], claim.as_byte_slice())).ok_or_else(bad)?;
        let decision: Hash64 = borsh::from_slice(raw)?;
        if c.operator.as_byte_slice() != &parts[..64] || post_final_refutation(route, claim) != Some(decision) {
            return Err(bad());
        }
    }
    for ((_, key), _) in route
        .aux
        .range((TABLE, POST_FINAL_CONTRACT.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(POST_FINAL_CONTRACT))
    {
        let claim = Hash64::from_bytes(key[POST_FINAL_CONTRACT.len()..].try_into().map_err(|_| bad())?);
        if let Some(decision) = post_final_refutation(route, claim) {
            for role in [MINER, PANEL] {
                if let Some(c) = route.aux_row::<Contract>(TABLE, &row(role, claim.as_byte_slice())) {
                    if route.aux_row(TABLE, &suspension_key(c.operator, claim, role)) != Some(decision) {
                        return Err(bad());
                    }
                } else if role == MINER {
                    return Err(bad());
                }
            }
        }
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn registrant_amount(s: &PalwChainStateV2, model: Hash64) -> Result<Option<u64>, PalwStateV2Error> {
    read(s, row(REGISTRATION, model.as_byte_slice()))
}

pub(in crate::palw_state_v2) fn set_registrant_amount(
    b: &mut TransitionBuilder<'_>,
    model: Hash64,
    amount: Option<u64>,
) -> Result<(), PalwStateV2Error> {
    b.write_kernel_row_encoded_v1(TABLE, &row(REGISTRATION, model.as_byte_slice()), amount.as_ref())
}

pub(in crate::palw_state_v2) fn review_limit_key(case: Hash64) -> Vec<u8> {
    row(REVIEW_LIMIT, case.as_byte_slice())
}

pub(in crate::palw_state_v2) fn review_limit(state: &PalwChainStateV2, case: Hash64) -> Result<u32, PalwStateV2Error> {
    Ok(read(state, review_limit_key(case))?.unwrap_or(review_hold::PRIVATE_UNWIND_UNITS))
}

fn row(tag: u8, suffix: &[u8]) -> Vec<u8> {
    [PREFIX, &[tag], suffix].concat()
}
fn expiry(deadline: u64, claim: Hash64, role: u8) -> Vec<u8> {
    row(EXPIRY, &[deadline.to_be_bytes().as_slice(), claim.as_byte_slice(), &[role]].concat())
}
fn balance_key(bond: PalwBondKeyV2) -> Vec<u8> {
    row(BALANCE, &borsh::to_vec(&bond).expect("fixed bond"))
}
fn duty(role: u8) -> Result<Duty, PalwStateV2Error> {
    match role {
        MINER => Ok(Duty::Qf1Miner),
        PANEL => Ok(Duty::Qf1Panel),
        SUPPLIER => Ok(Duty::Qf1Supplier),
        _ => Err(INVALID),
    }
}

#[derive(Clone, Copy, BorshSerialize, BorshDeserialize)]
struct Contract {
    block: Hash64,
    execution: Hash64,
    model: Hash64,
    profile: Hash64,
    actor: Hash64,
    operator: Hash64,
    payout_at_acceptance: Hash64,
    bond: PalwBondKeyV2,
    index: u64,
    cap: u64,
    deadline: u64,
}
wire_struct!(Contract; Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, Hash64, PalwBondKeyV2, u64, u64, u64);

pub(super) fn predecessor_contract_row_v1(k: &[u8], raw: &[u8]) -> std::io::Result<Option<(&'static str, serde_json::Value)>> {
    let Some((tag, id)) = k.strip_prefix(PREFIX).and_then(|rest| rest.split_first()) else {
        return Ok(None);
    };
    let purpose = match *tag {
        MINER => "miner",
        PANEL => "panel",
        SUPPLIER => "supplier",
        _ => return Ok(None),
    };
    if id.len() != 64 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid original BMR1 duty key"));
    }
    let c: Contract = borsh::from_slice(raw)?;
    Ok(Some((
        "bmr1PurposeLock",
        serde_json::json!({"claim":Hash64::from_slice(id),"purpose":purpose,
        "originalBlock":c.block,"execution":c.execution,"model":c.model,"profile":c.profile,"actor":c.actor,
        "operator":c.operator,"payoutAtAcceptance":c.payout_at_acceptance,"transaction":c.bond.0.transaction_id,
        "outputIndex":c.bond.0.index,"lotIndex":c.index,"capSompi":c.cap,"deadlineDaa":c.deadline}),
    )))
}

#[derive(Clone, Copy, BorshSerialize, BorshDeserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryReceipt {
    pub claim: Hash64,
    pub decision: Hash64,
    pub case: Hash64,
    pub evidence_case: Hash64,
    pub evidence: Hash64,
    pub funding: PalwBondKeyV2,
    pub lot: u64,
    pub opening_sequence: u64,
    pub cap: u64,
    pub principal_debit: u64,
    pub finder_reserve: u64,
    pub initial_burn: u64,
    pub filing_daa: u64,
    /// Terminal state of the finder reserve, set by the normal reporter sweep.
    pub finder_output: Option<Hash64>,
    pub awarded: u64,
    pub terminal_burn: u64,
}
wire_struct!(RecoveryReceipt; Hash64, Hash64, Hash64, Hash64, Hash64, PalwBondKeyV2, u64, u64, u64, u64, u64, u64, u64, Option<Hash64>, u64, u64);

pub(crate) fn scan<R: std::io::Read>(k: &[u8], frame: &mut NativeWireReaderV1<R>) -> std::io::Result<NativeWireShapeV1> {
    match k.strip_prefix(PREFIX).and_then(|s| s.split_first()) {
        Some((&PRODUCER_RECOVERY, id)) if id.len() == 64 => producer_award::Payment::scan_native_wire_v1(frame),
        Some((&(FINDER40 | SERVICE40 | PRODUCER40), id)) if id.len() == 64 => <(u64, u64)>::scan_native_wire_v1(frame),
        Some((&(MINER | PANEL | SUPPLIER), id)) if id.len() == 64 => Contract::scan_native_wire_v1(frame),
        Some((&DEFERRED_RELEASE, id)) if id.len() == 65 && matches!(id[64], MINER | PANEL | SUPPLIER) => {
            u64::scan_native_wire_v1(frame)
        }
        Some((&RELEASE_CURSOR, [])) => <(Hash64, u8)>::scan_native_wire_v1(frame),
        Some((&MS_DUTY, id)) if id.len() == 65 && matches!(id[64], MINER | PANEL | SUPPLIER) => {
            DutyTermsV1::scan_native_wire_v1(frame)
        }
        Some((&MINING_SUSPENSION, id)) if id.len() == 129 && matches!(id[128], MINER | PANEL) => Hash64::scan_native_wire_v1(frame),
        Some((&BALANCE, id)) if id.len() == 68 => u64::scan_native_wire_v1(frame),
        Some((&EXPIRY, id)) if id.len() == 73 && matches!(id[72], MINER | PANEL | SUPPLIER) => bool::scan_native_wire_v1(frame),
        Some((&FILING, id)) if id.len() == 64 => <(Hash64, Hash64, u64)>::scan_native_wire_v1(frame),
        Some((&FILED_BY, id)) if id.len() == 192 => bool::scan_native_wire_v1(frame),
        Some((&EXEC_RIGHT, id)) if id.len() == 128 => bool::scan_native_wire_v1(frame),
        Some((&TOTALS, [])) => SupplyTotals::scan_native_wire_v1(frame),
        Some((&AWARD_SERVICE, id)) if id.len() == 64 => <(Hash64, u64)>::scan_native_wire_v1(frame),
        Some((&SERVICE, id)) if id.len() == 72 => {
            <(Hash64, crate::palw_tb1::mad2_admission::service::Plan)>::scan_native_wire_v1(frame)
        }
        Some((&PRIORITY, id)) if id.len() == 64 => <(u64, Hash64, PalwBondKeyV2, Hash64)>::scan_native_wire_v1(frame),
        Some((&REGISTRATION, id)) if id.len() == 64 => u64::scan_native_wire_v1(frame),
        Some((&REVIEW_LIMIT, id)) if id.len() == 64 => u32::scan_native_wire_v1(frame),
        Some((&COLLECTION, id)) if id.len() == 64 => RecoveryReceipt::scan_native_wire_v1(frame),
        _ => Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid QF1 liability row")),
    }
}

fn read<T: BorshDeserialize>(state: &PalwChainStateV2, k: Vec<u8>) -> Result<Option<T>, PalwStateV2Error> {
    state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, k))).map(|v| borsh::from_slice(v).map_err(|_| INVALID)).transpose()
}

pub(in crate::palw_state_v2) fn balance(state: &PalwChainStateV2, bond: PalwBondKeyV2) -> Result<u64, PalwStateV2Error> {
    Ok(read(state, balance_key(bond))?.unwrap_or(0))
}

fn change_balance(b: &mut TransitionBuilder<'_>, bond: PalwBondKeyV2, take: bool, amount: u64) -> Result<(), PalwStateV2Error> {
    let old = balance(&b.state, bond)?;
    let next = if take { old.checked_add(amount) } else { old.checked_sub(amount) }.ok_or(INVALID)?;
    b.write_kernel_row_encoded_v1(TABLE, &balance_key(bond), (next != 0).then_some(&next))
}

fn reserve(b: &mut TransitionBuilder<'_>, now: u64, claim: Hash64, role: u8, contract: Contract) -> Result<(), PalwStateV2Error> {
    let bond = contract.bond;
    let backing = b.state.bond(&bond).ok_or(INVALID)?;
    if !matches!(backing.status, PalwBondStatusV2::Active)
        || now >= contract.deadline
        || contract.cap == 0
        || read::<Contract>(&b.state, row(role, claim.as_byte_slice()))?.is_some()
    {
        return Err(INVALID);
    }
    let transferred = role == PANEL
        && super::panel_v2::transfer_g14_v2(b, claim, bond, contract.index, contract.model, contract.cap, contract.deadline)?;
    if !transferred {
        let next = b.state.bmr1_source_checked_v1(bond)?.map_or(0, |s| s.sequence).checked_add(1).ok_or(INVALID)?;
        if next != contract.index || b.gate_room(&bond, now, PalwRcoreGateV1::Work)? < u128::from(contract.cap) {
            return Err(INVALID);
        }
        let d = duty(role)?;
        move_hold(b, contract.model, bond, d.purpose(), d.key(claim, bond), contract.cap, true)?;
    }
    change_balance(b, bond, true, contract.cap)?;
    b.write_kernel_row_encoded_v1(TABLE, &row(role, claim.as_byte_slice()), Some(&contract))?;
    b.write_kernel_row_encoded_v1(TABLE, &expiry(contract.deadline, claim, role), Some(&true))
}

fn ms_duty_key(claim: Hash64, role: u8) -> Vec<u8> {
    row(MS_DUTY, &[claim.as_byte_slice().as_slice(), &[role]].concat())
}
fn matches_ms_contract(t: DutyTermsV1, role: u8, c: Contract) -> bool {
    let expected = match role {
        MINER => DutyRoleV1::Miner,
        PANEL => DutyRoleV1::Panel,
        SUPPLIER => DutyRoleV1::Supplier,
        _ => return false,
    };
    (t.role, t.actor, t.bond, t.lot, t.principal) == (expected, c.actor, c.bond, c.index, c.cap)
}
fn retain_ms_duty(
    b: &mut TransitionBuilder<'_>,
    claim: Hash64,
    role: u8,
    c: Contract,
    cycle: crate::palw_fast_final600::CycleTermsV1,
    registration: Hash64,
    verified: VerifiedDutyConsentV1,
) -> Result<(), PalwStateV2Error> {
    let terms = verified.terms();
    terms.check_cycle(cycle, registration, claim).map_err(PalwStateV2Error::DeltaMismatch)?;
    if !matches_ms_contract(terms, role, c) || read::<DutyTermsV1>(&b.state, ms_duty_key(claim, role))?.is_some() {
        return Err(INVALID);
    }
    let lot = b.state.bmr1_lot(c.bond, c.index).ok_or(INVALID)?;
    if !lot.held || lot.remaining != c.cap || lot.funding != c.bond || lot.purpose != duty(role)?.purpose() {
        return Err(INVALID);
    }
    b.write_kernel_row_encoded_v1(TABLE, &ms_duty_key(claim, role), Some(&terms))
}

fn signed_supplier_matches(signed: Option<crate::palw_tb1::material_supplier::SupplierTerms>, held: Option<Contract>) -> bool {
    signed.map(|terms| (terms.bond, terms.lot, terms.principal)) == held.map(|lot| (lot.bond, lot.index, lot.cap))
}

struct AwardResponsibility {
    claim: Hash64,
    block: Hash64,
    class: Hash64,
    producer: PalwBondKeyV2,
    clock: crate::palw_tb1::winner_clock::Deadlines,
    terms: PostFinalTerms,
    supplier: Option<crate::palw_tb1::material_supplier::SupplierTerms>,
}

/// The selected child must commit this exact semantic parent's state.
fn check_award_carriage(
    params: &crate::config::params::Params,
    parent: &PalwChainStateV2,
    child: &crate::header::Header,
) -> Result<(), PalwStateV2Error> {
    use crate::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2;
    let point = parent.last_point().ok_or(INVALID)?;
    if child.version != crate::header::GC2_HEADER_VERSION
        || child.check_gc2_extension_shape().is_err()
        || child.gc2_extension.security_parent != point.block
        || !child.direct_parents().contains(&point.block)
        || crate::hashing::header::hash(child) != child.hash
        || crate::hashing::header::committed_palw_parent_root(child)
            != Some(PalwCommittedOpeningV2::of(parent, params).ok_or(INVALID)?.committed_root())
    {
        return Err(PalwStateV2Error::DeltaMismatch("GC2 award witness does not commit the requested parent state"));
    }
    Ok(())
}

impl PalwChainStateV2 {
    pub fn post_final_lots_backed(
        &self,
        claim: Hash64,
        miner: PalwBondKeyV2,
        panel: Hash64,
        terms: PostFinalTerms,
        hard: u64,
    ) -> bool {
        let Some(route) = self.kernel_route.as_ref() else { return false };
        for (role, required, purpose) in
            [(MINER, terms.miner_liability_sompi, Duty::Qf1Miner), (PANEL, terms.panel_liability_sompi, Duty::Qf1Panel)]
        {
            let Some(c) = route.aux_row::<Contract>(TABLE, &row(role, claim.as_byte_slice())) else { return false };
            if (role == MINER && c.bond != miner)
                || (role == PANEL && c.actor != panel)
                || c.deadline <= hard
                || c.cap < required
                || required == 0
                || route.aux_row(TABLE, &purpose.key(claim, c.bond)) != Some((c.bond, c.index))
            {
                return false;
            }
            let Some(lot) = self.bmr1_lot(c.bond, c.index) else { return false };
            if !lot.held
                || lot.remaining < required
                || lot.model != c.model
                || lot.owner != c.operator
                || lot.funding != c.bond
                || lot.index != c.index
                || lot.purpose != purpose.purpose()
            {
                return false;
            }
        }
        true
    }

    /// Audit the claim-specific holds at this selected state, including their original
    /// bond and lot index. Absence of an optional supplier is distinct from an unbacked contract.
    pub fn qf1_held_lots(&self, claim: Hash64) -> Result<serde_json::Value, PalwStateV2Error> {
        let mut rows = serde_json::Map::new();
        for (role, name) in [(MINER, "miner"), (PANEL, "panel"), (SUPPLIER, "supplier")] {
            let Some(contract) = read::<Contract>(self, row(role, claim.as_byte_slice()))? else { continue };
            let purpose = duty(role)?;
            let held = self.bmr1_lot(contract.bond, contract.index).ok_or(INVALID)?;
            if read::<(PalwBondKeyV2, u64)>(self, purpose.key(claim, contract.bond))? != Some((contract.bond, contract.index))
                || !held.held
                || held.index != contract.index
                || held.funding != contract.bond
                || held.owner != contract.operator
                || held.model != contract.model
                || held.purpose != purpose.purpose()
                || contract.cap == 0
                || held.remaining < contract.cap
            {
                return Err(INVALID);
            }
            rows.insert(
                name.into(),
                serde_json::json!({"bond":contract.bond.0,"index":contract.index,
                "actor":contract.actor,"cap":contract.cap,"remaining":held.remaining,"untilExclusive":contract.deadline}),
            );
        }
        Ok(serde_json::Value::Object(rows))
    }

    /// Compare the live holds with the original authenticated at its own parent.
    /// Requiring a supplier here depends on the accepted consent in that block.
    pub fn qf1_award_responsibility_lots(
        &self,
        admitted: &crate::palw_tb1::qf1_original_carrier::Qf1OriginalAdmission,
        consent: crate::palw_bmr1_consent::VerifiedConsent,
    ) -> Result<serde_json::Value, PalwStateV2Error> {
        if !admitted.public_final {
            return Err(INVALID);
        }
        self.checked_award_responsibility_lots(
            AwardResponsibility {
                claim: admitted.original,
                block: admitted.block,
                class: admitted.class,
                producer: admitted.producer.ok_or(INVALID)?,
                clock: admitted.clocks.ok_or(INVALID)?,
                terms: admitted.post_final.ok_or(INVALID)?,
                supplier: admitted.supplier,
            },
            consent,
        )
    }

    /// Observe a GC2 Original already accepted on this branch. Its immutable full-input
    /// source and its original Court clock must exist in the state committed by its child.
    /// Returns the audited lots and the canonical attempt from the same retained source.
    #[allow(clippy::too_many_arguments)]
    pub fn qf1_gc2_award_responsibility_lots(
        &self,
        params: &crate::config::params::Params,
        before: &PalwChainStateV2,
        after: &PalwChainStateV2,
        close: &crate::block::Block,
        original: &crate::block::Block,
        witness: &crate::header::Header,
        consent: crate::palw_bmr1_consent::VerifiedConsent,
    ) -> Result<(serde_json::Value, Hash64), PalwStateV2Error> {
        use crate::palw_model_market_v1::moe2::award_reference::Moe2AwardSource;
        use crate::palw_tb1::{exec_registration, material_supplier, qf1_original_carrier, verify_accepted_body};
        let source = Moe2AwardSource::from_transactions(original.transactions.iter())
            .map_err(|why| PalwStateV2Error::DeltaMismatch(why.reason()))?;
        let job = source.reference;
        let block = original.hash();
        verify_accepted_body(original, block).map_err(|_| INVALID)?;
        verify_accepted_body(close, job.close).map_err(|_| INVALID)?;
        check_award_carriage(params, before, &original.header)?;
        check_award_carriage(params, after, witness)?;
        if after.last_point().map(|p| (p.block, p.daa_score)) != Some((block, original.header.daa_score))
            || before.qf1_original_receipt(job.claim).is_some()
            || after.fow1_public_original(job.claim) != Some(block)
            || !after.qf1_panel_intake_slot_matches(job.close, job.slot, job.claim, block)
        {
            return Err(INVALID);
        }
        qf1_original_carrier::Qf1OriginalAdmission::check_certified_slot_open(before, job.close, job.slot, original.header.blue_score)
            .map_err(PalwStateV2Error::DeltaMismatch)?;
        let sealed = after.gc2_original_source(job.claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
        if self.gc2_original_source(job.claim).map_err(|_| INVALID)? != Some(sealed) {
            return Err(INVALID);
        }
        let chain = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash))
            .as_bytes();
        let (carrier, registration, _, _) =
            qf1_original_carrier::authenticate_certified_original(&chain, after, source, close, original)
                .map_err(PalwStateV2Error::DeltaMismatch)?;
        let clock = after.qf1_deadlines(job.claim).ok_or(INVALID)?;
        if carrier.gc2.is_none()
            || registration.gc2_terms.is_none()
            || !registration.ticket_qualified_panel
            || clock.accepted != original.header.daa_score
            || after.qf1_original_receipt(job.claim) != Some((block, registration.deadline_exclusive_daa))
        {
            return Err(INVALID);
        }
        let message = exec_registration::producer_consent_message(&chain, &registration.key, job.slot);
        let producer = exec_registration::original_producer(&original.transactions, before, registration.beneficiary, &message)
            .map_err(PalwStateV2Error::DeltaMismatch)?
            .ok_or(INVALID)?;
        if after.qf1_original_producer(job.claim, block) != Some(producer) {
            return Err(INVALID);
        }
        let supplier = material_supplier::consent(
            before,
            &original.transactions,
            &chain,
            &job,
            &registration.key,
            carrier.body,
            registration.court_policy.ok_or(INVALID)?,
            clock.liability_until,
        )
        .map_err(PalwStateV2Error::DeltaMismatch)?
        .map(|(terms, _)| terms);
        let lots = self.checked_award_responsibility_lots(
            AwardResponsibility {
                claim: job.claim,
                block,
                class: registration.class_id,
                producer,
                clock,
                terms: registration.post_final.ok_or(INVALID)?,
                supplier,
            },
            consent,
        )?;
        Ok((lots, sealed.subject.attempt))
    }

    fn checked_award_responsibility_lots(
        &self,
        original: AwardResponsibility,
        consent: crate::palw_bmr1_consent::VerifiedConsent,
    ) -> Result<serde_json::Value, PalwStateV2Error> {
        let AwardResponsibility { claim, block, class, producer, mut clock, terms, supplier } = original;
        let panel = consent.0;
        let subject = self.qf1_post_final_subject(claim).ok_or(INVALID)?;
        let final_row = self.fow1_public_final_receipt(&subject.as_bytes()).ok_or(INVALID)?;
        if final_row.claim != claim
            || final_row.actor != panel.actor
            || final_row.duty != panel.duty
            || panel.claim != claim
            || final_row.miner != producer
        {
            return Err(INVALID);
        }
        clock.notice_until = terms.notice_until(final_row.final_daa).filter(|notice| *notice <= clock.notice_until).ok_or(INVALID)?;
        if self.qf1_deadlines(claim) != Some(clock) {
            return Err(INVALID);
        }
        let end = clock.liability_until.checked_add(1).ok_or(INVALID)?;
        if !self.post_final_lots_backed(claim, final_row.miner, panel.actor, terms, clock.hard_until) {
            return Err(INVALID);
        }
        for role in [MINER, PANEL, SUPPLIER] {
            let contract: Option<Contract> = read(self, row(role, claim.as_byte_slice()))?;
            if role == SUPPLIER {
                if !signed_supplier_matches(supplier, contract) {
                    return Err(INVALID);
                }
                if contract.is_none() {
                    continue;
                }
            }
            let c = contract.ok_or(INVALID)?;
            if role == PANEL
                && (c.actor, c.bond, c.index, c.cap, c.deadline)
                    != (panel.actor, panel.bond, panel.lot, panel.cap, panel.until_exclusive)
            {
                return Err(INVALID);
            }
            if (c.block, c.model, c.deadline) != (block, class, end) || (c.execution, c.profile) != (panel.execution, panel.profile) {
                return Err(INVALID);
            }
        }
        self.qf1_held_lots(claim)
    }

    /// The claim-specific service consent accepted together with the Original.
    /// This identity is disjoint from the mining and replay offences.
    pub fn qf1_supplier_liability(&self, claim: Hash64) -> Option<(Hash64, PalwBondKeyV2, u64)> {
        let c: Contract = self.kernel_route.as_ref()?.aux_row(TABLE, &row(SUPPLIER, claim.as_byte_slice()))?;
        Some((offence_id(claim, SUPPLIER, c), c.bond, c.index))
    }

    pub fn qf1_bmr1_recovery(&self, offence: Hash64) -> Option<RecoveryReceipt> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &row(COLLECTION, offence.as_byte_slice()))
    }
    pub fn qf1_bmr1_requires_consent(&self, claim: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, row(MINER, claim.as_byte_slice()))))
    }
}

fn offence_id(claim: Hash64, role: u8, contract: Contract) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/BMR1/QF1/offence/v1")
            .chain_update(claim.as_bytes())
            .chain_update([role])
            .chain_update(borsh::to_vec(&contract).expect("fixed responsibility"))
            .finalize()
            .into(),
    )
}

fn approve(b: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, claim: Hash64, miner: Contract) -> Result<(), PalwStateV2Error> {
    let Responsibility { profile, claim: signed, original_block, execution, model, actor, bond, lot, cap, until_exclusive, .. } =
        b.extras.g14_consent.ok_or(INVALID)?.0;
    let policy = b.extras.bmr1_policy.ok_or(INVALID)?;
    let owner = b.state.bond(&bond).ok_or(INVALID)?;
    let (operator, payout_at_acceptance) = (owner.operator_id, owner.payout_payload);
    if signed != claim
        || original_block != miner.block
        || execution != miner.execution
        || model != miner.model
        || profile != miner.profile
        || policy.id() != profile
        || until_exclusive != miner.deadline
        || cap != policy.panel_principal
        || operator == miner.operator
        || b.state.qf1_court_outcome(claim) == Some(Qf1CourtOutcome::Refuted)
        || b.state.qf1_bmr1_panel_terms(claim, bond, policy) != b.extras.g14_consent.map(|s| s.0)
    {
        return Err(INVALID);
    }
    let contract = Contract { actor, operator, payout_at_acceptance, bond, index: lot, cap, ..miner };
    reserve(b, point.daa_score, claim, PANEL, contract)?;
    match b.state.fast_final_cycle_terms(claim).map_err(|e| PalwStateV2Error::CarriageInconsistent(e.to_string()))? {
        Some((cycle, registration)) => {
            retain_ms_duty(b, claim, PANEL, contract, cycle, registration, b.extras.g14_consent.and_then(|v| v.1).ok_or(INVALID)?)?
        }
        None => {
            if b.extras.g14_consent.and_then(|v| v.1).is_some() {
                return Err(INVALID);
            }
        }
    }
    Ok(())
}

/// Called inside the same candidate transition as the Court fold. A refusal
/// discards the builder with both sets of writes.
pub(in crate::palw_state_v2) fn before_court(
    b: &mut TransitionBuilder<'_>,
    p: &PalwBlockContextV2,
    update: &Qf1TerminalUpdate,
) -> Result<(), PalwStateV2Error> {
    let Some(policy) = b.extras.bmr1_policy else { return Ok(()) };
    let funded_ruling = match update {
        Qf1TerminalUpdate::OpenCertified { ruling, filing, .. } => Some((ruling, b.extras.bmr1_evidence, *filing)),
        Qf1TerminalUpdate::Open(ruling) => Some((ruling, b.extras.bmr1_evidence, None)),
        Qf1TerminalUpdate::SplitFiling(part) => part.ruling.as_ref().map(|r| (r, part.evidence, Some(part.filing))),
        _ => None,
    };
    if let Some((ruling, evidence, filing)) = funded_ruling
        && ruling.refuted
        && b.state.qf1_bmr1_requires_consent(ruling.original)
    {
        let k = row(FILING, ruling.original.as_byte_slice());
        let evidence = evidence.ok_or(INVALID)?;
        let (first, _, cutoff) = match read::<(Hash64, Hash64, u64)>(&b.state, k.clone())? {
            Some(opening) => opening,
            None => {
                b.write_kernel_row_encoded_v1(TABLE, &k, Some(&(evidence, ruling.case, p.daa_score)))?;
                (evidence, ruling.case, p.daa_score)
            }
        };
        if evidence == first
            && let Some((_, payer)) = filing.and_then(|f| f.funding)
        {
            let submitted = filing_key(ruling.original, first, payer);
            b.write_kernel_row_encoded_v1(TABLE, &submitted, Some(&true))?;
            admit_finder(b, ruling.original, first, cutoff, payer)?;
        }
        return Ok(());
    }
    match update {
        Qf1TerminalUpdate::Original(o) if o.public_final && b.state.qf1_original_receipt(o.original).is_none() => {
            let (reservation, accepted) = b.extras.bmr1_funding.ok_or(INVALID)?;
            // Public admission requires a funded, certified registration for
            // closes at/after the policy cut. Historical unpaid work keeps its
            // original contract. A newly spent parent reservation fails closed.
            let Some(accepted) = accepted.filter(|daa| *daa >= policy.from_daa) else { return Ok(()) };
            let funding = b.state.bond_budget().and_then(|book| book.claim_row(&reservation)).ok_or(INVALID)?;
            if funding.accepted_daa != accepted {
                return Err(INVALID);
            }
            let intake = o.panel_intake.as_ref().ok_or(INVALID)?;
            if !funding.live
                || !funding.open
                || funding.consumed.claims != 0
                || funding.model.map(|m| m.0) != Some(o.class)
                || !match funding.origin {
                    crate::palw_bond_budget_v1::PalwBudgetOriginV1::Moe2ExecBound { close, slot, expires_at } => {
                        close == intake.close && slot == intake.slot && p.daa_score < expires_at
                    }
                    crate::palw_bond_budget_v1::PalwBudgetOriginV1::FastExecBound {
                        close,
                        slot,
                        expires_at,
                        offer,
                        offer_accepted_daa,
                        source_anchor,
                    } => {
                        let original = b.state.fast_cycle_offer(offer).map_err(|_| INVALID)?.ok_or(INVALID)?;
                        close == intake.close
                            && slot == intake.slot
                            && p.daa_score < expires_at
                            && funding.accepted_daa == offer_accepted_daa
                            && original.accepted.daa_score == offer_accepted_daa
                            && original.offer.version == 2
                            && original.offer.review.is_some()
                            && original.offer.source_anchor == source_anchor
                            && original.phase == (super::super::fast_jobs::JobPhaseV1::ExecBound { close, slot, reservation })
                    }
                    _ => false,
                }
            {
                return Err(INVALID);
            }
            let bond = o.producer.ok_or(INVALID)?;
            let backing = b.state.bond(&bond).ok_or(INVALID)?;
            let (owner, payout_at_acceptance) = (backing.operator_id, backing.payout_payload);
            let index = b.state.bmr1_source(bond).map_or(0, |s| s.sequence).checked_add(1).ok_or(INVALID)?;
            let cap = u64::try_from(funding.liability_sompi.min(policy.miner_cap.into())).map_err(|_| INVALID)?;
            if let Some(terms) = o.post_final {
                if mining_suspended(&b.state, owner) {
                    return Err(PalwStateV2Error::DeltaMismatch("post-Final Court suspended the producer from new mining"));
                }
                if cap < terms.miner_liability_sompi || policy.panel_principal < terms.panel_liability_sompi {
                    return Err(INVALID);
                }
            }
            let execution = b.extras.bmr1_execution.ok_or(INVALID)?;
            let miner = Contract {
                block: o.block,
                execution,
                model: o.class,
                profile: policy.id(),
                actor: owner,
                operator: owner,
                payout_at_acceptance,
                bond,
                index,
                cap,
                deadline: o.clocks.map_or(o.deadline, |clock| clock.liability_until + 1),
            };
            bind_court_split(b, o.original, accepted, miner.profile, APPROVED_FINDER40)?;
            reserve(b, p.daa_score, o.original, MINER, miner)?;
            if let Some(cycle) = o.fast_final {
                let registration = o.signed_local_registration.ok_or(INVALID)?.1;
                retain_ms_duty(b, o.original, MINER, miner, cycle, registration, o.fast_court_consents.ok_or(INVALID)?[0])?;
            } else if o.fast_court_consents.is_some() {
                return Err(INVALID);
            }
            if let Some(terms) = o.supplier {
                if miner.deadline > terms.max_until_exclusive {
                    return Err(INVALID);
                }
                let provider = b.state.bond(&terms.bond).ok_or(INVALID)?;
                let supplier = Contract {
                    actor: provider.operator_id,
                    operator: provider.operator_id,
                    payout_at_acceptance: provider.payout_payload,
                    bond: terms.bond,
                    index: terms.lot,
                    cap: terms.principal,
                    ..miner
                };
                reserve(b, p.daa_score, o.original, SUPPLIER, supplier)?;
                if let Some(cycle) = o.fast_final {
                    retain_ms_duty(
                        b,
                        o.original,
                        SUPPLIER,
                        supplier,
                        cycle,
                        o.signed_local_registration.ok_or(INVALID)?.1,
                        o.fast_court_consents.ok_or(INVALID)?[1],
                    )?;
                }
            }
            Ok(())
        }
        Qf1TerminalUpdate::PanelApproval(a) if b.state.qf1_panel_approval_block(a.original()).is_none() => {
            if let Some(miner) = read(&b.state, row(MINER, a.original().as_byte_slice()))? {
                approve(b, p, a.original(), miner)?;
            }
            Ok(())
        }
        Qf1TerminalUpdate::Verdict { marker, .. } => {
            let ruling: crate::palw_tb1::qf1_terminal_carrier::Qf1TerminalRuling =
                read(&b.state, key(b'V', marker))?.ok_or(INVALID)?;
            if ruling.refuted
                && b.state.qf1_case_window_open_at(ruling.original, ruling.deadline, p.daa_score)
                && b.state.qf1_bmr1_requires_consent(ruling.original)
            {
                settle(b, p, ruling.original, ruling.case)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

pub(in crate::palw_state_v2) fn settle(
    b: &mut TransitionBuilder<'_>,
    p: &PalwBlockContextV2,
    claim: Hash64,
    case: Hash64,
) -> Result<(), PalwStateV2Error> {
    let filing = read::<(Hash64, Hash64, u64)>(&b.state, row(FILING, claim.as_byte_slice()))?.ok_or(INVALID)?;
    if b.state.qf1_has_post_final_contract(claim) {
        for role in [MINER, PANEL] {
            if let Some(c) = read::<Contract>(&b.state, row(role, claim.as_byte_slice()))? {
                b.write_kernel_row_encoded_v1(TABLE, &suspension_key(c.operator, claim, role), Some(&p.block))?;
            } else if role == MINER {
                return Err(INVALID);
            }
        }
    }
    collect_roles(b, p, claim, case, filing, &[MINER, PANEL])
}

pub(in crate::palw_state_v2) fn settle_supplier(
    b: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    claim: Hash64,
    coordinate: Hash64,
    request: Hash64,
    accepted: u64,
    opportunity: Hash64,
) -> Result<(), PalwStateV2Error> {
    let (offence, _, _) = b.state.qf1_material_request_supplier(claim, coordinate).ok_or(INVALID)?;
    if b.state.qf1_supplier_liability(claim).is_none_or(|(id, _, _)| id != offence) {
        return Err(INVALID);
    }
    if b.state.qf1_bmr1_recovery(offence).is_some() {
        return Ok(());
    }
    let payment = b.state.qf1_material_payment(request).ok_or(INVALID)?;
    let evidence = Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/QF1/supplier-default/v2")
            .chain_update(offence.as_bytes())
            .chain_update(coordinate.as_bytes())
            .chain_update(request.as_bytes())
            .chain_update(payment.transaction.as_bytes())
            .chain_update(opportunity.as_bytes())
            .finalize()
            .into(),
    );
    b.write_kernel_row_encoded_v1(TABLE, &filing_key(claim, evidence, payment.payer), Some(&true))?;
    collect_roles(b, point, claim, request, (evidence, request, accepted), &[SUPPLIER])
}

/// Adjudicate an authenticated pair of contradictory signatures. The evidence
/// gate opens the case before calling this function in the same journal.
pub(in crate::palw_state_v2) fn settle_release_conflict(
    b: &mut TransitionBuilder<'_>,
    p: &PalwBlockContextV2,
    verified: &crate::palw_tb1::release_batch_carrier::common_conflict::VerifiedConflict,
) -> Result<(), PalwStateV2Error> {
    use crate::palw_tb1::release_batch_carrier::common_conflict::offence_id;
    let claim = verified.assignment;
    let offence = offence_id(claim, verified.seat);
    if b.state.consumed_offence(&offence).is_some() || b.state.qf1_bmr1_recovery(offence).is_some() {
        return Err(INVALID);
    }
    let term = b.state.tb1_common_service_duty(claim)?.ok_or(INVALID)?;
    let court = b.state.tb1_common_court_lot(claim, verified.seat, p.block)?.ok_or(INVALID)?;
    let lot = b.state.bmr1_lot(court.bond, court.index).ok_or(INVALID)?;
    let source = b.state.bmr1_source(court.bond).ok_or(INVALID)?;
    let bond = b.state.bond(&court.bond).ok_or(INVALID)?;
    let principal = bond.collateral.checked_add(bond.slashed).ok_or(INVALID)?;
    let collateral = if verified.backing_value.is_some_and(|amount| amount >= principal) { bond.collateral } else { 0 };
    let others = b
        .committed_at(&court.bond, p.daa_score)?
        .saturating_sub(u128::from(lot.remaining))
        .checked_add(b.read().accuser_ledger_v1(&court.bond, p.daa_score))
        .ok_or(INVALID)?;
    let free = u128::from(collateral).saturating_sub(others) as u64;
    let debit = source.collectible(lot, collateral).map_err(|_| INVALID)?.min(court.maximum).min(free);
    let evidence = crate::palw_offence_v1::palw_offence_evidence_digest_v1(&verified.payload);
    let (reward, burn) = if debit == 0 {
        (0, 0)
    } else {
        let (plan, opening) = b
            .state
            .bmr1_court_recovery_plan(
                offence,
                evidence,
                claim,
                claim,
                lot.owner,
                lot.purpose,
                term.exposure_sompi,
                &[CourtLot { maximum: debit, ..court }],
            )
            .map_err(|_| INVALID)?;
        let (_, next_source, next_lot, split) = opening.collect(&plan, source, lot, lot.sequence, debit).map_err(|_| INVALID)?;
        if b.slash_bond(court.bond, u128::from(debit))? != debit {
            return Err(INVALID);
        }
        b.write_kernel_row_encoded_v1(TABLE, &lot_key(court.bond, court.index), Some(&next_lot))?;
        b.write_kernel_row_encoded_v1(TABLE, &source_key(court.bond), Some(&next_source))?;
        let held = b.state.tb1_holder_balance(court.bond)?.checked_sub(debit).ok_or(INVALID)?;
        b.write_kernel_row_encoded_v1(TABLE, &holder_lease_balance_key(court.bond), (held != 0).then_some(&held))?;
        (split.finder_reserve, split.burn)
    };
    b.write_consumed_offence(
        offence,
        Some(PalwConsumedOffenceV1 {
            kind: PalwOffenceKindV1::Tb1ReleaseConflict,
            accused: court.bond.0,
            amount: term.exposure_sompi,
            collected: debit,
            accepted_daa: p.daa_score,
            execution_root: Hash64::default(),
            claim_id: claim,
        }),
    )?;
    let receipt = RecoveryReceipt {
        claim,
        decision: p.block,
        case: p.block,
        evidence_case: p.block,
        evidence,
        funding: court.bond,
        lot: court.index,
        opening_sequence: lot.sequence,
        cap: term.exposure_sompi,
        principal_debit: debit,
        finder_reserve: reward,
        initial_burn: burn,
        filing_daa: p.daa_score,
        finder_output: None,
        awarded: 0,
        terminal_burn: 0,
    };
    b.write_kernel_row_encoded_v1(TABLE, &row(COLLECTION, offence.as_byte_slice()), Some(&receipt))?;
    update_totals(b, |s| {
        s.recovered = s.recovered.checked_add(debit.into())?;
        s.finder_reserved = s.finder_reserved.checked_add(reward.into())?;
        s.court_burn = s.court_burn.checked_add(burn.into())?;
        Some(())
    })?;
    if reward > 0 {
        if !b.params.rcore_plus_active_at(p.daa_score) {
            return Err(INVALID);
        }
        if let Some(payer) = verified.filing_payer {
            b.write_kernel_row_encoded_v1(TABLE, &filing_key(claim, evidence, payer), Some(&true))?;
        }
        let reveal_until = p.daa_score.checked_add(b.params.window_receipt()).ok_or(INVALID)?;
        b.write_reward_pending(
            offence,
            Some(PalwPendingRewardV1 { amount: reward, reveal_until, evidence_id: evidence, best: None }),
        )?;
    }
    super::common_tb1::evidence_case(b, p.daa_score, claim, verified.seat, p.block, false)
}

fn collect_roles(
    b: &mut TransitionBuilder<'_>,
    p: &PalwBlockContextV2,
    claim: Hash64,
    case: Hash64,
    (evidence, evidence_case, filing_daa): (Hash64, Hash64, u64),
    roles: &[u8],
) -> Result<(), PalwStateV2Error> {
    let mut cumulative = 0u128;
    for &role in roles {
        let Some(c) = read::<Contract>(&b.state, row(role, claim.as_byte_slice()))? else { continue };
        let offence = offence_id(claim, role, c);
        if let Some(receipt) = b.state.qf1_bmr1_recovery(offence) {
            cumulative += u128::from(receipt.principal_debit);
            continue;
        }
        if p.daa_score >= c.deadline
            && !(filing_daa < c.deadline && read::<u64>(&b.state, deferred_key(claim, role))? == Some(c.deadline))
        {
            continue;
        }
        let lot = b.state.bmr1_lot(c.bond, c.index).ok_or(INVALID)?;
        let source = b.state.bmr1_source(c.bond).ok_or(INVALID)?;
        let d = duty(role)?;
        if lot.model != c.model || lot.purpose != d.purpose() || lot.owner != c.operator {
            return Err(INVALID);
        }
        let debit = if lot.remaining == 0 {
            // Retirement may already have burnt this mining lot and released
            // its funding outpoint. The independent Panel lot remains liable.
            0
        } else {
            let backing = b.state.bond(&c.bond).ok_or(INVALID)?;
            if lot.owner != backing.operator_id {
                return Err(INVALID);
            }
            let available = source.collectible(lot, backing.collateral).map_err(|_| INVALID)?;
            let committed = b.committed_at(&c.bond, p.daa_score)?;
            let others = committed
                .saturating_sub(lot.remaining.into())
                .checked_add(b.read().accuser_ledger_v1(&c.bond, p.daa_score))
                .ok_or(INVALID)?;
            let free = u128::from(backing.collateral).saturating_sub(others);
            available.min(c.cap).min(u64::try_from(free).map_err(|_| INVALID)?)
        };
        if debit > 0 {
            let (plan, initial) = b
                .state
                .bmr1_court_recovery_plan(
                    offence,
                    evidence,
                    claim,
                    c.model,
                    lot.owner,
                    d.purpose(),
                    c.cap,
                    &[CourtLot { duty: d, bond: c.bond, index: c.index, maximum: debit }],
                )
                .map_err(|_| INVALID)?;
            let (_, next, spent, _) = initial.collect(&plan, source, lot, lot.sequence, debit).map_err(|_| INVALID)?;
            if role == MINER
                && let Some(review) = review_hold::scheduled_case(&b.state, c.model)
            {
                review_hold::collect_held(b, review, lot, debit)?;
            }
            if b.slash_bond(c.bond, debit.into())? != debit {
                return Err(INVALID);
            }
            b.write_kernel_row_encoded_v1(TABLE, &source_key(c.bond), Some(&next))?;
            b.write_kernel_row_encoded_v1(TABLE, &lot_key(c.bond, c.index), Some(&spent))?;
            change_balance(b, c.bond, false, debit)?;
        }
        let previous = cumulative;
        cumulative += u128::from(debit);
        let split = claim_split(&b.state, claim)?;
        let reward = split.individual_share(previous, debit) as u64;
        let receipt = RecoveryReceipt {
            claim,
            decision: p.block,
            case,
            evidence_case,
            evidence,
            funding: c.bond,
            lot: c.index,
            opening_sequence: lot.sequence,
            cap: c.cap,
            principal_debit: debit,
            finder_reserve: reward,
            initial_burn: debit - reward,
            filing_daa,
            finder_output: None,
            awarded: 0,
            terminal_burn: 0,
        };
        if b.state.consumed_offence(&offence).is_some() {
            return Err(INVALID);
        }
        b.write_consumed_offence(
            offence,
            Some(PalwConsumedOffenceV1 {
                kind: match role {
                    MINER => PalwOffenceKindV1::ExecutorRefuted,
                    PANEL => PalwOffenceKindV1::PanelFalseValidV2,
                    SUPPLIER => PalwOffenceKindV1::DaDefault,
                    _ => return Err(INVALID),
                },
                accused: c.bond.0,
                amount: c.cap,
                collected: debit,
                accepted_daa: p.daa_score,
                execution_root: c.execution,
                claim_id: claim,
            }),
        )?;
        b.write_kernel_row_encoded_v1(TABLE, &row(COLLECTION, offence.as_byte_slice()), Some(&receipt))?;
        update_totals(b, |s| {
            s.recovered = s.recovered.checked_add(debit.into())?;
            s.finder_reserved = s.finder_reserved.checked_add(reward.into())?;
            s.court_burn = s.court_burn.checked_add((debit - reward).into())?;
            Some(())
        })?;
        if reward > 0 {
            if !b.params.rcore_plus_active_at(p.daa_score) {
                return Err(INVALID);
            }
            if let Some((committed_daa, commitment, reporter, payload)) =
                read::<(u64, Hash64, PalwBondKeyV2, Hash64)>(&b.state, row(PRIORITY, offence.as_byte_slice()))?
                && b.state.bond(&reporter).is_some_and(|r| r.payout_payload == payload)
                && independent(&b.state, offence, claim, reporter)?
            {
                let winner = PalwRewardWinnerV1 { committed_daa, commitment, reporter, payload };
                pay_finder(b, p.daa_score, offence, winner, reward)?;
                continue;
            }
            let reveal_until = p.daa_score.checked_add(b.params.window_receipt()).ok_or(INVALID)?;
            b.write_reward_pending(
                offence,
                Some(PalwPendingRewardV1 { amount: reward, reveal_until, evidence_id: evidence, best: None }),
            )?;
        }
    }
    Ok(())
}

fn still_owed(state: &PalwChainStateV2, claim: Hash64, role: u8, c: Contract) -> bool {
    let ms_held = match read::<DutyTermsV1>(state, ms_duty_key(claim, role)) {
        Ok(None) => false,
        Ok(Some(_)) => state.fast_final_ms_duty_held(claim).ok().flatten().unwrap_or(true),
        Err(_) => true,
    };
    ms_held
        || state.qf1_unresolved_post_final_duty(claim)
        || review_hold::scheduled_case(state, c.model).is_some()
        || (matches!(role, MINER | PANEL)
            && state.qf1_first_refutation(claim).is_some()
            && state.qf1_bmr1_recovery(offence_id(claim, role, c)).is_none())
}

fn release(b: &mut TransitionBuilder<'_>, claim: Hash64, role: u8, c: Contract) -> Result<(), PalwStateV2Error> {
    let d = duty(role)?;
    if role == SUPPLIER {
        crate::palw_state_v2::qf1_terminal_court::release_supplier_inputs(b, claim)?;
    }
    let lot = b.state.bmr1_lot(c.bond, c.index).ok_or(INVALID)?;
    if lot.remaining != 0 {
        move_hold(b, c.model, c.bond, d.purpose(), d.key(claim, c.bond), lot.remaining, false)?;
        change_balance(b, c.bond, false, lot.remaining)?;
    } else {
        if lot.held {
            let closed = Lot { held: false, sequence: lot.sequence.checked_add(1).ok_or(INVALID)?, ..lot };
            b.write_kernel_row_encoded_v1(TABLE, &lot_key(c.bond, c.index), Some(&closed))?;
        }
        b.write_kernel_row(TABLE, d.key(claim, c.bond), None)?;
    }
    Ok(())
}

/// Revisit one retained duty per block in key order. A persistent case cannot
/// starve a later release or force all old cases to be read on every block.
fn revisit_deferred(b: &mut TransitionBuilder<'_>, now: u64) -> Result<(), PalwStateV2Error> {
    use std::ops::Bound::{Excluded, Included};
    let prefix = row(DEFERRED_RELEASE, &[]);
    let cursor = row(RELEASE_CURSOR, &[]);
    let after: Option<(Hash64, u8)> = read(&b.state, cursor.clone())?;
    let Some(route) = &b.state.kernel_route else { return Ok(()) };
    let first = Included((TABLE, prefix.clone()));
    let end = Excluded((TABLE, cursor.clone()));
    let from = after.map_or_else(|| first.clone(), |(claim, role)| Excluded((TABLE, deferred_key(claim, role))));
    let next = route.aux.range((from, end.clone())).next().or_else(|| route.aux.range((first, end)).next());
    let Some(((_, key), raw)) = next else {
        if after.is_some() {
            b.write_kernel_row(TABLE, cursor, None)?;
        }
        return Ok(());
    };
    let id = key.strip_prefix(prefix.as_slice()).ok_or(INVALID)?;
    if id.len() != 65 {
        return Err(INVALID);
    }
    let claim = Hash64::from_bytes(id[..64].try_into().map_err(|_| INVALID)?);
    let role = id[64];
    let c: Contract = read(&b.state, row(role, claim.as_byte_slice()))?.ok_or(INVALID)?;
    if !b.state.qf1_has_post_final_contract(claim)
        || now < c.deadline
        || borsh::from_slice::<u64>(raw).map_err(|_| INVALID)? != c.deadline
    {
        return Err(INVALID);
    }
    if !still_owed(&b.state, claim, role, c) {
        release(b, claim, role, c)?;
        b.write_kernel_row(TABLE, deferred_key(claim, role), None)?;
    }
    if after != Some((claim, role)) {
        b.write_kernel_row_encoded_v1(TABLE, &cursor, Some(&(claim, role)))?;
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn sweep(b: &mut TransitionBuilder<'_>, now: u64) -> Result<(), PalwStateV2Error> {
    revisit_deferred(b, now)?;
    let low = row(EXPIRY, &[]);
    let high = expiry(now, Hash64::from_bytes([255; 64]), SUPPLIER);
    loop {
        let Some(route) = &b.state.kernel_route else { return Ok(()) };
        let Some(((_, k), _)) = route.aux.range((TABLE, low.clone())..=(TABLE, high.clone())).next() else { return Ok(()) };
        let due = k.clone();
        let suffix = due.strip_prefix(low.as_slice()).ok_or(INVALID)?;
        if suffix.len() != 73 {
            return Err(INVALID);
        }
        let claim = Hash64::from_bytes(suffix[8..72].try_into().map_err(|_| INVALID)?);
        let role = suffix[72];
        let c: Contract = read(&b.state, row(role, claim.as_byte_slice()))?.ok_or(INVALID)?;
        let at = u64::from_be_bytes(suffix[..8].try_into().map_err(|_| INVALID)?);
        if b.state.qf1_has_post_final_contract(claim) {
            if at != c.deadline
                && !(matches!(role, MINER | PANEL)
                    && at < c.deadline
                    && b.state.qf1_post_final_subject(claim).is_some()
                    && b.state.qf1_deadlines(claim).and_then(|clock| clock.notice_until.checked_add(1)) == Some(at))
            {
                return Err(INVALID);
            }
            // A timely notice also carries follow-up filing rights to the signed hard cutoff.
            let followups = b.state.qf1_first_notice(claim).is_some() && b.state.qf1_hard_end(claim).is_some_and(|end| now < end);
            if followups || still_owed(&b.state, claim, role, c) {
                b.write_kernel_row(TABLE, due, None)?;
                if now < c.deadline {
                    b.write_kernel_row_encoded_v1(TABLE, &expiry(c.deadline, claim, role), Some(&true))?;
                } else {
                    b.write_kernel_row_encoded_v1(TABLE, &deferred_key(claim, role), Some(&c.deadline))?;
                }
                continue;
            }
        } else if c.deadline != at {
            return Err(INVALID);
        }
        release(b, claim, role, c)?;
        b.write_kernel_row(TABLE, due, None)?;
    }
}

pub(in crate::palw_state_v2) fn independent(
    state: &PalwChainStateV2,
    offence: Hash64,
    claim: Hash64,
    reporter: PalwBondKeyV2,
) -> Result<bool, PalwStateV2Error> {
    let Some(who) = state.bond(&reporter) else { return Ok(false) };
    if let Some(conviction) = state.consumed_offence(&offence)
        && conviction.kind == PalwOffenceKindV1::Tb1ReleaseConflict
    {
        let Some(accused) = state.bond(&PalwBondKeyV2(conviction.accused)) else { return Ok(false) };
        return Ok(conviction.claim_id == claim
            && conviction.accused != reporter.0
            && accused.operator_id != who.operator_id
            && accused.pubkey != who.pubkey
            && accused.payout_payload != who.payout_payload);
    }
    let minimal = state.minimal_work_fault_reporter_independent(offence, claim, reporter).map_err(|_| INVALID)?;
    if minimal == Some(false) {
        return Ok(false);
    }
    let mut known_offence = match super::super::gc2_panel_v2::reporter_for_vote(state, offence, claim, reporter)? {
        Some(false) => return Ok(false),
        Some(true) => true,
        None => false,
    };
    known_offence |= minimal == Some(true);
    for role in [MINER, PANEL, SUPPLIER] {
        if let Some(c) = read::<Contract>(state, row(role, claim.as_byte_slice()))? {
            let subject = offence_id(claim, role, c) == offence;
            if role == SUPPLIER && !subject {
                continue;
            }
            known_offence |= subject;
            if c.bond == reporter
                || c.operator == who.operator_id
                || c.payout_at_acceptance == who.payout_payload
                || state.bond(&c.bond).is_some_and(|r| r.payout_payload == who.payout_payload)
            {
                return Ok(false);
            }
            if role == PANEL
                && let Ok(bytes) = who.pubkey.as_slice().try_into()
            {
                let key = libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(bytes);
                if crate::palw_tb1::panel_reply_carrier::actor_id(&key) == c.actor {
                    return Ok(false);
                }
            }
        }
    }
    Ok(known_offence)
}

pub(super) fn retiring(b: &mut TransitionBuilder<'_>, lot: Lot) -> Result<(), PalwStateV2Error> {
    if lot.purpose == Purpose::Registrant
        && let Some(amount) = registrant_amount(&b.state, lot.model)?
    {
        if amount != lot.remaining {
            return Err(INVALID);
        }
        let held = b.state.registration_exposure(&lot.funding).checked_sub(u128::from(amount)).ok_or(INVALID)?;
        b.write_registration_exposure(lot.funding, (held > 0).then_some(held))?;
        set_registrant_amount(b, lot.model, Some(0))?;
    }
    let owner = b.state.kernel_route.as_ref().and_then(|r| r.duty_lot_owners.get(&(lot.funding, lot.index))).copied();
    if let Some((tag, claim)) = owner
        && tag == Duty::Qf1Miner.tag()
    {
        let c: Contract = read(&b.state, row(MINER, claim.as_byte_slice()))?.ok_or(INVALID)?;
        if c.index != lot.index || c.bond != lot.funding || c.model != lot.model {
            return Err(INVALID);
        }
        change_balance(b, lot.funding, false, lot.remaining)?;
    }
    Ok(())
}

impl PalwChainStateV2 {
    /// Read one actual new-contract Miner hold for individually attributed CCU
    /// evidence. This neither extends a legacy duty nor issues a Slash.
    pub(crate) fn qf1_miner_ccu_liability(
        &self,
        claim: Hash64,
    ) -> Result<Option<(Hash64, Hash64, PalwBondKeyV2, u64)>, PalwStateV2Error> {
        let Some(v) = self.qf1_retained_miner_ccu_liability(claim)? else { return Ok(None) };
        if !self.bmr1_lot(v.2, v.3).ok_or(INVALID)?.held {
            return Err(INVALID);
        }
        Ok(Some(v))
    }
    /// The original consent and exact lot remain authentic after release.
    pub(crate) fn qf1_retained_miner_ccu_liability(
        &self,
        claim: Hash64,
    ) -> Result<Option<(Hash64, Hash64, PalwBondKeyV2, u64)>, PalwStateV2Error> {
        let Some((cycle, registration)) = self.fast_final_cycle_terms(claim).map_err(|_| INVALID)? else {
            return Ok(None);
        };
        let c: Contract = read(self, row(MINER, claim.as_byte_slice()))?.ok_or(INVALID)?;
        let terms: DutyTermsV1 = read(self, ms_duty_key(claim, MINER))?.ok_or(INVALID)?;
        terms.check_cycle(cycle, registration, claim).map_err(PalwStateV2Error::DeltaMismatch)?;
        let original = self.gc2_original_source(claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
        let lot = self.bmr1_lot(c.bond, c.index).ok_or(INVALID)?;
        if !matches_ms_contract(terms, MINER, c)
            || c.block != original.original_block
            || c.execution != original.work.execution_anchor
            || if lot.held {
                read::<(PalwBondKeyV2, u64)>(self, Duty::Qf1Miner.key(claim, c.bond))? != Some((c.bond, c.index))
            } else {
                read::<(PalwBondKeyV2, u64)>(self, Duty::Qf1Miner.key(claim, c.bond))?.is_some()
            }
            || lot.model != c.model
            || lot.owner != c.operator
            || lot.funding != c.bond
            || lot.index != c.index
            || lot.purpose != Duty::Qf1Miner.purpose()
            || lot.remaining > c.cap
        {
            return Err(INVALID);
        }
        Ok(Some((c.operator, c.actor, c.bond, c.index)))
    }

    /// Stable key for the existing reporter commitment/reveal transaction.
    pub fn qf1_bmr1_offence(&self, claim: Hash64, panel: bool) -> Option<Hash64> {
        let role = if panel { PANEL } else { MINER };
        let c: Contract = self.kernel_route.as_ref()?.aux_row(TABLE, &row(role, claim.as_byte_slice()))?;
        Some(offence_id(claim, role, c))
    }

    pub fn qf1_bmr1_panel_terms(
        &self,
        claim: Hash64,
        bond: PalwBondKeyV2,
        policy: crate::palw_bmr1_consent::Policy,
    ) -> Option<Responsibility> {
        let c: Contract = self.kernel_route.as_ref()?.aux_row(TABLE, &row(MINER, claim.as_byte_slice()))?;
        let draw = self.qf1_panel_draw(claim)?;
        let [actor] = draw.selected.as_slice() else { return None };
        if policy.id() != c.profile || draw.original_block != c.block {
            return None;
        }
        let lot = match super::panel_v2::selected_g14_lot_v2(self, claim, bond).ok()? {
            Some((_, _, lot, _)) => lot.index,
            None => self.bmr1_source_checked_v1(bond).ok()?.map_or(0, |s| s.sequence).checked_add(1)?,
        };
        Some(Responsibility {
            chain: draw.chain,
            profile: c.profile,
            claim,
            original_block: c.block,
            execution: c.execution,
            model: c.model,
            certificate: draw.certificate,
            duty: draw.duty,
            actor: *actor,
            bond,
            lot,
            cap: policy.panel_principal,
            until_exclusive: c.deadline,
        })
    }
}

impl Qf1TerminalUpdate {
    /// Before the fold, intersect the original funding contract with the
    /// candidate UTXO view. A sibling spend cannot back a new obligation.
    pub fn bmr1_funding_available(
        &self,
        state: &PalwChainStateV2,
        policy: crate::palw_bmr1_consent::Policy,
        reservation: Option<(Hash64, Option<u64>)>,
        consent: Option<crate::palw_bmr1_consent::VerifiedConsent>,
        mut unspent: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
    ) -> bool {
        let bond = match self {
            Self::Original(o) if o.public_final => {
                let Some((_, accepted)) = reservation else {
                    return false;
                };
                if accepted.is_none_or(|daa| daa < policy.from_daa) {
                    return true;
                }
                if let Some(terms) = o.supplier {
                    let Some(backing) = state.bond(&terms.bond) else { return false };
                    let Some(total) = backing.collateral.checked_add(backing.slashed) else { return false };
                    if unspent(&terms.bond.0).is_none_or(|value| value < total) {
                        return false;
                    }
                }
                o.producer
            }
            Self::PanelApproval(a) if state.qf1_bmr1_requires_consent(a.original()) => {
                consent.filter(|s| s.0.claim == a.original()).map(|s| s.0.bond)
            }
            _ => return true,
        };
        bond.and_then(|bond| state.bond(&bond).zip(unspent(&bond.0)))
            .is_some_and(|(record, value)| record.collateral.checked_add(record.slashed).is_some_and(|total| value >= total))
    }
}

// A second settlement cannot remove a pending reserve without accounting
// for its terminal disposition. Legacy offences without a receipt are unchanged.
pub(in crate::palw_state_v2) fn has_court_reserve(state: &PalwChainStateV2, id: Hash64) -> bool {
    state.kernel_route.as_ref().is_some_and(|r| {
        [PRODUCER_RECOVERY, COLLECTION].into_iter().any(|tag| r.aux.contains_key(&(TABLE, row(tag, id.as_byte_slice()))))
    })
}

pub(in crate::palw_state_v2) fn finish_distribution(
    b: &mut TransitionBuilder<'_>,
    offence: Hash64,
    amount: u64,
    payee: Option<Hash64>,
) -> Result<(), PalwStateV2Error> {
    let key = row(COLLECTION, offence.as_byte_slice());
    let Some(mut receipt) = read::<RecoveryReceipt>(&b.state, key.clone())? else {
        return producer_award::finish(b, offence, amount, payee);
    };
    if b.state.reward_pending(&offence).is_some()
        || receipt.finder_output.is_some()
        || amount == 0
        || receipt.finder_reserve != amount
        || receipt.awarded != 0
        || receipt.terminal_burn != 0
        || receipt.initial_burn.checked_add(amount) != Some(receipt.principal_debit)
    {
        return Err(INVALID);
    }
    update_totals(b, |s| {
        s.finder_reserved = s.finder_reserved.checked_sub(amount.into())?;
        if payee.is_some() {
            s.finder_awarded = s.finder_awarded.checked_add(amount.into())?;
        } else {
            s.court_burn = s.court_burn.checked_add(amount.into())?;
        }
        Some(())
    })?;
    receipt.finder_output = payee;
    if payee.is_some() {
        receipt.awarded = amount;
    } else {
        receipt.terminal_burn = amount;
    }
    b.write_kernel_row_encoded_v1(TABLE, &key, Some(&receipt))
}

fn filing_key(claim: Hash64, evidence: Hash64, payer: Hash64) -> Vec<u8> {
    row(FILED_BY, &[claim.as_byte_slice().as_slice(), evidence.as_byte_slice(), payer.as_byte_slice()].concat())
}

pub(in crate::palw_state_v2) fn submitted(
    state: &PalwChainStateV2,
    receipt: RecoveryReceipt,
    reporter: PalwBondKeyV2,
) -> Result<bool, PalwStateV2Error> {
    let Some(bond) = state.bond(&reporter) else { return Ok(false) };
    let payer = kaspa_hashes::blake2b_512_address_payload(&bond.pubkey);
    Ok(read::<bool>(state, filing_key(receipt.claim, receipt.evidence, payer))? == Some(true))
}

fn admit_finder(
    b: &mut TransitionBuilder<'_>,
    claim: Hash64,
    evidence: Hash64,
    cutoff: u64,
    payer: Hash64,
) -> Result<(), PalwStateV2Error> {
    let Some(opening) = b.extras.bmr1_finder else { return Ok(()) };
    let Some(record) = b.state.bond(&opening.reporter) else { return Ok(()) };
    if kaspa_hashes::blake2b_512_address_payload(&record.pubkey) != payer {
        return Ok(());
    }
    let payload = record.payout_payload;
    for (role, salt) in [(MINER, opening.miner_salt), (PANEL, opening.panel_salt)] {
        let Some(c) = read::<Contract>(&b.state, row(role, claim.as_byte_slice()))? else { continue };
        let offence = offence_id(claim, role, c);
        if b.state.consumed_offence(&offence).is_some() || !independent(&b.state, offence, claim, opening.reporter)? {
            continue;
        }
        let commitment = palw_reporter_commitment_v1(&offence, &evidence, &opening.reporter, &salt);
        let Some(prior) = b.state.reporter_commitment_of(&commitment, &opening.reporter) else { continue };
        if prior.committed_daa >= cutoff {
            continue;
        }
        let candidate = (prior.committed_daa, commitment, opening.reporter, payload);
        let k = row(PRIORITY, offence.as_byte_slice());
        if read(&b.state, k.clone())?.is_none_or(|best| candidate < best) {
            b.write_kernel_row_encoded_v1(TABLE, &k, Some(&candidate))?;
        }
    }
    Ok(())
}

fn pay_finder(
    b: &mut TransitionBuilder<'_>,
    now: u64,
    offence: Hash64,
    winner: PalwRewardWinnerV1,
    amount: u64,
) -> Result<(), PalwStateV2Error> {
    use crate::palw_settlement_once_v1::{
        PalwSettlementConsumerV1, PalwSettlementDebitV1, PalwSettlementLegV1, PalwSettlementObligationV1,
    };
    if b.state.reward_pending(&offence).is_some()
        || b.state.reporter_reward(&offence).is_some()
        || b.state.pending_payout(&crate::palw_vesting_v1::palw_reporter_payout_key_v1(&offence)).is_some()
    {
        return Err(INVALID);
    }
    b.bind_native_reporter_v1(now, offence, winner, amount, now)?;
    let once = b.settle_once_liable_v1(
        now,
        PalwSettlementObligationV1::of(PalwSettlementLegV1::ReporterAward, offence.as_bytes()),
        PalwSettlementConsumerV1::ReporterReveal,
        amount,
        PalwSettlementDebitV1::Held { amount },
        palw_settlement_liability_fold_v1::PalwLegLiabilityV1::NoLiableClaim("QF1 collected finder award"),
    )?;
    if !once.pays() {
        return Err(INVALID);
    }
    if !b.award_native_reporter_v1(now, offence, winner, amount)? {
        b.write_reporter_reward(offence, Some(PalwPayoutV2 { payload: winner.payload, amount }))?;
    }
    b.note_vesting(crate::palw_vesting_v1::PalwVestingNoteV1::ReporterAwarded {
        offence_id: offence,
        reporter: winner.reporter,
        payload: winner.payload,
        sompi: amount,
    })?;
    let mut counters = b.state.reporter_counters;
    counters.awarded_sompi = counters.awarded_sompi.checked_add(u128::from(amount)).ok_or(INVALID)?;
    b.write_reporter_counters(counters)?;
    finish_distribution(b, offence, amount, Some(winner.payload))
}

pub(crate) fn award_service_key(claim: &[u8]) -> Vec<u8> {
    row(AWARD_SERVICE, claim)
}

pub(in crate::palw_state_v2) fn service_key(policy: Hash64, period: u64) -> Vec<u8> {
    row(SERVICE, &[policy.as_byte_slice().as_slice(), &period.to_be_bytes()].concat())
}

pub(crate) fn public_service_plan(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    policy: Hash64,
    period: u64,
) -> std::io::Result<Option<(Hash64, crate::palw_tb1::mad2_admission::service::Plan)>> {
    route
        .aux
        .get(&(TABLE, service_key(policy, period)))
        .map(|bytes| crate::palw_state_v2::moe3_award::decode_service_plan(period, bytes))
        .transpose()
}

impl PalwChainStateV2 {
    pub fn read_bmr1_service_plan(
        &self,
        policy: Option<crate::palw_bmr1_consent::Policy>,
        period: u64,
    ) -> Result<Option<(Hash64, crate::palw_tb1::mad2_admission::service::Plan)>, PalwStateV2Error> {
        let Some(policy) = policy else { return self.read_service_plan(period) };
        let route = self.kernel_route.as_ref().ok_or(INVALID)?;
        public_service_plan(route, policy.id(), period).map_err(|error| PalwStateV2Error::CarriageInconsistent(error.to_string()))
    }
}

pub(in crate::palw_state_v2) fn fold_service(
    b: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    update: &Qf1TerminalUpdate,
) -> Result<bool, PalwStateV2Error> {
    let (Some(policy), Qf1TerminalUpdate::Moe3ServicePlan(authorization)) = (b.extras.bmr1_policy, update) else { return Ok(false) };
    let plan = &authorization.plan;
    let authority = authorization.authority.block;
    if parent.last_point().map(|p| p.block) != Some(plan.parent)
        || policy.period(point.daa_score).and_then(|n| n.checked_add(1)) != Some(plan.period)
        || b.state.mad2_admission_authority() != Some(authorization.authority)
        || b.state.read_bmr1_service_plan(Some(policy), plan.period)?.is_some()
    {
        return Err(INVALID);
    }
    if b.extras.model_review_limit_daa.is_some() {
        b.write_kernel_row_encoded_v1(
            TABLE,
            &[crate::palw_state_v2::common_admission::DECISION_WITNESS, point.block.as_byte_slice()].concat(),
            Some(&authorization.witness),
        )?;
    }
    b.write_kernel_row_encoded_v1(TABLE, &service_key(policy.id(), plan.period), Some(&(authority, plan)))?;
    Ok(true)
}

/// The Court owner may accept its authenticated public transitions when the
/// public network has pinned their economic contract. Individual update arms
/// continue to check their own selected-parent receipts, signatures and clocks.
pub(in crate::palw_state_v2) fn public_court_update(extras: &PalwTransitionExtrasV1, update: &Qf1TerminalUpdate) -> bool {
    extras.bmr1_policy.is_some()
        && matches!(
            update,
            Qf1TerminalUpdate::Original(_)
                | Qf1TerminalUpdate::PanelApproval(_)
                | Qf1TerminalUpdate::Verdict { .. }
                | Qf1TerminalUpdate::OpenCertified { .. }
                | Qf1TerminalUpdate::PanelDraw(_)
                | Qf1TerminalUpdate::PanelCertificate { .. }
                | Qf1TerminalUpdate::PanelClose(..)
                | Qf1TerminalUpdate::SplitFiling(_)
                | Qf1TerminalUpdate::ParameterPiece(_)
                | Qf1TerminalUpdate::PanelMismatch(_)
                | Qf1TerminalUpdate::MaterialOpened(_)
                | Qf1TerminalUpdate::MaterialAnswered(_)
                | Qf1TerminalUpdate::SuccessFinal(_)
                | Qf1TerminalUpdate::ExecCertificate(_)
                | Qf1TerminalUpdate::ExecClose(..)
                | Qf1TerminalUpdate::CommonAuthority { .. }
                | Qf1TerminalUpdate::CommonOpening(..)
                | Qf1TerminalUpdate::CommonDecision(_)
                | Qf1TerminalUpdate::CommonConflict(_)
                | Qf1TerminalUpdate::Preparation(_)
                | Qf1TerminalUpdate::CommonRecovery(..)
                | Qf1TerminalUpdate::T12Enrollment(_)
                | Qf1TerminalUpdate::CommonDutyKeys(_)
                | Qf1TerminalUpdate::CommonRoleFreeze(_)
                | Qf1TerminalUpdate::SelectedRoleFreeze(_)
                | Qf1TerminalUpdate::MinimalOperatorRegistration(_)
                | Qf1TerminalUpdate::MinimalReview(_)
                | Qf1TerminalUpdate::FastCycleLease(_)
                | Qf1TerminalUpdate::FastJobOffer(_)
                | Qf1TerminalUpdate::FastCyclePacket(_)
                | Qf1TerminalUpdate::FastCyclePublication(_)
                | Qf1TerminalUpdate::FastExecClose(_)
                | Qf1TerminalUpdate::CommonHandover(..)
                | Qf1TerminalUpdate::CommonReleaseConflict(_)
                | Qf1TerminalUpdate::CommonRoleAssignment(..)
                | Qf1TerminalUpdate::CommonJointReady(..)
                | Qf1TerminalUpdate::SelectedJoint(_)
                | Qf1TerminalUpdate::HolderLeaseOpen(_)
                | Qf1TerminalUpdate::HolderLeaseExpire(_)
        )
}

/// Selected-branch counters for accounting consumers. A finder award may still
/// be in the native payout queue. Count its eventual UTXO once at that queue.
#[derive(Clone, Copy, Default, Debug, BorshSerialize, BorshDeserialize)]
pub struct SupplyTotals {
    pub recovered: u128,
    pub finder_reserved: u128,
    pub finder_awarded: u128,
    pub court_burn: u128,
    pub retirement_burn: u128,
    pub cancelled_unissued: u128,
}
wire_struct!(SupplyTotals; u128, u128, u128, u128, u128, u128);

impl PalwChainStateV2 {
    pub fn bmr1_supply_totals(&self) -> Result<SupplyTotals, PalwStateV2Error> {
        Ok(read(self, row(TOTALS, &[]))?.unwrap_or_default())
    }
}

fn update_totals(b: &mut TransitionBuilder<'_>, update: impl FnOnce(&mut SupplyTotals) -> Option<()>) -> Result<(), PalwStateV2Error> {
    let mut totals = b.state.bmr1_supply_totals()?;
    update(&mut totals).ok_or(INVALID)?;
    if totals.finder_reserved.checked_add(totals.finder_awarded).and_then(|v| v.checked_add(totals.court_burn))
        != Some(totals.recovered)
    {
        return Err(INVALID);
    }
    b.write_kernel_row_encoded_v1(TABLE, &row(TOTALS, &[]), Some(&totals))
}

pub(in crate::palw_state_v2) fn record_retirement(
    b: &mut TransitionBuilder<'_>,
    actual_burn: u128,
    unissued: u128,
) -> Result<(), PalwStateV2Error> {
    update_totals(b, |s| {
        s.retirement_burn = s.retirement_burn.checked_add(actual_burn)?;
        s.cancelled_unissued = s.cancelled_unissued.checked_add(unissued)?;
        Some(())
    })
}

/// Mirror only live, unspent EXEC reward rights. The native budget row remains
/// available as evidence throughout the original Court horizon.
pub(in crate::palw_state_v2) fn observe_exec_rights(
    b: &mut TransitionBuilder<'_>,
    writes: &[crate::palw_bond_budget_v1::PalwBudgetWriteV1],
) -> Result<(), PalwStateV2Error> {
    use crate::palw_bond_budget_v1::*;
    let Some(policy) = b.extras.bmr1_policy else { return Ok(()) };
    for write in writes {
        let PalwBudgetWriteV1::Row { table: PALW_BUDGET_TABLE_CLAIMS_V1, key, old, new } = write else { continue };
        let live = |raw: Option<&Vec<u8>>| -> Result<Option<Hash64>, PalwStateV2Error> {
            let Some(raw) = raw else { return Ok(None) };
            let r: PalwBudgetClaimRowV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            if r.accepted_daa < policy.from_daa
                || !r.open
                || !r.live
                || r.consumed.claims != 0
                || !matches!(r.origin, PalwBudgetOriginV1::Moe2ExecBound { .. })
            {
                return Ok(None);
            }
            Ok(Some(r.model.ok_or(INVALID)?.0))
        };
        let before = live(old.as_ref())?;
        let after = live(new.as_ref())?;
        if before != after {
            let id: Hash64 = borsh::from_slice(key).map_err(|_| INVALID)?;
            for (model, present) in [(before, false), (after, true)] {
                if let Some(model) = model {
                    if b.state.bmr1_retirement(model).is_some() {
                        if present {
                            return Err(INVALID);
                        }
                        continue;
                    }
                    let mut k = row(EXEC_RIGHT, model.as_byte_slice());
                    k.extend_from_slice(id.as_byte_slice());
                    b.write_kernel_row_encoded_v1(TABLE, &k, present.then_some(&true))?;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn exec_rights(state: &PalwChainStateV2, model: Hash64, limit: u32) -> Result<Vec<(Vec<u8>, Hash64)>, PalwStateV2Error> {
    let prefix = row(EXEC_RIGHT, model.as_byte_slice());
    let route = state.kernel_route.as_ref().ok_or(INVALID)?;
    let mut rights = Vec::new();
    for ((_, k), _) in route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
        if rights.len() >= limit as usize {
            return Err(INVALID);
        }
        let id = Hash64::from_bytes(k[prefix.len()..].try_into().map_err(|_| INVALID)?);
        rights.push((k.clone(), id));
    }
    Ok(rights)
}

#[cfg(test)]
mod suspension_tests {
    use super::*;
    use crate::palw_state_v2::qf1_terminal_court::{POST_FINAL_CONTRACT, key};
    use crate::palw_tb1::qf1_terminal_carrier::{Qf1FilingSource, Qf1RefutationReceipt};

    #[test]
    fn gc2_award_witness_binds_the_semantic_parent_and_actual_state_root() {
        use crate::header::{GC2_HEADER_VERSION, Gc2HeaderExtension, Header};
        use crate::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2;
        let params = &crate::config::params::TESTNET_PARAMS;
        let id = Hash64::from_u64_word;
        let (parent, sibling) = (id(11), id(12));
        let mut state = PalwChainStateV2::genesis();
        state.last_point = Some(PalwBlockContextV2 { block: parent, daa_score: 10, blue_score: 7, subsidy: 0 });
        let root = PalwCommittedOpeningV2::of(&state, params).unwrap().committed_root();
        let header = Header::new_finalized(
            GC2_HEADER_VERSION,
            vec![vec![parent, sibling]].try_into().unwrap(),
            id(13),
            id(14),
            id(15),
            100,
            0x207fffff,
            17,
            crate::palw_heartbeat_v1::PALW_HEARTBEAT_ALGO_ID,
            11,
            0u64.into(),
            8,
            id(16),
        )
        .with_palw_state_root(root)
        .with_gc2_extension(Gc2HeaderExtension { contract_id: id(17), security_parent: parent, ordered_acceptance_root: id(18) })
        .unwrap();
        assert!(check_award_carriage(params, &state, &header).is_ok());
        let sibling_header =
            header.clone().with_gc2_extension(Gc2HeaderExtension { security_parent: sibling, ..header.gc2_extension }).unwrap();
        assert!(check_award_carriage(params, &state, &sibling_header).is_err());
        let wrong_root = header.clone().with_palw_state_root(id(19));
        assert!(check_award_carriage(params, &state, &wrong_root).is_err());
        let mut bad_id = header;
        bad_id.hash = id(20);
        assert!(check_award_carriage(params, &state, &bad_id).is_err());
    }

    #[test]
    fn optional_supplier_hold_must_match_the_original_consent() {
        use crate::palw_tb1::material_supplier::SupplierTerms;
        let id = Hash64::from_u64_word;
        let bond = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(1), 2));
        let signed = SupplierTerms { bond, lot: 3, principal: 4, maximum_total_fee: 5, max_until_exclusive: 21 };
        let held = Contract {
            block: id(6),
            execution: id(7),
            model: id(8),
            profile: id(9),
            actor: id(10),
            operator: id(10),
            payout_at_acceptance: id(11),
            bond,
            index: 3,
            cap: 4,
            deadline: 20,
        };
        assert!(signed_supplier_matches(None, None));
        assert!(signed_supplier_matches(Some(signed), Some(held)));
        assert!(!signed_supplier_matches(Some(signed), None));
        assert!(!signed_supplier_matches(None, Some(held)));
        for changed in [
            Contract { index: 4, ..held },
            Contract { cap: 3, ..held },
            Contract { bond: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(1), 3)), ..held },
        ] {
            assert!(!signed_supplier_matches(Some(signed), Some(changed)));
        }
    }

    #[test]
    fn contested_expiry_retains_the_lot_and_other_releases_continue() {
        use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
        let id = Hash64::from_u64_word;
        let (pending, clean, owner) = (id(1), id(2), id(3));
        let mut state = PalwChainStateV2::genesis();
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(4), id(5)), None, Default::default());
        let terms = PostFinalTerms { last_final_daa: 4, notice_width_daa: 3, miner_liability_sompi: 1, panel_liability_sompi: 1 };
        for (index, claim) in [(1, pending), (2, clean)] {
            let bond = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(6), 0));
            let c = Contract {
                block: id(7),
                execution: id(8),
                model: id(9),
                profile: id(10),
                actor: owner,
                operator: owner,
                payout_at_acceptance: id(11),
                bond,
                index,
                cap: 1,
                deadline: 20,
            };
            let lot = Lot {
                funding: bond,
                owner,
                index,
                model: c.model,
                purpose: Purpose::Mining,
                remaining: 0,
                liability_until: None,
                held: true,
                sequence: 1,
            };
            route.aux.insert(
                (TABLE, [POST_FINAL_CONTRACT.as_slice(), claim.as_byte_slice()].concat()),
                borsh::to_vec(&(terms, id(12))).unwrap(),
            );
            route.aux.insert((TABLE, row(MINER, claim.as_byte_slice())), borsh::to_vec(&c).unwrap());
            route.aux.insert((TABLE, lot_key(bond, index)), borsh::to_vec(&lot).unwrap());
            route.aux.insert((TABLE, expiry(20, claim, MINER)), borsh::to_vec(&true).unwrap());
        }
        let status = key(b'O', &pending.as_bytes());
        route.aux.insert((TABLE, status.clone()), borsh::to_vec(&(1u32, false)).unwrap());
        state.kernel_route = Some(route);
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, id(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1::default();
        let mut b = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        sweep(&mut b, 19).unwrap();
        let bond = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(6), 0));
        assert!(b.state.bmr1_lot(bond, 2).unwrap().held);
        sweep(&mut b, 20).unwrap();
        assert!(b.state.bmr1_lot(bond, 1).unwrap().held);
        assert!(!b.state.bmr1_lot(bond, 2).unwrap().held);
        assert_eq!(read::<u64>(&b.state, deferred_key(pending, MINER)).unwrap(), Some(20));
        check_suspensions(b.state.kernel_route.as_ref().unwrap()).unwrap();
        sweep(&mut b, 21).unwrap();
        assert!(b.state.bmr1_lot(bond, 1).unwrap().held);
        b.write_kernel_row(TABLE, status, None).unwrap();
        sweep(&mut b, 22).unwrap();
        assert!(!b.state.bmr1_lot(bond, 1).unwrap().held);
        assert_eq!(read::<u64>(&b.state, deferred_key(pending, MINER)).unwrap(), None);
        sweep(&mut b, 23).unwrap();
        assert_eq!(read::<(Hash64, u8)>(&b.state, row(RELEASE_CURSOR, &[])).unwrap(), None);
    }

    #[test]
    fn timely_post_final_filing_collects_both_retained_lots_once() {
        for (cut, expected) in [(None, 98), (Some(3), 98), (Some(2), 79), (Some(1), 79)] {
            check_post_final_split(cut, expected);
        }
    }

    fn check_post_final_split(cut: Option<u64>, expected: u128) {
        use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
        let id = Hash64::from_u64_word;
        let claim = id(1);
        let model = id(2);
        let terms = PostFinalTerms { last_final_daa: 4, notice_width_daa: 3, miner_liability_sompi: 101, panel_liability_sompi: 99 };
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(3), id(4)), None, Default::default()));
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, id(1), 4, 1000, 100, 1000, 0)
            .unwrap()
            .with_rcore_plus_mirrors(Some(0), 100, Vec::new());
        let extras = PalwTransitionExtrasV1::default();
        let mut b = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        b.write_kernel_row_encoded_v1(TABLE, &[POST_FINAL_CONTRACT.as_slice(), claim.as_byte_slice()].concat(), Some(&(terms, id(5))))
            .unwrap();
        let pending = key(b'O', &claim.as_bytes());
        b.write_kernel_row_encoded_v1(TABLE, &pending, Some(&(1u32, false))).unwrap();
        let foreign = Finder40Fence { network_domain: id(99), responsibility_profile: id(8), activation_daa: 1 };
        bind_court_split(&mut b, claim, 2, id(8), Some(foreign)).unwrap();
        assert_eq!(claim_split(&b.state, claim).unwrap(), CourtSplit::Legacy49);
        let rule = cut.map(|activation_daa| Finder40Fence { network_domain: id(3), responsibility_profile: id(8), activation_daa });
        if expected == 79 {
            assert!(bind_court_split(&mut b, claim, 2, id(9), rule).is_err());
        }
        bind_court_split(&mut b, claim, 2, id(8), rule).unwrap();
        if expected == 79 {
            assert_eq!(claim_split(&b.state, claim).unwrap(), CourtSplit::Finder40);
            assert_eq!(claim_split(&state, claim).unwrap(), CourtSplit::Legacy49);
            assert!(bind_court_split(&mut b, claim, 2, id(8), rule).is_err());
        }
        let mut duties = Vec::new();
        for (role, cap) in [(MINER, 101), (PANEL, 99)] {
            let owner = id(u64::from(role) + 100);
            let bond = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(owner, 0));
            b.write_bond(
                bond,
                Some(PalwBondStateV2 {
                    pubkey: vec![],
                    operator_id: owner,
                    collateral: 100_000,
                    slashed: 0,
                    status: PalwBondStatusV2::Active,
                    registered_daa: 0,
                    payout_payload: owner,
                    capable_classes: Default::default(),
                }),
            )
            .unwrap();
            let contract = Contract {
                block: id(6),
                execution: id(7),
                model,
                profile: id(8),
                actor: owner,
                operator: owner,
                payout_at_acceptance: owner,
                bond,
                index: 1,
                cap,
                deadline: 20,
            };
            reserve(&mut b, 2, claim, role, contract).unwrap();
            duties.push((role, contract));
        }
        sweep(&mut b, 20).unwrap();
        let point = PalwBlockContextV2 { block: id(9), daa_score: 21, blue_score: 21, subsidy: 0 };
        let roles = [MINER, PANEL];
        collect_roles(&mut b, &point, claim, id(10), (id(11), id(12), 20), &roles).unwrap();
        assert_eq!(b.state.bmr1_supply_totals().unwrap().recovered, 0);
        let filing = (id(11), id(12), 7u64);
        b.write_kernel_row_encoded_v1(TABLE, &row(FILING, claim.as_byte_slice()), Some(&filing)).unwrap();
        for _ in 0..2 {
            collect_roles(&mut b, &point, claim, id(10), filing, &roles).unwrap();
        }
        let totals = b.state.bmr1_supply_totals().unwrap();
        assert_eq!((totals.recovered, totals.finder_reserved, totals.court_burn), (200, expected, 200 - expected));
        // Two separate offences with 101 and 99 collected. Legacy rounds
        // across the filing. The new plan floors each offender independently.
        accounting::audit(&b.state, rule).unwrap();
        let journal: Vec<PalwDeltaEntryV2> = borsh::from_slice(&borsh::to_vec(&b.entries).unwrap()).unwrap();
        let root = b.state.state_root();
        for entry in journal.iter().rev() {
            apply_delta_entry(&mut b.state, entry, true).unwrap();
        }
        assert_eq!(b.state.state_root(), state.state_root());
        accounting::audit(&b.state, rule).unwrap();
        for entry in &journal {
            apply_delta_entry(&mut b.state, entry, false).unwrap();
        }
        assert_eq!(b.state.state_root(), root);
        accounting::audit(&b.state, rule).unwrap();
        if expected == 79 {
            assert!(accounting::audit(&b.state, None).is_err());
            let mut wrong = b.state.clone();
            wrong.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, row(FINDER40, claim.as_byte_slice())));
            assert!(accounting::audit(&wrong, rule).is_err());
        }
        for (role, c) in duties {
            let receipt = b.state.qf1_bmr1_recovery(offence_id(claim, role, c)).unwrap();
            assert_eq!(
                (receipt.principal_debit, receipt.finder_reserve, receipt.filing_daa),
                (c.cap, if expected == 98 { 49 } else { c.cap * 40 / 100 }, 7)
            );
            let bond = b.state.bond(&c.bond).unwrap();
            assert_eq!((bond.collateral, bond.slashed), (100_000 - c.cap, c.cap));
            assert_eq!(b.state.bmr1_lot(c.bond, c.index).unwrap().remaining, 0);
            let offence = offence_id(claim, role, c);
            let payout = PalwPayoutV2 { payload: id(40), amount: receipt.finder_reserve };
            let queue = crate::palw_vesting_v1::palw_reporter_payout_key_v1(&offence);
            let mut inconsistent = b.state.clone();
            inconsistent.reporter_rewards.insert(offence, payout);
            assert!(accounting::audit(&inconsistent, rule).is_err());
            assert!(finish_distribution(&mut b, offence, payout.amount, None).is_err());
            b.write_reward_pending(offence, None).unwrap();
            let mut paid = TransitionBuilder::new(&b.state, &params, false, false, false, false, &extras);
            paid.write_reporter_reward(offence, Some(payout)).unwrap();
            finish_distribution(&mut paid, offence, payout.amount, Some(payout.payload)).unwrap();
            accounting::audit(&paid.state, rule).unwrap();
            paid.state.pending_payouts.insert(queue, payout);
            assert!(accounting::audit(&paid.state, rule).is_err());
            paid.state.reporter_rewards.remove(&offence);
            accounting::audit(&paid.state, rule).unwrap();
            paid.state.pending_payouts.insert(queue, PalwPayoutV2 { amount: payout.amount + 1, ..payout });
            assert!(accounting::audit(&paid.state, rule).is_err());
            paid.state.pending_payouts.insert(queue, PalwPayoutV2 { payload: id(41), ..payout });
            assert!(accounting::audit(&paid.state, rule).is_err());
            paid.state.pending_payouts.remove(&queue);
            accounting::audit(&paid.state, rule).unwrap();
            assert!(accounting::audit(&b.state, rule).is_err());
            finish_distribution(&mut b, offence, receipt.finder_reserve, None).unwrap();
            assert!(finish_distribution(&mut b, offence, receipt.finder_reserve, None).is_err());
            accounting::audit(&b.state, rule).unwrap();
            let mut burned = b.state.clone();
            burned.pending_payouts.insert(queue, payout);
            assert!(accounting::audit(&burned, rule).is_err());
        }
        assert_eq!(b.state.bmr1_supply_totals().unwrap().court_burn, 200);
    }

    #[test]
    fn restored_suspension_requires_the_original_verdict_and_signed_role() {
        let id = |n| Hash64::from_bytes([n; 64]);
        let (claim, operator, decision) = (id(1), id(2), id(3));
        let mut state = PalwChainStateV2::genesis();
        let mut route = crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(
            crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(id(7), id(8)),
            None,
            Default::default(),
        );
        let terms = PostFinalTerms { last_final_daa: 10, notice_width_daa: 7, miner_liability_sompi: 1, panel_liability_sompi: 1 };
        let contract = Contract {
            block: id(4),
            execution: id(5),
            model: id(6),
            profile: id(7),
            actor: operator,
            operator,
            payout_at_acceptance: id(8),
            bond: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(9), 0)),
            index: 1,
            cap: 1,
            deadline: 20,
        };
        route.aux.insert(
            (TABLE, [POST_FINAL_CONTRACT.as_slice(), claim.as_byte_slice()].concat()),
            borsh::to_vec(&(terms, id(10))).unwrap(),
        );
        route.aux.insert((TABLE, row(MINER, claim.as_byte_slice())), borsh::to_vec(&contract).unwrap());
        let mark = (TABLE, suspension_key(operator, claim, MINER));
        let verdict = (TABLE, key(b'F', &claim.as_bytes()));
        let receipt = Qf1RefutationReceipt {
            case: id(11),
            decision,
            verdict_marker: [12; 64],
            filing: Qf1FilingSource { transaction: id(13), funding: None },
        };
        check_suspensions(&route).unwrap();
        route.aux.insert(verdict.clone(), borsh::to_vec(&receipt).unwrap());
        assert!(check_suspensions(&route).is_err());
        route.aux.insert(mark.clone(), borsh::to_vec(&decision).unwrap());
        check_suspensions(&route).unwrap();
        let wrong_role = (TABLE, suspension_key(operator, claim, PANEL));
        route.aux.insert(wrong_role.clone(), borsh::to_vec(&decision).unwrap());
        assert!(check_suspensions(&route).is_err());
        route.aux.remove(&wrong_role);
        state.kernel_route = Some(route.clone());
        assert!(mining_suspended(&state, operator));
        assert!(!mining_suspended(&state, id(99)));
        route.aux.remove(&verdict);
        assert!(check_suspensions(&route).is_err());
        route.aux.remove(&mark);
        check_suspensions(&route).unwrap();
        state.kernel_route = Some(route);
        assert!(!mining_suspended(&state, operator));
    }
}

mod minimal_work;
pub use minimal_work::minimal_work_offence_id;
pub(in crate::palw_state_v2) use minimal_work::{check_minimal_work_recovery, collect_minimal_work_fault};
