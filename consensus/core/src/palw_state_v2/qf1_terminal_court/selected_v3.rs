//! Accepted GC2CRT03 registrations and their branch-local evidence. These
//! rows use the same reversible kernel journal as the signed EXEC and C1.
//! A C1 or a G14 approval is not a provider's PublicationReceipt.
use super::{TABLE, checked_first_refutation};
use crate::{
    Hash64,
    palw_gc2::court_v3::{
        self as court, Failure,
        registration::{Contract, Registered},
    },
    palw_kernel_route_v1::PalwKernelRouteStateV1 as Route,
    palw_model_market_v1::moe2::settlement::Moe2ExecSlot,
    palw_state_v2::{
        Moe2ExecCloseV1, PalwBlockContextV2 as Point, PalwChainStateV2 as State, PalwDeltaEntryV2 as Entry, PalwStateDeltaV2,
        PalwStateV2Error as Error, TransitionBuilder, gc2_certification as credit, gc2_original_receipt as originals,
        gc2_panel_v2 as panel, gc2_protocol_profile,
    },
    palw_tb1::{moe2_exec_close::Moe2ExecCloseReceipt, qf1_terminal_carrier::Qf1RefutationReceipt},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

mod allowance;
mod capacity;
mod clocks;
mod docket;
pub(in crate::palw_state_v2) use docket::{PaidRuling, prepare_paid, reporter_for_paid};
pub use docket::CourtPaymentAuditV3;
mod escrow;
mod liability;
mod origin;
mod payment;
pub(in crate::palw_state_v2) use payment::history::check_reporter_tick;
mod recovery;
pub(in crate::palw_state_v2) use recovery::debits::{check_journal_debit, check_recovery_prefix};
pub(in crate::palw_state_v2) use recovery::distribution::check_reporter_journal;
pub(super) mod replay;
pub(super) mod supply;
pub(in crate::palw_state_v2) use replay::{check_child, validate_snapshot};
#[cfg(test)]
mod tests;

const REGISTER: u8 = b'R';
const CLAIM: u8 = b'C';
const DOCKET: u8 = b'U';
const RESPONSE: u8 = b'F';
const ACTIVE: u8 = b'A';
const ARCHIVE: u8 = b'P';
const SOURCE: u8 = b'S';
const ISSUED: u8 = b'I';
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "GC2CRT03 selected evidence differs from accepted contract")
}
fn mismatch(_: io::Error) -> Error {
    Error::DeltaMismatch("GC2CRT03 selected source, position or terminal differs")
}
fn key(kind: u8, id: Hash64) -> Vec<u8> {
    [court::TAG.as_slice(), &[kind], id.as_byte_slice()].concat()
}
fn rows<'a>(r: &'a Route, kind: u8) -> impl Iterator<Item = (Hash64, &'a [u8])> {
    let prefix = [court::TAG.as_slice(), &[kind]].concat();
    r.aux
        .range((TABLE, prefix.clone())..)
        .take_while(move |((t, k), _)| *t == TABLE && k.starts_with(&prefix))
        .filter_map(|((_, k), raw)| Some((Hash64::from_bytes(k[9..].try_into().ok()?), raw.as_slice())))
}
fn read<T: BorshDeserialize>(r: &Route, kind: u8, id: Hash64) -> io::Result<Option<T>> {
    r.aux.get(&(TABLE, key(kind, id))).map(|raw| borsh::from_slice(raw)).transpose()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Observed {
    pub block: Hash64,
    pub daa: u64,
    pub ms: u64,
}
impl Observed {
    fn new(point: &Point, state: &State) -> io::Result<Self> {
        if state.last_point() != Some(point) {
            return Err(invalid());
        }
        Ok(Self { block: point.block, daa: point.daa_score, ms: state.selected_rate_clock_ms()?.ok_or_else(invalid)? })
    }
    fn follows(self, other: Self) -> bool {
        self.block != Hash64::default() && self.daa >= other.daa && self.ms >= other.ms && (self.block != other.block || self == other)
    }
}

/// Observations only. No signing capability, fabricated group/order, or
/// source balance is embedded in a time or an adverse ruling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Selected {
    pub reservation: Hash64,
    pub claim: Hash64,
    pub original: Observed,
    pub work: Hash64,
    pub g14: Option<(Observed, Hash64)>,
    pub certificate: Option<(Observed, Hash64)>,
    pub adverse: Option<(Observed, Qf1RefutationReceipt)>,
    pub missed: Option<(Observed, Failure)>,
    pub locked: Option<Observed>,
}
impl Selected {
    fn advance(
        &mut self,
        now: Observed,
        g14: Option<(Hash64, Hash64)>,
        certificate: Option<Hash64>,
        adverse: Option<Qf1RefutationReceipt>,
        limits: court::Limits,
    ) -> io::Result<()> {
        if !now.follows(self.original)
            || self.original.ms < limits.exec_ms
            || self.locked.is_some_and(|cut| !now.follows(cut))
            || self.missed.is_some_and(|(cut, _)| !now.follows(cut))
        {
            return Err(invalid());
        }
        match (self.g14, g14) {
            (None, Some((block, id))) if block == now.block && now.ms <= limits.latest_g14_ms => self.g14 = Some((now, id)),
            (Some((at, id)), Some((block, expected))) if at.block == block && expected == id && now.follows(at) => {}
            (None, None) => {}
            _ => return Err(invalid()),
        }
        match (self.certificate, certificate) {
            (None, Some(id)) if self.g14.is_some() && now.ms <= limits.publication_ms && self.missed.is_none() => {
                self.certificate = Some((now, id))
            }
            (Some((at, id)), Some(expected)) if id == expected && now.follows(at) => {}
            (None, None) => {}
            _ => return Err(invalid()),
        }
        match (self.adverse, adverse) {
            (None, Some(row)) if row.decision == now.block && limits.within_outer_bound(now.ms, false)? => {
                self.adverse = Some((now, row))
            }
            (Some((at, row)), Some(expected)) if row == expected && now.follows(at) => {}
            (None, None) => {}
            _ => return Err(invalid()),
        }
        if self.locked.is_none() && now.ms >= limits.lock_ms {
            self.locked = Some(now);
        }
        // No unverified supply start may stand in for a published receipt.
        // A missed cut preserves any earned C1 credit. It is a payment hold,
        // not a transfer, penalty, refund, or a released lot.
        if now.ms > limits.publication_ms && self.missed.is_none() {
            self.missed = Some((now, if self.certificate.is_some() { Failure::CertifiedUnsettled } else { Failure::NotCertified }));
        }
        Ok(())
    }
}
impl State {
    pub fn gc2_court_registration_v3(&self, reservation: Hash64) -> io::Result<Option<Contract>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        if !route.aux.contains_key(&(TABLE, key(REGISTER, reservation))) {
            return Ok(None);
        }
        registration(route, reservation).map(|(_, contract)| Some(contract))
    }
    pub fn gc2_selected_court_v3(&self, claim: Hash64) -> io::Result<Option<Selected>> {
        Ok(self.court_selection_with_commitment(claim)?.map(|selection| selection.row))
    }
    // Return the accepted operation commitment from this read. A proposed
    // Start cannot supply the root against which it is checked.
    fn court_selection_with_commitment(&self, claim: Hash64) -> io::Result<Option<CheckedSelection<'_>>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(row) = read::<Selected>(route, CLAIM, claim)? else { return Ok(None) };
        let (commitment, registered, contract) = checked_registration(route, claim, &row)?;
        supply::funding::check_source(self, route, &row)?;
        Ok(Some(CheckedSelection { state: self, row, commitment, registered, contract }))
    }
}

