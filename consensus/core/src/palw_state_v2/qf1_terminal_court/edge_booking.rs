//! Native booking admission and journal rehearsal for the selected-edge contract. Only an already
//! verified projection can be staged. Neither a cached book nor a digest can
//! create a live reservation. No old contract dispatches this writer.
pub mod carrier;
mod grants;
pub use grants::Tb1FeeGrants;
use super::*;
use crate::{
    api::ConsensusApi,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_tb1::common_role::handover::generation::edge_contract::{
        anchor::{self, Projection, consent::{Challenge, Consent}, fees::HolderBudget},
        book::{Book, branch::Branch, persist::MAX_ENCODED_BYTES, reopen::{Terms, MAX_BYTES}},
    },
};
use std::io;

pub(super) const KEY: &[u8] = b"TB1/selected-book/v1";
const TAG: &[u8; 8] = b"TB1EBL01";
const REPLAY_TAG: &[u8; 8] = b"TB1EBL02";
// Only the current booking is kept. Prior versions are old values in native
// deltas. The application must independently reconstruct the obligations.
const HEADER: usize = 8 + 8 * 64 + 8;
pub(super) const MAX_ROW: usize = HEADER + MAX_BYTES + MAX_ENCODED_BYTES;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid selected TB1 booking")
}

fn decode(raw: &[u8]) -> io::Result<([Hash64; 8], u64, Book)> {
    let (ids, base, book, _) = frame(raw)?;
    Ok((ids, base, book))
}

fn frame(raw: &[u8]) -> io::Result<([Hash64; 8], u64, Book, Option<Terms>)> {
    if raw.len() > MAX_ROW { return Err(invalid()); }
    let (raw, grants) = grants::split(raw)?;
    if !(HEADER..=MAX_ROW).contains(&raw.len()) || !(raw.starts_with(TAG) || raw.starts_with(REPLAY_TAG)) {
        return Err(invalid());
    }
    let mut fields = [Hash64::default(); 8];
    for (id, bytes) in fields.iter_mut().zip(raw[8..HEADER - 8].chunks_exact(64)) {
        *id = Hash64::from_bytes(bytes.try_into().map_err(|_| invalid())?);
    }
    let base = u64::from_le_bytes(raw[HEADER - 8..HEADER].try_into().map_err(|_| invalid())?);
    let mut body = &raw[HEADER..];
    let terms = if raw.starts_with(REPLAY_TAG) { Some(Terms::read(&mut body)?) } else { None };
    let book = Book::decode(body)?;
    if grants.is_some_and(|ids| ids.len() != book.locked_inputs().len() * 64) { return Err(invalid()); }
    if fields.contains(&Hash64::default())
        || fields[2] == fields[3]
        || !book.contains(fields[1].as_bytes())
        || !book.exclusive_marker_limit()
    {
        return Err(invalid());
    }
    if let Some(terms) = terms {
        book.check_recorded_windows(fields[1].as_bytes(), base, terms)?;
    }
    Ok((fields, base, book, terms))
}

// The aux map stores (table, Vec<key>) -> Vec<encoded row>. The typed
// writer also Borsh-encodes the inner Vec<u8> before inserting that value.
// Both lengths occupy space even though MAX_ROW bounds only the inner body.
fn stored_charge(raw_len: usize) -> Option<u64> {
    if raw_len > MAX_ROW { return None; }
    raw_len.checked_add(1 + 4 + KEY.len() + 4 + 4)?.try_into().ok()
}

fn row(projection: &Projection) -> io::Result<Vec<u8>> {
    let a = projection.receipt();
    let s = a.selected;
    let prefix = projection.prior().prefix();
    let fields = [
        s.genesis,
        s.assignment,
        s.handover_block,
        a.accepting_child,
        a.handover_committed_root,
        s.rules_id,
        s.reservation,
        projection.round(crate::palw_tb1::rebootstrap::RecoveryPurpose::Role)?,
    ];
    let raw = encode_with(fields, prefix.base_edge, projection.book(), Some(projection.stored_terms()?));
    let charge = stored_charge(raw.len()).ok_or_else(invalid)?;
    if !projection.booking_fits(charge) {
        return Err(io::Error::other("TB1 booking exceeds reserved ROLE evidence storage"));
    }
    Ok(raw)
}

#[cfg(test)]
fn encode(fields: [Hash64; 8], base: u64, book: &Book) -> Vec<u8> {
    encode_with(fields, base, book, None)
}

fn encode_with(fields: [Hash64; 8], base: u64, book: &Book, terms: Option<Terms>) -> Vec<u8> {
    let encoded = book.encode();
    let mut raw = Vec::with_capacity(HEADER + MAX_BYTES + encoded.len());
    raw.extend_from_slice(if terms.is_some() { REPLAY_TAG } else { TAG });
    for id in fields {
        raw.extend_from_slice(id.as_byte_slice());
    }
    raw.extend_from_slice(&base.to_le_bytes());
    if let Some(terms) = terms { terms.append(&mut raw); }
    raw.extend_from_slice(&encoded);
    raw
}

fn unframe(data: &[u8]) -> io::Result<&[u8]> {
    let (size, row) = data.split_first_chunk::<4>().ok_or_else(invalid)?;
    if row.len() != u32::from_le_bytes(*size) as usize || row.len() > MAX_ROW {
        return Err(invalid());
    }
    Ok(row)
}

// Check the two before/after images in their original order even on undo.
// A retained booking must be the exact prior, not merely another valid book.
// No release/rollover is authorized by this row format alone.
fn check_replacement(old: &[u8], new: &[u8]) -> io::Result<()> {
    let (old_ids, previous, old_book, old_terms) = frame(unframe(old)?)?;
    let (ids, base, book, terms) = frame(unframe(new)?)?;
    let Some(terms) = terms else {
        return if old_terms.is_none() { Ok(()) } else { Err(invalid()) };
    };
    if old_terms.is_none() || old_ids[0] != ids[0] || old_ids[1] == ids[1]
        || old_ids[2] == ids[2] || old_ids[3] == ids[3] || previous >= base
    {
        return Err(invalid());
    }
    let (prior, _, _) = book.replay_inputs(ids[1].as_bytes(), terms)?;
    if prior != old_book { return Err(invalid()); }
    grants::preserves(unframe(old)?, &old_book, unframe(new)?, &book)?;
    Ok(())
}

// A missing old row is legal only for the first successor of TB1RCV03.
// Retaining the same inputs does not prove descent from a particular duty.
fn check_lineage(initial: Hash64, predecessor: Hash64, successor: Hash64, old: Option<Hash64>) -> io::Result<()> {
    if [initial, predecessor, successor].contains(&Hash64::default())
        || successor == initial || predecessor == successor
        || old != (predecessor != initial).then_some(predecessor)
    {
        return Err(invalid());
    }
    Ok(())
}

fn current(route: &PalwKernelRouteStateV1) -> io::Result<Option<&[u8]>> {
    route.aux.get(&(TABLE, KEY.to_vec())).map(|data| unframe(data)).transpose()
}

// Admission and replay use the full selected receipt. Only the first
// predecessor has no prior booking. Its accepting child is recovered by
// anchor::ordinal from the native path, never from a key or a DAA count.
fn initial_origin(state: &PalwChainStateV2) -> io::Result<(Hash64, Hash64)> {
    if let Some(start) = state.tb1_common_direct_start()? {
        return Ok((start.assignment, start.block));
    }
    let recovery = state.tb1_common_initial_recovery()?.ok_or_else(invalid)?;
    Ok((recovery.terms.assignment(), recovery.block))
}

// Journal validation only has the route image, including during undo.
// A malformed or duplicate source cannot fall back to the other contract.
fn journal_origin(route: &PalwKernelRouteStateV1) -> io::Result<(Hash64, Hash64)> {
    if let Some(bytes) = route.aux.get(&(TABLE, super::direct::START_KEY.to_vec())) {
        if route.aux.contains_key(&(TABLE, COMMON_RECOVERY_KEY.to_vec()))
            || route.aux.contains_key(&(TABLE, TB1_RECOVERY_KEY.to_vec()))
        {
            return Err(invalid());
        }
        let start: crate::palw_tb1::direct::StartReceipt = borsh::from_slice(bytes)?;
        start.structural()?;
        return Ok((start.genesis, start.assignment));
    }
    let recovery: crate::palw_tb1::common_rebootstrap::CommonRecoveryReceipt =
        route.aux_row(TABLE, COMMON_RECOVERY_KEY).ok_or_else(invalid)?;
    Ok((recovery.terms.genesis, recovery.terms.assignment()))
}

fn binding(route: &PalwKernelRouteStateV1, raw: &[u8]) -> io::Result<Book> {
    use crate::palw_tb1::{rebootstrap::RecoveryPurpose, vss_public::successor_ready::common_round_ref};
    let ([genesis, assignment, source, _, _, rules, reservation, _], _, book, terms) = frame(raw)?;
    let round = common_round_ref(assignment, RecoveryPurpose::Role);
    let hand: handover::Handover = route.aux_row(TABLE, &public_key(handover::RECORD, round)).ok_or_else(invalid)?;
    let stage: stage_capacity::Reservation =
        route.aux_row(TABLE, &public_key(stage_capacity::RECORD, assignment)).ok_or_else(invalid)?;
    let decision: handover::generation::Decision =
        route.aux_row(TABLE, &public_key(handover::generation::ROW, assignment)).ok_or_else(invalid)?;
    let (original_genesis, initial) = journal_origin(route)?;
    if original_genesis != genesis
        || hand.source_round != common_round_ref(decision.predecessor, RecoveryPurpose::Role)
        || hand.block != source
        || hand.assignment != assignment
        || hand.round() != round
        || stage.assignment != assignment
        || stage.id() != reservation
        || decision.rules != rules
        || decision.opening()?.commitment() != hand.opening.commitment()
    {
        return Err(invalid());
    }
    if let Some(terms) = terms {
        if decision.predecessor == initial {
            book.check_initial_owners(assignment.as_bytes(), terms)?;
        }
        let matches = |purpose: RecoveryPurpose, service: &crate::palw_tb1::common_role::handover::generation::edge_contract::Service| {
            let signed = &hand.opening.rounds[purpose.ordinal() as usize];
            service.lane.min_blue == signed.vss_and_freeze_blue
                && service.lane.release_daa == signed.release_from_daa
                && service.lane.end_daa == signed.deadline_exclusive_daa
                && stage.matches_successor_slices(purpose, &service.demand)
        };
        if !matches(RecoveryPurpose::Role, &terms.role)
            || terms.paid.is_some_and(|(_, exec, panel)| !matches(RecoveryPurpose::Exec, &exec) || !matches(RecoveryPurpose::Panel, &panel))
        {
            return Err(invalid());
        }
    }
    Ok(book)
}

pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    if let Some(bytes) = current(route)? {
        binding(route, bytes)?;
    }
    Ok(())
}

impl PalwChainStateV2 {
    /// Exclude reserved fees from unrelated transactions. Only the replayable
    /// contract owns a native lock. An invalid binding is a read failure, not
    /// an empty set. No time-based unlock or locally inferred payment.
    pub fn tb1_edge_locked_fee_outpoints(&self) -> io::Result<Vec<crate::tx::TransactionOutpoint>> {
        let Some(route) = self.kernel_route_state_v1() else { return Ok(Vec::new()) };
        let Some(raw) = current(route)? else { return Ok(Vec::new()) };
        if raw.starts_with(TAG) {
            decode(raw)?;
            return Ok(Vec::new());
        }
        let book = binding(route, raw)?;
        Ok(book.locked_inputs().map(|(id, index)| {
            crate::tx::TransactionOutpoint::new(Hash64::from_bytes(id), index)
        }).collect())
    }

    /// A legacy row has locks but never grants. An unrelated obligation
    /// cannot be overridden merely by the presence of an approved fee ID.
    pub fn tb1_fee_grants(&self) -> io::Result<Tb1FeeGrants> {
        let Some(route) = self.kernel_route_state_v1() else { return Ok(Default::default()) };
        let Some(raw) = current(route)?.filter(|r| r.starts_with(grants::TAG)) else { return Ok(Default::default()) };
        let book = binding(route, raw)?;
        let points = book.locked_inputs().map(|(id, index)| {
            crate::tx::TransactionOutpoint::new(Hash64::from_bytes(id), index)
        }).collect();
        let mut approved = Tb1FeeGrants::read(raw, &book)?;
        approved.exclude(&conflicting_inputs(self, &points)?);
        Ok(approved)
    }