// Single-use result of the selected lookup. No sharing between trials,
// siblings, claims or restored states. A serialized row is not this type.
struct CheckedSelection<'a> {
    state: &'a State,
    row: Selected,
    commitment: Hash64,
    registered: Registered,
    contract: Contract,
}

fn registration(route: &Route, id: Hash64) -> io::Result<(Registered, Contract)> {
    registration_slot(route, id).map(|(reg, contract, _)| (reg, contract))
}

fn registration_slot(route: &Route, id: Hash64) -> io::Result<(Registered, Contract, Moe2ExecSlot)> {
    let raw = route.aux.get(&(TABLE, key(REGISTER, id))).ok_or_else(invalid)?;
    let (registered, slot, contract, preparation) = Registered::reopen_stored(raw)?;
    let profile = gc2_protocol_profile::read(route)?.ok_or_else(invalid)?;
    let release = court::registration::by_id(contract.scope.profile, registered.accepted_daa)?.ok_or_else(invalid)?;
    court::registration::check_activation_order(
        profile.manifest.bootstrap.daa_score,
        profile.manifest.activation_daa,
        release.activation.from_daa,
        registered.accepted_daa,
    )?;
    let registration = Hash64::from_bytes(slot.registration);
    let scope = panel::scope(contract.scope.profile, registration, slot.slot)?;
    let live = route.aux.get(&(TABLE, super::public_key(panel::POOL, scope)));
    let archived = read::<(Observed, panel::PoolBookingV2)>(route, ARCHIVE, id)?;
    let pool: panel::PoolBookingV2 = match (live, archived) {
        (Some(raw), None) => borsh::from_slice(raw)?,
        (None, Some((at, pool))) if at.block != Hash64::default() && at.daa >= registered.accepted_daa
            && contract.limits.past_reservations(at.ms, &contract.reservations) => pool,
        _ => return Err(invalid()),
    };
    // The original ACTIVE marker is the signed protection floor, not a GC permit.
    if read::<u64>(route, ACTIVE, id)? != live.map(|_| contract.limits.protected_until_ms)
        || pool.version != 2
        || pool.protocol_profile != contract.scope.profile
        || pool.registration != registration
        || pool.close.block != registered.block
        || pool.close.daa_score != registered.accepted_daa
        || pool.exec_slot != registered.slot
        || pool.selected_parent != registered.parent
        || pool.reservation != id
        || pool.metadata_bytes < contract.limits.reserved_history
    {
        return Err(invalid());
    }
    let close: Moe2ExecCloseReceipt = route.aux_row(TABLE, &super::key(b'E', registered.block.as_byte_slice())).ok_or_else(invalid)?;
    if close.preparation != preparation
        || close.block != registered.block
        || close.selected_parent() != registered.parent
        || profile.id()? != contract.scope.profile
        || profile.manifest.network != contract.scope.network
        || profile.manifest.genesis != contract.scope.genesis
        || slot.reservation_key() != id
        || contract.sources.iter().any(|source| read::<Hash64>(route, SOURCE, source.id).ok().flatten() != Some(id))
    {
        return Err(invalid());
    }
    Ok((registered, contract, slot))
}