    // Use the exact same activation, cohort and expiry checks in the
    // meter and in the reader. No history is opened until both agree.
    fn tb1_scoped_grant_context(
        &self, raw: &[u8], params: &crate::config::params::Params, daa: u64,
    ) -> io::Result<Option<([Hash64; 8], u64, Book, Terms, crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch)>> {
        if !carrier::enabled(params, daa) { return Ok(None); }
        let (ids, base, book, terms) = frame(raw)?;
        let terms = terms.ok_or_else(invalid)?;
        let Some(epoch) = crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch::from_state(self)? else { return Ok(None) };
        let services = [terms.paid.map(|(_, e, _)| e), terms.paid.map(|(_, _, p)| p), Some(terms.role)];
        if epoch.assignment != ids[1] || epoch.activated_at != ids[2]
            || services.iter().flatten().all(|s| daa >= s.lane.release_daa) { return Ok(None); }
        Ok(Some((ids, base, book, terms, epoch)))
    }

    pub(crate) fn tb1_scoped_grant_origin(&self, params: &crate::config::params::Params, daa: u64) -> io::Result<Option<Hash64>> {
        let Some(route) = self.kernel_route_state_v1() else { return Ok(None) };
        let Some(raw) = current(route)?.filter(|r| r.starts_with(grants::SCOPED)) else { return Ok(None) };
        Ok(self.tb1_scoped_grant_context(raw, params, daa)?.map(|(ids, ..)| ids[1]))
    }

    /// Rebuild only the current generation's VSS grants from the selected
    /// parent. Legacy and exact-ID rows require no extra history.
    pub fn tb1_fee_grants_at_parent(
        &self, params: &crate::config::params::Params, history: &dyn ConsensusApi, daa: u64,
    ) -> io::Result<Tb1FeeGrants> {
        use crate::palw_tb1::rebootstrap::RecoveryPurpose;
        let Some(route) = self.kernel_route_state_v1() else { return Ok(Default::default()) };
        let Some(raw) = current(route)?.filter(|r| r.starts_with(grants::SCOPED)) else { return self.tb1_fee_grants() };
        let Some((ids, base, book, terms, epoch)) = self.tb1_scoped_grant_context(raw, params, daa)? else {
            return Ok(Default::default());
        };
        let services = [terms.paid.map(|(_, e, _)| e), terms.paid.map(|(_, _, p)| p), Some(terms.role)];
        let Some(projection) = anchor::role_lock::fee_parent(params, self, history, ids[1])? else {
            return Ok(Default::default());
        };
        let selected = projection.receipt().selected;
        if selected.generation != epoch.epoch_number || epoch.authority_id != Some(selected.authority)
            || selected.state_daa > daa { return Ok(Default::default()); }
        let mut windows = Vec::new();
        for purpose in RecoveryPurpose::ORDERED {
            let i = purpose.ordinal() as usize;
            let Some(service) = services[i] else { continue };
            if daa >= service.lane.release_daa { continue; }
            let cuts = if purpose == RecoveryPurpose::Role { &projection.progress().role }
                else if let Ok(Some(pair)) = &projection.progress().paid { &pair[i] } else { continue };
            if let Some((2, header, _)) = cuts.publication() {
                windows.push((projection.round(purpose)?, Hash64::from_bytes(header.block)));
            }
        }
        if windows.is_empty() { return Ok(Default::default()); }
        let mut points = std::collections::HashSet::new();
        book.check_new_inputs(ids[1].as_bytes(), base, terms, |_, id, index| {
            if !points.insert(crate::tx::TransactionOutpoint::new(Hash64::from_bytes(id), index)) { return Err(invalid()); }
            Ok(())
        })?;
        let mut grants = Tb1FeeGrants::live(raw, &book, epoch.keys, windows, &points)?;
        grants.exclude(&conflicting_inputs(self, &points)?);
        Ok(grants)
    }

    /// Inspect the book committed at the CHO carrier, before the next
    /// booking. The replay input cannot silently discard a retained duty,
    /// replace the capacity or treat a missing prior row as a fresh start.
    pub(crate) fn tb1_edge_predecessor(
        &self, predecessor: Hash64, ceiling: [u64; 9],
    ) -> io::Result<((Hash64, Option<Hash64>, u64), Book)> {
        let route = self.kernel_route_state_v1().ok_or_else(invalid)?;
        let (origin, carrier) = initial_origin(self)?;
        let previous = current(route)?;
        if predecessor == origin {
            if previous.is_some() { return Err(invalid()); }
            let book = Book::new(ceiling).map_err(|_| invalid())?;
            if !book.exclusive_marker_limit() { return Err(invalid()); }
            return Ok(((carrier, None, 0), book));
        }
        let raw = previous.ok_or(io::ErrorKind::WouldBlock)?;
        let (ids, base, _, terms) = frame(raw)?;
        if ids[1] != predecessor || terms.is_none() {
            return Err(invalid());
        }
        Ok(((ids[2], Some(ids[3]), base), binding(route, raw)?))
    }

    pub(crate) fn tb1_edge_admission_open(&self, predecessor: Hash64) -> io::Result<()> {
        let route = self.kernel_route_state_v1().ok_or_else(invalid)?;
        let (origin, _) = initial_origin(self)?;
        let expected = (predecessor != origin).then_some(predecessor);
        let found = current(route)?.map(|raw| decode(raw).map(|(ids, _, _)| ids[1])).transpose()?;
        if expected != found { return Err(io::ErrorKind::WouldBlock.into()); }
        Ok(())
    }