// The split limit mirror remains part of the signed Original. It is
// not permission to open old per-piece cases on a whole-cost contract.
fn check_split_projection(route: &Route, claim: Hash64, limits: court::Limits) -> io::Result<()> {
    if super::split_filing_policy(route, claim) != Some(limits.parts) || super::split_cases::retained(route, claim) {
        return Err(invalid());
    }
    Ok(())
}

fn original(route: &Route, claim: Hash64) -> io::Result<Option<(originals::OriginalSource, Contract)>> {
    Ok(original_registration(route, claim)?.map(|(source, _, contract, _)| (source, contract)))
}

fn original_registration(route: &Route, claim: Hash64) -> io::Result<Option<(originals::OriginalSource, Registered, Contract, Moe2ExecSlot)>> {
    let source = originals::read_source(route, claim)?.ok_or_else(invalid)?;
    if !route.aux.contains_key(&(TABLE, key(REGISTER, source.reservation))) {
        let scope = panel::scope(source.work.protocol_profile, source.work.registration_id, source.work.exec_slot)?;
        if let Some(pool) = route.aux_row::<panel::PoolBookingV2>(TABLE, &super::public_key(panel::POOL, scope))
            && court::registration::by_id(pool.protocol_profile, pool.close.daa_score)?.is_some()
        {
            return Err(invalid());
        }
        return Ok(None);
    }
    let (reg, contract, slot) = registration_slot(route, source.reservation)?;
    check_split_projection(route, claim, contract.limits)?;
    let work = &source.work;
    let registration = crate::palw_tb1::exec_registration::registration_key(&reg.context);
    // Never allow this new contract to inherit the historical 49% default.
    if crate::palw_state_v2::bmr1::qf1::split_from_route(route, claim)? != crate::palw_bmr1::CourtSplit::Finder40
        || work.registration_id.as_bytes() != registration
        || work.execution_anchor != reg.block
        || work.exec_slot != reg.slot
        || work.protocol_profile != contract.scope.profile
        || work.original_contract != contract.scope.contract
        || source.subject.original_id != claim
    {
        return Err(invalid());
    }
    Ok(Some((source, reg, contract, slot)))
}

fn facts(
    route: &Route,
    claim: Hash64,
    work: Hash64,
) -> io::Result<(Option<(Hash64, Hash64)>, Option<Hash64>, Option<Qf1RefutationReceipt>)> {
    let g14 = originals::read_opening(route, claim)?.map(|r| (r.g14_block, r.g14_approval));
    let paid = credit::checked_work(route, work)?;
    if paid.is_some_and(|r| r.original != claim || r.weight_le == [0; 64]) {
        return Err(invalid());
    }
    Ok((g14, paid.map(|p| p.certificate), checked_first_refutation(route, claim).map_err(|_| invalid())?))
}

fn check_selected(route: &Route, claim: Hash64, row: &Selected) -> io::Result<Hash64> {
    checked_registration(route, claim, row).map(|(root, _, _)| root)
}

fn checked_registration(route: &Route, claim: Hash64, row: &Selected) -> io::Result<(Hash64, Registered, Contract)> {
    let (source, registered, contract, _) = original_registration(route, claim)?.ok_or_else(invalid)?;
    liability::fixed(row, &contract.failure, &contract.sources)?;
    let (g, c, a) = facts(route, claim, row.work)?;
    let published = docket::published(route, claim)?;
    if published && (row.missed.is_some() || row.certificate.is_none()) {
        return Err(invalid());
    }
    if row.claim != claim
        || row.reservation != source.reservation
        || row.original.block != source.original_block
        || row.original.daa < source.open_daa
        || row.original.daa >= source.deadline
        || row.original.ms < contract.limits.exec_ms
        || row.work != source.subject.work_key
        || read::<Hash64>(route, ISSUED, row.reservation)? != Some(claim)
        || row.g14.map(|(at, id)| (at.block, id)) != g
        || row.certificate.map(|(_, id)| id) != c
        || row.adverse.map(|(_, receipt)| receipt) != a
        || row.adverse.is_some_and(|(at, r)| !at.follows(row.original) || r.decision != at.block)
        || row.g14.is_some_and(|(at, _)| !at.follows(row.original) || at.ms > contract.limits.latest_g14_ms)
        || row.certificate.is_some_and(|(at, _)| row.g14.is_none_or(|(g, _)| !at.follows(g)) || at.ms > contract.limits.publication_ms)
        || row.locked.is_some_and(|p| {
            p.ms < contract.limits.lock_ms || !p.follows(row.original) || !published && row.missed.is_none_or(|(m, _)| !p.follows(m))
        })
        || row.adverse.is_some_and(|(at, _)| !contract.limits.within_outer_bound(at.ms, false).unwrap_or(false))
        || row.missed.is_some_and(|(at, why)| {
            !at.follows(row.original)
                || at.ms <= contract.limits.publication_ms
                || why != if row.certificate.is_some() { Failure::CertifiedUnsettled } else { Failure::NotCertified }
        })
    {
        return Err(invalid());
    }
    if let Some((_, Some(at))) = credit::work_with_point(route, row.work)? {
        if row.certificate.map(|(p, _)| (p.block, p.daa)) != Some(at) {
            return Err(invalid());
        }
    }
    Ok((source.subject.roots[3], registered, contract))
}