    /// Snapshot the fixed replay input under the native reader. Never call
    /// ConsensusApi recursively while the history guard is held.
    pub(crate) fn tb1_edge_replay_input(&self, assignment: Hash64) -> io::Result<([Hash64; 8], u64, Book, Terms, u64)> {
        let route = self.kernel_route_state_v1().ok_or_else(invalid)?;
        let raw = current(route)?.ok_or(io::ErrorKind::WouldBlock)?;
        let (ids, base, book, terms) = frame(raw)?;
        if ids[1] != assignment {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok((ids, base, book, terms.ok_or_else(invalid)?, stored_charge(raw.len()).ok_or_else(invalid)?))
    }

    /// A fresh, independently replayed projection is mandatory on every
    /// reload. Never hydrate new signing authority from an imported row.
    pub fn tb1_reopen_edge_booking(&self, projection: &Projection) -> io::Result<Branch> {
        let route = self.kernel_route_state_v1().ok_or_else(invalid)?;
        let raw = current(route)?.ok_or_else(invalid)?;
        if grants::split(raw)?.0 != row(projection)?
            || self.tb1_current_common_handover()?
                != Some(crate::palw_tb1::vss_public::successor_ready::common_round_ref(
                    projection.receipt().selected.assignment,
                    crate::palw_tb1::rebootstrap::RecoveryPurpose::Role,
                ))
        {
            return Err(invalid());
        }
        Branch::from_prefix(projection.prior().prefix(), binding(route, raw)?)
    }
}

// The virtual bond/fee view is necessary for pricing, but does not enumerate
// supplier change, unsettled escrows or MOE3 funding. Recheck the exact new
// batches against the ledger at admission and on the successor side of replay.
// Do not reprice retained inputs: a previous generation may have spent them.
fn check_selected_inputs(
    state: &PalwChainStateV2, book: &Book, assignment: Hash64, base: u64, terms: Terms,
) -> io::Result<()> {
    let mut points = std::collections::HashSet::new();
    book.check_new_inputs(assignment.as_bytes(), base, terms, |_, id, index| {
        let point = crate::tx::TransactionOutpoint::new(Hash64::from_bytes(id), index);
        if !points.insert(point) { return Err(invalid()); }
        Ok(())
    })?;
    check_obligations(state, &points)
}

fn check_obligations(
    state: &PalwChainStateV2, points: &std::collections::HashSet<crate::tx::TransactionOutpoint>,
) -> io::Result<()> {
    if points.is_empty() || !conflicting_inputs(state, points)?.is_empty() { return Err(invalid()); }
    Ok(())
}

// A later competing obligation suppresses that grant alone. Failure to read
// the obligation index is still a history error, never an empty index.
fn conflicting_inputs(
    state: &PalwChainStateV2, points: &std::collections::HashSet<crate::tx::TransactionOutpoint>,
) -> io::Result<std::collections::HashSet<crate::tx::TransactionOutpoint>> {
    let route = state.kernel_route_state_v1().ok_or_else(invalid)?;
    let mut conflicts = std::collections::HashSet::new();
    for &point in points {
        let key = crate::palw_state_v2::moe3_award::funding_owner_key(point);
        if state.qf1_supplier_input_reserved(point)
            || state.bond(&PalwBondKeyV2(point)).is_some()
            || state.external_payout_reserved(&point)?
            || route.aux.contains_key(&(TABLE, key))
        {
            conflicts.insert(point);
        }
    }
    let escrow = state.funded_escrows_v1().values().filter(|e| e.settled_by.is_none()).map(|e| e.funding_outpoint);
    conflicts.extend(escrow.chain(state.gc2_native_locked_fee_outpoints()?)
        .chain(state.fast_job_locked_fee_outpoints()?)
        .chain(state.minimal_review_fee_locked_outpoints()?)
        .filter(|p| points.contains(p)));
    Ok(conflicts)
}

/// Private result of checking the funding and signed parent. No wire
/// decoder or caller-supplied row can construct this capability.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckedBooking {
    point: PalwBlockContextV2,
    parent: Hash64,
    root: Hash64,
    predecessor: Hash64,
    raw: Vec<u8>,
}

crate::palw_native_resource_v1::native_struct!(CheckedBooking; point, parent, root, predecessor, raw);