pub(in crate::palw_state_v2) fn register(
    builder: &mut TransitionBuilder<'_>,
    parent: &State,
    point: &Point,
    close: &Moe2ExecCloseV1,
) -> Result<(), Error> {
    let fail = || Error::DeltaMismatch("GC2CRT03 close lost its selected funding, registration or clock");
    let now = Observed::new(point, &builder.state).map_err(mismatch)?;
    let previous = parent.selected_rate_clock_ms().map_err(mismatch)?.ok_or_else(fail)?;
    if now.ms < previous {
        return Err(fail());
    }
    for (&slot, reg) in &close.court_v3 {
        let (original, contract, _) = reg.reopen().map_err(mismatch)?;
        let id = original.reservation_key();
        let budget = builder.state.bond_budget.as_ref().and_then(|b| b.claims.get(&id)).ok_or_else(fail)?;
        if reg.block != point.block
            || reg.parent != close.selected_parent
            || reg.accepted_daa != point.daa_score
            || slot != reg.slot
            || !close.slots.contains(&original)
            || !close.gc2_panel_reservations.contains_key(&slot)
            || !original.matches_budget_origin(budget.origin).map_err(|_| fail())?
            || !original.matches_budget_acceptance(budget).map_err(|_| fail())?
            || !budget.open
            || budget.bond != original.quote.funding_bond
            || now.ms > contract.limits.exec_ms
        {
            return Err(fail());
        }
        let route = builder.state.kernel_route.as_ref().ok_or_else(fail)?;
        if route.aux.contains_key(&(TABLE, key(REGISTER, id))) {
            return Err(fail());
        }
        capacity::check_incoming(route, &[], &contract).map_err(mismatch)?;
        builder.write_kernel_row_encoded_v1(TABLE, &key(REGISTER, id), Some(reg))?;
        for source in &contract.sources {
            builder.write_kernel_row_encoded_v1(TABLE, &key(SOURCE, source.id), Some(&id))?;
        }
        builder.write_kernel_row_encoded_v1(TABLE, &key(ACTIVE, id), Some(&contract.limits.protected_until_ms))?;
        registration(builder.state.kernel_route.as_ref().ok_or_else(fail)?, id).map_err(mismatch)?;
    }
    Ok(())
}