/// Preserve history read errors so the candidate processor can distinguish
/// unavailable context from a malformed request before invoking the writer.
pub(in crate::palw_state_v2) fn verify_at_parent(
    parent: &PalwChainStateV2,
    params: &crate::config::params::Params,
    history: &dyn ConsensusApi,
    assignment: Hash64,
    context: &PalwBlockContextV2,
    request: anchor::request::BookingRequest<'_>,
    budget: HolderBudget<'_>,
    consents: &[Consent<'_>],
    available: impl FnMut(crate::tx::TransactionOutpoint) -> io::Result<crate::tx::UtxoEntry>,
) -> io::Result<CheckedBooking> {
    let paid = request.paid.is_some();
    let projection = anchor::booking_at_parent(params, history, parent, assignment, request)?;
    // A planner may retry ROLE alone. Never drop half of a signed batch.
    let terms = projection.stored_terms()?;
    if terms.paid.is_some() != paid { return Err(invalid()); }
    let selected = projection.receipt().selected;
    check_selected_inputs(parent, projection.book(), assignment, projection.prior().prefix().base_edge, terms)?;
    let raw = granted_row(parent, &projection, &budget)?;
    let challenge = Challenge::derive(selected.state_block, selected.state_root, &raw, &budget)?;
    // Reprice storage against the same native inputs used for funding.
    // Transaction IDs alone do not commit to storage mass.
    let calculator = crate::mass::MassCalculator::new_with_consensus_params(params);
    let mut quotes = budget.quotes.iter();
    let mut available = available;
    projection.check_funding_at(context.daa_score, budget, |point| {
        let entry = available(point)?;
        let quote = quotes.next().ok_or_else(invalid)?;
        let tx = crate::tx::MutableTransaction::with_entries(quote.unsigned.clone(), vec![entry.clone()]);
        let mass = calculator.calc_contextual_masses(&tx.as_verifiable()).ok_or_else(invalid)?;
        if quote.unsigned.mass() != mass.storage_mass { return Err(invalid()); }
        Ok(entry)
    })?;
    challenge.verify(consents)?;
    checked_row(parent, &projection, context, raw)
}

fn verify_scoped_at_parent(
    parent: &PalwChainStateV2, params: &crate::config::params::Params, history: &dyn ConsensusApi,
    context: &PalwBlockContextV2, request: anchor::request::BookingRequest<'_>,
    fees: &[anchor::fees::preflight::ConsistencyFee], total_cap: u64, consents: &[Consent<'_>],
    available: impl FnMut(crate::tx::TransactionOutpoint) -> io::Result<crate::tx::UtxoEntry>,
) -> io::Result<CheckedBooking> {
    let assignment = Hash64::from_bytes(request.funding.owner);
    let paid = request.paid.is_some();
    let projection = anchor::booking_at_parent(params, history, parent, assignment, request)?;
    let terms = projection.stored_terms()?;
    let selected = projection.receipt().selected;
    if terms.paid.is_some() != paid || !carrier::enabled(params, selected.state_daa) { return Err(invalid()); }
    parent.tb1_edge_admission_open(selected.predecessor)?;
    check_selected_inputs(parent, projection.book(), assignment, projection.prior().prefix().base_edge, terms)?;
    let scopes = projection.consistency_fee_preflight(params, fees, total_cap, context.daa_score, available)?;
    let raw = scoped_row(parent, &projection, fees, &scopes)?;
    anchor::consent::consistency::Challenge::derive(
        selected.state_block, selected.state_root, &raw, fees, &scopes, total_cap,
    )?.verify(consents)?;
    checked_row(parent, &projection, context, raw)
}

fn checked_row(
    parent: &PalwChainStateV2, projection: &Projection, context: &PalwBlockContextV2, raw: Vec<u8>,
) -> io::Result<CheckedBooking> {
    let selected = projection.receipt().selected;
    let route = parent.kernel_route_state_v1().ok_or_else(invalid)?;
    if binding(route, &raw)? != *projection.book() { return Err(invalid()); }
    if let Some(old) = current(route)? {
        let (ids, base, book) = decode(old)?;
        if ids[0] != selected.genesis || ids[1] != selected.predecessor
            || base >= projection.prior().prefix().base_edge || &book != projection.prior().book() {
            return Err(invalid());
        }
    }
    Ok(CheckedBooking { point: *context, parent: selected.state_block, root: selected.state_root,
        predecessor: selected.predecessor, raw })
}

impl CheckedBooking {
    pub(in crate::palw_state_v2) fn apply(
        &self, builder: &mut TransitionBuilder<'_>, context: &PalwBlockContextV2,
    ) -> Result<(), PalwStateV2Error> {
        if self.point != *context || builder.state.last_point().map(|p| p.block) != Some(self.parent)
            || builder.state.state_root() != self.root || builder.state.tb1_edge_admission_open(self.predecessor).is_err() {
            return Err(PalwStateV2Error::DeltaMismatch("wrong TB1 admission block"));
        }
        builder.write_kernel_row_encoded_v1(TABLE, KEY, Some(&self.raw))
    }
}

fn scoped_row(
    parent: &PalwChainStateV2, projection: &Projection, fees: &[anchor::fees::preflight::ConsistencyFee], scopes: &[Hash64],
) -> io::Result<Vec<u8>> {
    if scopes.len() != fees.len() { return Err(invalid()); }
    let route = parent.kernel_route_state_v1().ok_or_else(invalid)?;
    let prior = current(route)?.map(|old| (old, projection.prior().book()));
    let pairs = fees.iter().zip(scopes).map(|(f, &scope)| (f.point, scope)).collect::<Vec<_>>();
    let bytes = grants::encode_scoped(&row(projection)?, projection.book(), prior, &pairs)?;
    if !projection.booking_fits(stored_charge(bytes.len()).ok_or_else(invalid)?) { return Err(invalid()); }
    Ok(bytes)
}

fn granted_row(parent: &PalwChainStateV2, projection: &Projection, budget: &HolderBudget<'_>) -> io::Result<Vec<u8>> {
    let route = parent.kernel_route_state_v1().ok_or_else(invalid)?;
    let prior = current(route)?.map(|old| (old, projection.prior().book()));
    let bytes = grants::encode(&row(projection)?, projection.book(), prior, budget)?;
    if !projection.booking_fits(stored_charge(bytes.len()).ok_or_else(invalid)?) { return Err(invalid()); }
    Ok(bytes)
}

fn stage(builder: &mut TransitionBuilder<'_>, projection: &Projection, budget: &HolderBudget<'_>) -> Result<(), PalwStateV2Error> {
    let bad = || PalwStateV2Error::DeltaMismatch("stale selected TB1 booking");
    let selected = projection.receipt().selected;
    if builder.state.last_point().map(|point| point.block) != Some(selected.state_block)
        || builder.state.state_root() != selected.state_root
    {
        return Err(bad());
    }
    builder.state.tb1_edge_admission_open(selected.predecessor).map_err(|_| bad())?;
    let route = builder.state.kernel_route_state_v1().ok_or_else(bad)?;
    check_selected_inputs(
        &builder.state, projection.book(), selected.assignment, projection.prior().prefix().base_edge,
        projection.stored_terms().map_err(|_| bad())?,
    ).map_err(|_| PalwStateV2Error::DeltaMismatch("conflicting TB1 booking inputs"))?;
    let raw = granted_row(&builder.state, projection, budget).map_err(|_| bad())?;
    if let Some(old) = current(route).map_err(|_| bad())? {
        let (ids, base, old_book) = decode(old).map_err(|_| bad())?;
        if ids[0] != selected.genesis
            || ids[1] != selected.predecessor
            || base >= projection.prior().prefix().base_edge
            || &old_book != projection.prior().book()
        {
            return Err(bad());
        }
    }
    if &binding(route, &raw).map_err(|_| bad())? != projection.book() {
        return Err(bad());
    }
    builder.write_kernel_row_encoded_v1(TABLE, KEY, Some(&raw))
}

// Read the generation decision on the side of the delta that still
// contains the successor. Undo may remove that decision in the same delta.
pub(in crate::palw_state_v2) fn check_successor(
    state: &PalwChainStateV2, entries: &[PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    let bad = || PalwStateV2Error::DeltaMismatch("unbound TB1 booking predecessor");
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new: Some(new) } = entry else { continue };
        if key != KEY { continue; }
        let raw = unframe(new).map_err(|_| bad())?;
        if !grants::split(raw).map_err(|_| bad())?.0.starts_with(REPLAY_TAG) { continue; }
        let (ids, base, book, terms) = frame(raw).map_err(|_| bad())?;
        check_selected_inputs(state, &book, ids[1], base, terms.ok_or_else(bad)?)
            .map_err(|_| PalwStateV2Error::DeltaMismatch("conflicting TB1 booking inputs"))?;
        let (initial, _) = initial_origin(state).map_err(|_| bad())?;
        let decision = state.tb1_generation_decision(ids[1]).map_err(|_| bad())?.ok_or_else(bad)?;
        let previous = old.as_ref().map(|bytes| unframe(bytes).and_then(decode).map(|(ids, _, _)| ids[1]))
            .transpose().map_err(|_| bad())?;
        check_lineage(initial, decision.predecessor, ids[1], previous).map_err(|_| bad())?;
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn finish_delta(state: &PalwChainStateV2, entries: &[PalwDeltaEntryV2]) -> Result<(), PalwStateV2Error> {
    let mut changed = false;
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        if key != KEY {
            continue;
        }
        if changed || new.is_none() || old == new {
            return Err(PalwStateV2Error::DeltaMismatch("duplicate or removed TB1 booking"));
        }
        if let (Some(old), Some(new)) = (old, new) {
            check_replacement(old, new)
                .map_err(|_| PalwStateV2Error::DeltaMismatch("discontinuous TB1 booking history"))?;
        }
        changed = true;
    }
    if changed {
        let route = state.kernel_route_state_v1().ok_or(PalwStateV2Error::DeltaMismatch("missing TB1 route"))?;
        validate_snapshot(route).map_err(|_| PalwStateV2Error::DeltaMismatch("invalid replayed TB1 booking"))?;
    }
    Ok(())
}

impl Projection {
    pub(crate) fn projected_charge(body: usize) -> Option<u64> {
        stored_charge(body.checked_add(HEADER)?)
    }

    /// Authorize only this generation's ROLE input. A retained grant for
    /// an older generation or an EXEC/PANEL booking cannot fund this lane.
    pub fn check_role_fee_grant(
        &self, native: &dyn ConsensusApi, tx: &crate::tx::Transaction, signed: bool,
    ) -> io::Result<()> {
        self.check_view(native)?;
        let selected = self.receipt().selected;
        let [input] = tx.inputs.as_slice() else { return Err(invalid()) };
        let point = input.previous_outpoint;
        let mut seen = false;
        self.book().check_new_inputs(
            selected.assignment.as_bytes(), self.prior().prefix().base_edge, self.stored_terms()?,
            |owner, id, index| {
                if id == point.transaction_id.as_bytes() && index == point.index {
                    if seen || owner != selected.assignment.as_bytes() { return Err(invalid()); }
                    seen = true;
                }
                Ok(())
            },
        )?;
        if !seen { return Err(invalid()); }
        let mut checked = false;
        native.palw_tb1_read_schedule_state(selected.state_block, selected.state_block, &mut |parent| {
            if checked || parent.state_root() != selected.state_root { return Err(invalid()); }
            parent.tb1_reopen_edge_booking(self)?;
            let grants = parent.tb1_fee_grants()?;
            checked = if signed { grants.permits(tx) } else { grants.permits_unsigned(tx) };
            if !checked { return Err(invalid()); }
            Ok(())
        })?;
        if !checked { return Err(invalid()); }
        self.check_view(native)
    }

    /// Isolated preflight only. This digest cannot be passed to the exact
    /// transaction approval path, nor does deriving it install any locks.
    pub fn consistency_reservation_challenge(
        &self, params: &crate::config::params::Params, native: &dyn ConsensusApi,
        fees: &[anchor::fees::preflight::ConsistencyFee], total_cap: u64,
    ) -> io::Result<anchor::consent::consistency::Challenge> {
        self.check_admission_view(native)?;
        let selected = self.receipt().selected;
        if params.genesis.hash != selected.genesis || !carrier::enabled(params, selected.state_daa)
            || params.palw_tb1_generation.is_none_or(|rules| rules.id() != selected.rules_id)
        {
            return Err(invalid());
        }
        let scopes = self.with_available_fees(native, |daa, available| {
            self.consistency_fee_preflight(params, fees, total_cap, daa, available)
        })?;
        let mut result = None;
        native.palw_tb1_read_schedule_state(selected.state_block, selected.state_block, &mut |parent| {
            if result.is_some() || parent.state_root() != selected.state_root { return Err(invalid()); }
            parent.tb1_edge_admission_open(selected.predecessor)?;
            check_selected_inputs(parent, self.book(), selected.assignment, self.prior().prefix().base_edge, self.stored_terms()?)?;
            let record = scoped_row(parent, self, fees, &scopes)?;
            result = Some(anchor::consent::consistency::Challenge::derive(
                selected.state_block, selected.state_root, &record, fees, &scopes, total_cap,
            )?);
            Ok(())
        })?;
        self.check_admission_view(native)?;
        result.ok_or_else(invalid)
    }

    /// Compute this from the actual new admission, never a restored row.
    /// Each signer must independently approve its own limits and packets.
    pub fn reservation_challenge(&self, native: &dyn ConsensusApi, budget: &HolderBudget<'_>) -> io::Result<Challenge> {
        self.check_admission_view(native)?;
        self.check_new_funding(native, HolderBudget { quotes: budget.quotes, total_cap: budget.total_cap })?;
        let selected = self.receipt().selected;
        let mut raw = None;
        native.palw_tb1_read_schedule_state(selected.state_block, selected.state_block, &mut |parent| {
            if raw.is_some() || parent.state_root() != selected.state_root { return Err(invalid()); }
            // Recheck the same ledger-only obligations as native admission.
            // The UTXO lock list alone does not cover supplier and award funds.
            parent.tb1_edge_admission_open(selected.predecessor)?;
            check_selected_inputs(parent, self.book(), selected.assignment, self.prior().prefix().base_edge, self.stored_terms()?)?;
            raw = Some(granted_row(parent, self, budget)?);
            Ok(())
        })?;
        let challenge = Challenge::derive(selected.state_block, selected.state_root, &raw.ok_or_else(invalid)?, budget)?;
        self.check_admission_view(native)?;
        Ok(challenge)
    }

    /// Offline integration check against a pinned parent. Exercise the real
    /// writer, journal, carriage decoder and both replay directions. Do not
    /// expose a writable state, candidate delta, or a new acceptance rule.
    pub fn rehearse_native_booking(
        &self,
        native: &dyn ConsensusApi,
        budget: HolderBudget<'_>,
        consents: &[Consent<'_>],
        parent: &PalwChainStateV2,
        params: &PalwStateParamsV2,
        extras: &PalwTransitionExtrasV1,
    ) -> io::Result<Hash64> {
        self.check_admission_view(native)?;
        self.reservation_challenge(native, &budget)?.verify(consents)?;
        let point = *parent.last_point().ok_or_else(invalid)?;
        let err = |e: PalwStateV2Error| io::Error::other(format!("TB1 native booking rehearsal: {e:?}"));
        let mut builder = TransitionBuilder::try_new(parent, params, false, false, false, false, extras).map_err(err)?;
        self.check_admission_view(native)?;
        stage(&mut builder, self, &budget).map_err(err)?;
        let after = builder.state.state_root();
        let delta = PalwStateDeltaV2 { point, entries: builder.entries };
        if delta.entries.len() != 1 || after == parent.state_root() {
            return Err(invalid());
        }
        drop(builder.state);
        let child = apply_delta_v2(parent, &delta, params).map_err(err)?;
        if child.state_root() != after {
            return Err(invalid());
        }
        let bytes = borsh::to_vec(&PalwStateCarriageV2::from_state(&child))?;
        drop(child);
        let carried: PalwStateCarriageV2 = borsh::from_slice(&bytes)?;
        drop(bytes);
        let restored = carried.into_state(params, Some(after)).map_err(|e| io::Error::other(format!("{e:?}")))?;
        let fresh = restored.tb1_reopen_edge_booking(self)?;
        if fresh.snapshot().book() != self.book() || &revert_delta_v2(&restored, &delta, params).map_err(err)? != parent {
            return Err(invalid());
        }
        self.check_admission_view(native)?;
        Ok(after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_tb1::common_role::handover::generation::edge_contract::book::Slot;

    fn fixture(markers: u64) -> ([Hash64; 8], Book) {
        let fields = [1, 2, 3, 4, 5, 6, 7, 8].map(Hash64::from_u64_word);
        let mut cap = [9; 9];
        cap[0] = markers;
        let mut book = Book::new(cap).unwrap();
        let a = fields[1].as_bytes();
        book.reserve(a, &[Slot { start: 501, end: 522, load: [1; 9] }], &[(a, 0)]).unwrap();
        (fields, book)
    }

    #[test]
    fn replay_prefix_validates_only_applied_booking_entries() {
        let state = PalwChainStateV2::genesis();
        let entries = [
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: vec![0], old: None, new: Some(vec![1]) },
            PalwDeltaEntryV2::KernelRouteRow {
                table: TABLE, key: KEY.to_vec(), old: None, new: Some(borsh::to_vec(REPLAY_TAG.as_slice()).unwrap()),
            },
        ];
        check_successor(&state, &entries[..1]).unwrap();
        finish_delta(&state, &entries[..1]).unwrap();
        assert!(check_successor(&state, &entries).is_err());
        assert!(finish_delta(&state, &entries).is_err());
    }

    #[test]
    fn booking_charge_includes_both_value_lengths() {
        for body in [0, 4287, MAX_ROW - HEADER] {
            let raw = vec![0u8; HEADER + body];
            let encoded = borsh::to_vec(&raw).unwrap();
            let stored = borsh::to_vec(&((TABLE, KEY.to_vec()), encoded)).unwrap();
            assert_eq!(stored_charge(raw.len()), Some(stored.len() as u64));
            assert_eq!(Projection::projected_charge(body), stored_charge(raw.len()));
        }
        assert_eq!(Projection::projected_charge(4287), Some(4848));
        assert_eq!(Projection::projected_charge(MAX_ROW - HEADER + 1), None);
        assert_eq!(Projection::projected_charge(usize::MAX), None);
    }

    #[test]
    fn corrupt_or_unbound_fee_index_cannot_report_unlocked() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        let mut state = PalwChainStateV2::genesis();
        assert!(state.tb1_edge_locked_fee_outpoints().unwrap().is_empty());
        let id = Hash64::from_u64_word;
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(2), id(3)), None, Default::default()));
        assert!(state.tb1_edge_locked_fee_outpoints().unwrap().is_empty());
        let (ids, book) = fixture(1);
        let raw = encode(ids, 500, &book);
        let key = (TABLE, KEY.to_vec());
        state.kernel_route.as_mut().unwrap().aux.insert(key.clone(), borsh::to_vec(&raw).unwrap());
        assert!(state.tb1_edge_locked_fee_outpoints().unwrap().is_empty());
        for bytes in [raw, borsh::to_vec(REPLAY_TAG.as_slice()).unwrap()] {
            state.kernel_route.as_mut().unwrap().aux.insert(key.clone(), bytes);
            assert!(state.tb1_edge_locked_fee_outpoints().is_err());
        }
    }

    #[test]
    fn selected_inputs_reject_supplier_and_award_locks_even_without_a_bond() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        use crate::tx::TransactionOutpoint;
        let id = Hash64::from_u64_word;
        let mut state = PalwChainStateV2::genesis();
        let a = TransactionOutpoint::new(id(8), 0);
        let b = TransactionOutpoint::new(id(8), 1);
        let batch = std::collections::HashSet::from([a, b]);
        assert!(check_obligations(&state, &batch).is_err());
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(2), id(3)), None, Default::default()));
        assert!(check_obligations(&state, &Default::default()).is_err());
        assert!(check_obligations(&state, &batch).is_ok());
        for key in [supplier_input_key(b), crate::palw_state_v2::moe3_award::funding_owner_key(b)] {
            let row = (TABLE, key);
            state.kernel_route.as_mut().unwrap().aux.insert(row.clone(), borsh::to_vec(&id(9)).unwrap());
            assert!(check_obligations(&state, &batch).is_err());
            assert!(check_obligations(&state, &std::collections::HashSet::from([a])).is_ok());
            state.kernel_route.as_mut().unwrap().aux.remove(&row);
            assert!(check_obligations(&state, &batch).is_ok());
        }
    }

    #[test]
    fn booking_chain_cannot_restart_or_borrow_another_predecessor() {
        let [initial, a, b, other] = [1, 2, 3, 4].map(|n| Hash64::from_bytes([n; 64]));
        assert!(check_lineage(initial, initial, a, None).is_ok());
        assert!(check_lineage(initial, a, b, Some(a)).is_ok());
        assert!(check_lineage(initial, a, b, None).is_err());
        assert!(check_lineage(initial, a, b, Some(other)).is_err());
        assert!(check_lineage(initial, initial, b, Some(initial)).is_err());
        assert!(check_lineage(initial, a, initial, Some(a)).is_err());
        assert!(check_lineage(initial, a, a, Some(a)).is_err());
        assert!(check_lineage(initial, Hash64::default(), b, None).is_err());
    }

    #[test]
    fn selected_booking_frame_rejects_splices_and_inconsistent_assignments() {
        let (ids, book) = fixture(1);
        let bytes = encode(ids, 500, &book);
        assert_eq!(decode(&bytes).unwrap(), (ids, 500, book.clone()));
        for n in [0, 8, HEADER - 1, HEADER, bytes.len() - 1] {
            assert!(decode(&bytes[..n]).is_err());
        }
        let mut extra = bytes;
        extra.push(0);
        assert!(decode(&extra).is_err());
        for i in 0..8 {
            let mut changed = ids;
            changed[i] = Hash64::default();
            assert!(decode(&encode(changed, 500, &book)).is_err());
        }
        let mut changed = ids;
        changed[3] = changed[2];
        assert!(decode(&encode(changed, 500, &book)).is_err());
        changed = ids;
        changed[1] = ids[6];
        assert!(decode(&encode(changed, 500, &book)).is_err());
        assert!(decode(&encode(ids, 500, &fixture(2).1)).is_err());
    }

    #[test]
    fn persisted_service_is_bound_to_the_absolute_edges_and_resource_demand() {
        use crate::palw_tb1::common_role::handover::generation::edge_contract::Service;
        use crate::palw_tb1::common_role::handover::generation::selected_edges::Lane;
        let (ids, _) = fixture(1);
        let mut cap = [9; 9];
        cap[0] = 1;
        let mut book = Book::new(cap).unwrap();
        let role = ids[1].as_bytes();
        let mut demand = [[0, 1, 1, 1, 1, 1, 1, 1, 1]; 5];
        demand[4][0] = 1;
        let lane = Lane {
            start_edges: 1,
            phase_edges: [48, 16, 16, 16],
            min_blue: [1; 6],
            freeze_from_daa: 11,
            release_daa: 65,
            end_daa: 66,
            max_edges: 102,
        };
        let service = Service { lane, rates: [1; 4], first_freeze: 101, demand };
        let terms = Terms { role: service, paid: None };
        let slots = [(502, 550), (550, 566), (566, 582), (582, 598), (601, 603), (501, 620)];
        let batch: Vec<_> = slots.into_iter().enumerate().map(|(i, (start, end))| Slot { start, end, load: demand[i % 5] }).collect();
        book.reserve(role, &batch, &[(role, 0)]).unwrap();
        let encoded = |base, terms| encode_with(ids, base, &book, Some(terms));
        assert!(decode(&encoded(500, terms)).is_ok());
        assert!(decode(&encoded(501, terms)).is_err());
        assert!(decode(&encoded(u64::MAX, terms)).is_err());
        for i in 0..5 {
            let mut wrong = terms;
            wrong.role.demand[i][2] += 1;
            assert!(decode(&encoded(500, wrong)).is_err());
        }
        let mut wrong = terms;
        wrong.role.rates[0] = 0;
        assert!(decode(&encoded(500, wrong)).is_err());
    }

    #[test]
    fn replay_cannot_drop_prior_funding_or_restore_a_stale_owner() {
        use crate::palw_tb1::common_role::handover::generation::edge_contract::Service;
        use crate::palw_tb1::common_role::handover::generation::selected_edges::Lane;
        let (ids, _) = fixture(1);
        let mut next = ids;
        next[1..4].copy_from_slice(&[21, 22, 23].map(Hash64::from_u64_word));
        let mut cap = [9; 9];
        cap[0] = 1;
        let empty = Book::new(cap).unwrap();
        let append = |mut b: Book, fields: [Hash64; 8], base: u64, coin: u32| {
            let a = fields[1].as_bytes();
            let mut demand = [[0, 1, 1, 1, 1, 1, 1, 1, 1]; 5];
            demand[4][0] = 1;
            let lane = Lane {
                start_edges: 1, phase_edges: [48, 16, 16, 16], min_blue: [1; 6],
                freeze_from_daa: 11, release_daa: 65, end_daa: 66, max_edges: 102,
            };
            let terms = Terms { role: Service { lane, rates: [1; 4], first_freeze: 101, demand }, paid: None };
            let offsets = [(2, 50), (50, 66), (66, 82), (82, 98), (101, 103), (1, 120)];
            let slots: Vec<_> = offsets.into_iter().enumerate().map(|(i, (lo, hi))| Slot {
                start: base + lo, end: base + hi, load: demand[i % 5],
            }).collect();
            b.reserve(a, &slots, &[(a, coin)]).unwrap();
            let bytes = borsh::to_vec(&encode_with(fields, base, &b, Some(terms))).unwrap();
            assert!(frame(unframe(&bytes).unwrap()).is_ok());
            (b, bytes)
        };
        let (prior, old) = append(empty.clone(), ids, 500, 0);
        let (_, good) = append(prior.clone(), next, 700, 1);
        assert!(check_replacement(&old, &good).is_ok());
        let (_, lost) = append(empty.clone(), next, 700, 1);
        assert!(check_replacement(&old, &lost).is_err());
        let (other, _) = append(empty, ids, 500, 9);
        let (_, substituted) = append(other, next, 700, 1);
        assert!(check_replacement(&old, &substituted).is_err());
        let (_, backwards) = append(prior, next, 250, 1);
        assert!(check_replacement(&old, &backwards).is_err());
        assert!(check_replacement(&old, &good[..good.len() - 1]).is_err());
        assert!(check_replacement(&good, &old).is_err());
    }

    #[test]
    fn native_row_frame_checks_actual_length_before_loading() {
        use crate::palw_native_resource_v1::NativeWireReaderV1;
        let (ids, book) = fixture(1);
        let encoded = borsh::to_vec(&encode(ids, 500, &book)).unwrap();
        for n in [0, 3, 4, encoded.len() - 1, encoded.len()] {
            let mut wire = NativeWireReaderV1::new(&encoded[..n], n as u64);
            assert_eq!(super::super::scan_row(KEY, &mut wire).is_ok(), n == encoded.len());
        }
        let mut wire = NativeWireReaderV1::new(&encoded[..], (MAX_ROW + 5) as u64);
        assert!(super::super::scan_row(KEY, &mut wire).is_err());
    }
}

impl PalwChainStateV2 {
    pub(crate) fn tb1_require_retained_batches(&self, prior: &Book, owners: [[u8; 64]; 2]) -> io::Result<()> {
        let route = self.kernel_route_state_v1().ok_or_else(invalid)?;
        let raw = current(route)?.ok_or_else(invalid)?;
        if !binding(route, raw)?.retains_batches(prior, owners) { return Err(invalid()); }
        Ok(())
    }
}