/// A protected reservation can remain after the registration horizon. Never
/// release its sources as a side effect of a missing announcement or receipt.
pub(in crate::palw_state_v2) fn observe(builder: &mut TransitionBuilder<'_>, point: &Point, mut paid: docket::PaidCases) -> Result<(), Error> {
    let Some(route) = builder.state.kernel_route.as_ref() else { return paid.finish() };
    if rows(route, ACTIVE).next().is_none() {
        recovery::distribution::check(&builder.state, &builder.entries, point).map_err(origin::failure)?;
        return paid.finish();
    }
    let now = Observed::new(point, &builder.state).map_err(mismatch)?;
    let previous = clocks::previous(&builder.entries, point, now).map_err(mismatch)?;
    let mut claims = BTreeSet::new();
    for (id, _) in rows(route, ACTIVE) {
        if let Some(claim) = read::<Hash64>(route, ISSUED, id).map_err(mismatch)? {
            claims.insert(claim);
        }
    }
    for entry in &builder.entries {
        if let Entry::KernelRouteRow { table: TABLE, key: k, new: Some(_), .. } = entry
            && let Some(tail) = k.strip_prefix(originals::SOURCE_PREFIX)
        {
            let claim = Hash64::from_bytes(tail.try_into().map_err(|_| mismatch(invalid()))?);
            if original(route, claim).map_err(mismatch)?.is_some() {
                claims.insert(claim);
            }
        }
    }
    if builder.extras.gc2_court_records.iter().any(|record| !claims.contains(&record.claim())) {
        return Err(mismatch(invalid()));
    }
    let mut spent = supply::Spent::default();
    for claim in claims {
        let route = builder.state.kernel_route.as_ref().ok_or_else(|| mismatch(invalid()))?;
        let (source, _, contract, slot) = original_registration(route, claim).map_err(mismatch)?.ok_or_else(|| mismatch(invalid()))?;
        let before = read::<Selected>(route, CLAIM, claim).map_err(mismatch)?;
        let mut row = if let Some(old) = before {
            old.checked_publication(previous, contract.limits, docket::published(route, claim).map_err(origin::failure)?)
                .map_err(mismatch)?;
            if old.reservation != source.reservation
                || read::<Hash64>(route, ISSUED, source.reservation).map_err(mismatch)? != Some(claim)
            {
                return Err(mismatch(invalid()));
            }
            old
        } else {
            if source.original_block != point.block || route.aux.contains_key(&(TABLE, key(ISSUED, source.reservation))) {
                return Err(mismatch(invalid()));
            }
            Selected {
                claim,
                original: now,
                work: source.subject.work_key,
                reservation: source.reservation,
                g14: None,
                certificate: None,
                adverse: None,
                missed: None,
                locked: None,
            }
        };
        let (g, c, a) = facts(route, claim, row.work).map_err(mismatch)?;
        row.advance(now, g, c, a, contract.limits).map_err(mismatch)?;
        let published = docket::published(route, claim).map_err(origin::failure)?;
        row.keep_publication(before, published).map_err(mismatch)?;
        row.checked_publication(now, contract.limits, published).map_err(mismatch)?;
        if row.adverse.is_some() && before.and_then(|old| old.adverse).is_none() {
            recovery::read_selected(route, &row, Some(&builder.state)).map_err(mismatch)?;
        }
        if before.is_none() {
            let k = key(RESPONSE, claim);
            if route.aux.contains_key(&(TABLE, k.clone())) {
                return Err(mismatch(invalid()));
            }
            let frozen = supply::funding::capture(&builder.state, &row).map_err(mismatch)?;
            builder.write_kernel_row_encoded_v1(TABLE, &k, Some(&frozen))?;
        }
        docket::update(builder, &row, previous, now, source.subject.roots[3], &mut paid)?;
        let failure = supply::observe(builder, &row, now, contract.limits, &mut spent)?;
        if before.is_none() {
            builder.write_kernel_row_encoded_v1(TABLE, &key(ISSUED, row.reservation), Some(&claim))?;
        }
        if before != Some(row) {
            liability::fixed(&row, &contract.failure, &contract.sources).map_err(mismatch)?;
            builder.write_kernel_row_encoded_v1(TABLE, &key(CLAIM, claim), Some(&row))?;
            if origin::changed(before, &row) {
                origin::reopen(&builder.state, &row).map_err(origin::failure)?;
            }
            allowance::release(builder, claim, row.reservation, slot, failure, now)?;
            if row.locked == Some(now) && before.is_none_or(|prior| prior.locked.is_none()) {
                crate::palw_state_v2::bmr1::qf1::revisit_supplier_at_lock(builder, claim, now.daa)?;
            }
        }
    }
    paid.finish()?;
    recovery::distribution::check(&builder.state, &builder.entries, point).map_err(origin::failure)?;
    let route = builder.state.kernel_route.as_ref().ok_or_else(|| mismatch(invalid()))?;
    supply::check_material_changes(route, &builder.entries, now, &mut spent).map_err(origin::failure)?;
    spent.check_edge(route, now).map_err(origin::failure)
}

pub(super) fn check_outer_bound(builder: &TransitionBuilder<'_>, point: &Point, claim: Hash64, first: bool) -> Result<(), Error> {
    if !protected(&builder.state, claim) {
        return Ok(());
    }
    let bad = || mismatch(invalid());
    let route = builder.state.kernel_route.as_ref().ok_or_else(bad)?;
    let row = read::<Selected>(route, CLAIM, claim).map_err(mismatch)?.ok_or_else(bad)?;
    let (_, contract) = registration(route, row.reservation).map_err(mismatch)?;
    let accepted =
        builder.extras.exec_carrier.as_ref().and_then(|v| v.as_ref().ok()).filter(|c| c.block() == point.block).ok_or_else(bad)?;
    if row.locked.is_some()
        || !contract.limits.within_outer_bound(accepted.inclusion_window().rate_clock_ms, first).map_err(mismatch)?
    {
        return Err(bad());
    }
    docket::check_update(route, claim, contract.limits, accepted.inclusion_window().rate_clock_ms, first).map_err(origin::failure)
}

/// The selected state is available only after the kernel and bonds have
/// both been restored. Inspect archived as well as currently active grants.
pub(in crate::palw_state_v2) fn check_response_restore(state: &State) -> Result<(), Error> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    if rows(route, ARCHIVE).next().is_some() {
        let tip = Observed::new(state.last_point().ok_or_else(|| mismatch(invalid()))?, state).map_err(mismatch)?;
        for (_, raw) in rows(route, ARCHIVE) {
            let (at, _): (Observed, panel::PoolBookingV2) = borsh::from_slice(raw).map_err(mismatch)?;
            if !tip.follows(at) || tip.block == at.block {
                return Err(mismatch(invalid()));
            }
        }
    }
    for (claim, raw) in rows(route, CLAIM) {
        let row: Selected = borsh::from_slice(raw).map_err(mismatch)?;
        let end = state.qf1_deadlines(claim).and_then(|c| c.liability_until.checked_add(1)).ok_or_else(|| mismatch(invalid()))?;
        let now = state.last_point().ok_or_else(|| mismatch(invalid()))?.daa_score;
        crate::palw_state_v2::bmr1::qf1::check_supplier_tip(route, claim, end, now).map_err(mismatch)?;
        if row.claim != claim || read::<Hash64>(route, ISSUED, row.reservation).map_err(mismatch)? != Some(claim) {
            return Err(mismatch(invalid()));
        }
        supply::funding::check_source(state, route, &row).map_err(mismatch)?;
        // Reopen the original role, lot and each funded tranche after the
        // bond budget and payout queue have both been installed. The generic
        // marker audit separately enforces the original activation fences.
        if row.adverse.is_some() {
            for debit in recovery::read_selected(route, &row, Some(state)).map_err(mismatch)? {
                payment::observe(state, claim, &debit).map_err(mismatch)?;
            }
        }
        // The journal itself can be older than the selected tip on a
        // quiet branch. Reject a missing sweep before exposing balances.
        let at = Observed::new(state.last_point().ok_or_else(|| mismatch(invalid()))?, state).map_err(mismatch)?;
        docket::checked_through(route, &row, at).map_err(origin::failure)?;
        let current = state.gc2_court_material_account_v3(claim).map_err(origin::failure)?.ok_or_else(|| mismatch(invalid()))?;
        supply::funding::check_calendar(route, claim, &current, now).map_err(origin::failure)?;
        if state.qf1_material_required_at_tip(claim).map_err(origin::failure)? {
            origin::reopen(state, &row).map_err(origin::failure)?;
            super::shared_openings::check_gc2_material_bytes(route, claim).map_err(mismatch)?;
            for (&actor, duty) in &current.duties {
                if duty.reply.is_some() {
                    supply::check_kept_reply(route, claim, actor).map_err(mismatch)?;
                }
            }
        }
    }
    if rows(route, CLAIM).count() != rows(route, RESPONSE).count() {
        return Err(mismatch(invalid()));
    }
    Ok(())
}

pub(super) fn custody(state: &State, claim: Hash64) -> Result<bool, Error> {
    if !protected(state, claim) {
        return Ok(false);
    }
    // Called from an earlier sweep, before this block has mirrored G14/C1.
    // Only the immutable registration is needed for the custody horizon.
    let route = state.kernel_route.as_ref().ok_or_else(|| mismatch(invalid()))?;
    let row = read::<Selected>(route, CLAIM, claim).map_err(mismatch)?.ok_or_else(|| mismatch(invalid()))?;
    let contract = state.gc2_court_registration_v3(row.reservation).map_err(origin::failure)?.ok_or_else(|| mismatch(invalid()))?;
    Ok(state.selected_rate_clock_ms().map_err(mismatch)?.is_none_or(|now| now <= contract.limits.custody_until_ms()))
}

// C1 is checked against its parent. A later local ruling cannot remove
// previously accepted work or substitute for the separate safety notice.
pub(in crate::palw_state_v2) fn split_refuted(route: &Route, claim: Hash64) -> Result<bool, Error> {
    if !protected_route(route, claim) {
        return Ok(false);
    }
    docket::refuted(route, claim).map_err(origin::failure)
}

pub(super) fn split_pending(route: &Route, claim: Hash64) -> io::Result<bool> {
    docket::pending(route, claim)
}

// P2 and fee release may run between an accepted response and observe(),
// when its mirrored duty is not yet up to date. Keep the old conservative
// hold there. Local capacity or missing history is never such a duty. The
// completed edge and cold restore still reject inconsistent records.
fn release_hold(read: io::Result<bool>) -> Result<bool, Error> {
    match read.map_err(origin::failure) {
        Err(Error::DeltaMismatch(_)) => Ok(true),
        decision => decision,
    }
}

pub(super) fn release_pending(state: &State, route: &Route, claim: Hash64) -> Result<bool, Error> {
    Ok(release_hold(split_pending(route, claim))? || release_hold(supply::pending(state, claim))?)
}

pub(super) fn protected_route(route: &Route, claim: Hash64) -> bool {
    route.aux.contains_key(&(TABLE, key(CLAIM, claim)))
}

pub(super) fn protected(state: &State, claim: Hash64) -> bool {
    state.kernel_route.as_ref().is_some_and(|route| protected_route(route, claim))
}

// Legacy and minimal deliveries keep their own clocks. A partial V3
// record must not silently fall back to the height-only release path.
pub(in crate::palw_state_v2) fn supplier_lock_open(state: &State, claim: Hash64) -> Result<bool, Error> {
    release_hold(supplier_lock(state, claim))
}

fn supplier_lock(state: &State, claim: Hash64) -> io::Result<bool> {
    let Some(route) = &state.kernel_route else { return Ok(false) };
    if !tracks_supplier(route, claim) {
        return Ok(false);
    }
    let selected = state.gc2_selected_court_v3(claim)?.ok_or_else(invalid)?;
    let Some(lock) = selected.locked else { return Ok(true) };
    let tip = Observed::new(state.last_point().ok_or_else(invalid)?, state)?;
    if !tip.follows(lock) {
        return Err(invalid());
    }
    Ok(false)
}

pub(in crate::palw_state_v2) fn tracks_supplier(route: &Route, claim: Hash64) -> bool {
    protected_route(route, claim) || route.aux.contains_key(&(TABLE, key(RESPONSE, claim)))
}

/// The native P2 writer still decides whether every other duty allows
/// release. Preserve its exact pool row, not a new balance or entitlement.
pub(in crate::palw_state_v2) fn protect_or_archive(
    builder: &mut TransitionBuilder<'_>,
    parent: &State,
    pool: panel::PoolBookingV2,
    held: bool,
) -> Result<bool, Error> {
    if court::registration::by_id(pool.protocol_profile, pool.close.daa_score).map_err(mismatch)?.is_none() {
        return Ok(held);
    }
    let contract = builder.state.gc2_court_registration_v3(pool.reservation).map_err(mismatch)?.ok_or_else(|| mismatch(invalid()))?;
    let point = parent.last_point().ok_or_else(|| mismatch(invalid()))?;
    let at = Observed::new(point, parent).map_err(mismatch)?;
    if held || !contract.limits.past_reservations(at.ms, &contract.reservations) {
        return Ok(true);
    }
    // This is the last point with the signed P2 duty pointers still
    // installed. The panel sweep unlinks them after recording ARCHIVE.
    let route = builder.state.kernel_route.as_ref().ok_or_else(|| mismatch(invalid()))?;
    if let Some(claim) = read::<Hash64>(route, ISSUED, pool.reservation).map_err(mismatch)? {
        let row = read::<Selected>(route, CLAIM, claim).map_err(mismatch)?.ok_or_else(|| mismatch(invalid()))?;
        if row.reservation != pool.reservation || row.claim != claim {
            return Err(mismatch(invalid()));
        }
        if row.certificate.is_some() && row.adverse.is_some() {
            recovery::read_selected(route, &row, None).map_err(origin::failure)?;
        }
    }
    builder.write_kernel_row_encoded_v1(TABLE, &key(ARCHIVE, pool.reservation), Some(&(at, pool)))?;
    builder.write_kernel_row(TABLE, key(ACTIVE, pool.reservation), None)?;
    Ok(false)
}
