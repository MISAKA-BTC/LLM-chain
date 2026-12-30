//! Restart authorization and its one-shot use are ordinary kernel rows.
//! Snapshot validation follows the retained certificate back to the ROLE
//! result and forward to the one accepted handover on this branch.
use super::*;
use crate::{
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_tb1::{
        common_keys::CommonDutyKeyBinding,
        common_role::handover::{
            authorization, generation,
            restart::ledger::{self, Record},
        },
        rebootstrap::RecoveryPurpose,
        vss_public::successor_ready::common_round_ref,
    },
};
use std::io;

impl PalwChainStateV2 {
    pub fn tb1_restart_record(&self, key: Hash64) -> io::Result<Option<Record>> {
        self.kernel_route()
            .and_then(|route| route.aux.get(&(TABLE, public_key(ledger::ROW, key))))
            .map(|bytes| borsh::from_slice(bytes))
            .transpose()
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent TB1 restart receipt")
}

fn read<T: borsh::BorshDeserialize>(route: &PalwKernelRouteStateV1, tag: &[u8], id: Hash64) -> io::Result<T> {
    route.aux_row(TABLE, &public_key(tag, id)).ok_or_else(invalid)
}

/// Inspect only the applied entries, on the child side of either direction.
/// A TB1 start is an exclusive carrier. Its authorization was checked at
/// insertion, so replay needs neither a history scan nor another vote check.
pub(in crate::palw_state_v2) fn check_start(
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    entries: &[PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    replay_start(state, point, entries).map_err(|_| PalwStateV2Error::DeltaMismatch("inconsistent TB1 restart delta"))
}

fn replay_start(state: &PalwChainStateV2, point: PalwBlockContextV2, entries: &[PalwDeltaEntryV2]) -> io::Result<()> {
    let mut certified = None;
    let mut certificate = None;
    let mut authority = None;
    let mut successor = None;
    let mut consumed = None;
    let mut reserved = None;
    let mut started = None;
    let mut current = None;
    let mut previous = None;
    let mut previous_index = None;
    let mut wrote_capacity = false;
    let mut wrote_handover = false;
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        let value = || new.as_deref().ok_or_else(invalid);
        if key.starts_with(ledger::ROW) {
            let row: Record = borsh::from_slice(value()?)?;
            let Some(prior) = old else {
                // Authorization is a separate block and cannot start a generation.
                if row.consumed_block != Hash64::default()
                    || row.consumed_at != 0
                    || row.certified_block != point.block
                    || row.certified_at != point.daa_score
                    || certified.replace((key, row)).is_some()
                {
                    return Err(invalid());
                }
                continue;
            };
            let prior: Record = borsh::from_slice(prior)?;
            if prior.consume(point.block, point.daa_score)? != row || consumed.replace((key, row)).is_some() {
                return Err(invalid());
            }
        } else if key.starts_with(COHORT_CERTIFICATE) || key.starts_with(authorization::AUTHORITY) {
            let id = Hash64::from_bytes(key[8..].try_into().map_err(|_| invalid())?);
            if state.tb1_generation_decision(id)?.is_some_and(|d| d.restart_enabled()) {
                let target = if key.starts_with(COHORT_CERTIFICATE) { &mut certificate } else { &mut authority };
                if old.is_some() || target.replace((id, value()?)).is_some() {
                    return Err(invalid());
                }
            }
        } else if key.starts_with(authorization::SUCCESSOR) {
            let edge: [Hash64; 3] = borsh::from_slice(value()?)?;
            if state.tb1_generation_decision(edge[0])?.is_some_and(|d| d.restart_enabled())
                && (old.is_some() || successor.replace((key, edge)).is_some())
            {
                return Err(invalid());
            }
        } else if let Some(bytes) = key.strip_prefix(stage_capacity::RECORD) {
            wrote_capacity = true;
            let id = Hash64::from_bytes(bytes.try_into().map_err(|_| invalid())?);
            if state.tb1_generation_decision(id)?.is_some_and(|d| d.restart_enabled())
                && (old.is_some() || reserved.replace(id).is_some())
            {
                return Err(invalid());
            }
        } else if key.starts_with(handover::RECORD) {
            wrote_handover = true;
            let receipt: handover::Handover = borsh::from_slice(value()?)?;
            if state.tb1_generation_decision(receipt.assignment)?.is_some_and(|d| d.restart_enabled())
                && (old.is_some() || key != &public_key(handover::RECORD, receipt.round()) || started.replace(receipt).is_some())
            {
                return Err(invalid());
            }
        } else if key == handover::CURRENT {
            if current.replace(value()?).is_some() {
                return Err(invalid());
            }
            previous = old.as_deref();
        } else if key == stage_capacity::ACTIVE {
            value()?;
            if previous_index.replace(old.as_deref()).is_some() {
                return Err(invalid());
            }
        }
    }
    // The sole writers append each index after the corresponding record,
    // including initial recovery (capacity only). A pointer cannot stand alone.
    if (current.is_some() && !wrote_handover) || (previous_index.is_some() && !wrote_capacity) {
        return Err(invalid());
    }
    // A certificate must appear together with the original predecessor
    // edge and the unused slot. Undoing a partial write must not silently
    // release a slot or strand a signed handover without its original bytes.
    if certified.is_some() || certificate.is_some() || authority.is_some() || successor.is_some() {
        let (key, row) = certified.ok_or_else(invalid)?;
        let (id, raw) = certificate.ok_or_else(invalid)?;
        let (owner, edge) = successor.ok_or_else(invalid)?;
        let signed: Vec<u8> = borsh::from_slice(raw)?;
        let size = signed.len().checked_sub(authorization::CERTIFICATE_BYTES).ok_or_else(invalid)?;
        let s: authorization::Statement = borsh::from_slice(&signed[..size])?;
        let decision = state.tb1_generation_decision(id)?.ok_or_else(invalid)?;
        let selected = state.tb1_common_role_assignment(s.role_round)?.ok_or_else(invalid)?;
        let (_, pointer) = predecessor(state.kernel_route().ok_or_else(invalid)?, &s)?;
        if consumed.is_some()
            || wrote_capacity
            || wrote_handover
            || row.assignment != id
            || authority != Some((id, row.authority.as_byte_slice().as_slice()))
            || key != &public_key(ledger::ROW, ledger::consumption_key(&s))
            || owner != &public_key(authorization::SUCCESSOR, s.parent_authority)
            || edge != [id, row.authority, point.block]
            || state.tb1_cohort_authority(s.parent_assignment)? != Some(s.parent_authority)
            || state.tb1_current_common_handover()? != pointer
            || !row.matches_decision(&s, &decision, &selected)?
            || !row.allows(&s, row.service_from)?
        {
            return Err(invalid());
        }
    }
    if consumed.is_none() && reserved.is_none() && started.is_none() {
        return Ok(());
    }
    let (key, row) = consumed.ok_or_else(invalid)?;
    let receipt = started.ok_or_else(invalid)?;
    let id = row.assignment;
    let cap = state.tb1_stage_reservation(id)?.ok_or_else(invalid)?;
    let route = state.kernel_route().ok_or_else(invalid)?;
    let signed: Vec<u8> = read(route, COHORT_CERTIFICATE, id)?;
    let n = signed.len().checked_sub(authorization::CERTIFICATE_BYTES).ok_or_else(invalid)?;
    let statement: authorization::Statement = borsh::from_slice(&signed[..n])?;
    let index = state.tb1_open_stage_assignments()?;
    let prior: Vec<Hash64> = borsh::from_slice(previous_index.flatten().ok_or_else(invalid)?)?;
    // The first common recovery has no CURRENT row. Later starts undo to
    // exactly the handover selected by the signed predecessor.
    let (_, parent) = predecessor(route, &statement)?;
    let prior_round = previous.map(borsh::from_slice::<Hash64>).transpose()?;
    if prior_round != parent
        || prior.len() > usize::from(u16::MAX)
        || prior.windows(2).any(|pair| pair[0] >= pair[1])
        || prior.binary_search(&statement.parent_assignment).is_err()
        || prior.binary_search(&id).is_ok()
    {
        return Err(invalid());
    }
    if index.len() > usize::from(u16::MAX)
        || reserved != Some(id)
        || key != &public_key(ledger::ROW, ledger::consumption_key(&statement))
        || receipt.block != point.block
        || cap.accepted_blue != point.blue_score
        || current != Some(receipt.round().as_byte_slice().as_slice())
        || index.windows(2).any(|pair| pair[0] >= pair[1])
        || index.binary_search(&id).is_err()
    {
        return Err(invalid());
    }
    // The exclusive start does not open or close a case. Only the original
    // index and this block's two clocks participate in replay, never wall time.
    let mut expected = index.iter().copied().filter(|other| *other != id);
    for other in prior {
        let old = state.tb1_stage_reservation(other)?.ok_or_else(invalid)?;
        if old.assignment != other
            || (old.retained_at(point.blue_score, point.daa_score, state.tb1_stage_has_open_case(other))?
                && expected.next() != Some(other))
        {
            return Err(invalid());
        }
    }
    if expected.next().is_some() {
        return Err(invalid());
    }
    let selected = state.tb1_common_role_assignment(statement.role_round)?.ok_or_else(invalid)?;
    let freeze = state.tb1_common_role_freeze(statement.role_round)?.ok_or_else(invalid)?;
    let decision = state.tb1_generation_decision(id)?.ok_or_else(invalid)?;
    check_receipt(&row, &statement, &decision, &freeze, &selected, &receipt, &cap)
}

/// A signed predecessor is still part of the history when its reservation
/// is no longer in ACTIVE. Only the original common recovery lacks a
/// handover pointer. A missing handover must not reopen that exception.
fn predecessor(
    route: &PalwKernelRouteStateV1,
    s: &authorization::Statement,
) -> io::Result<([CommonRoleSeat; 4], Option<Hash64>)> {
    let cap: stage_capacity::Reservation = read(route, stage_capacity::RECORD, s.parent_assignment)?;
    if cap.assignment != s.parent_assignment || cap.policy != s.policy {
        return Err(invalid());
    }
    let raw = route.aux.get(&(TABLE, public_key(handover::RECORD, s.role_round)));
    let (generation, plan, seats, pointer) = if let Some(raw) = raw {
        let old: handover::Handover = borsh::from_slice(raw)?;
        if old.assignment != s.parent_assignment || old.round() != s.role_round {
            return Err(invalid());
        }
        (old.epoch_number, old.plan, old.seats, Some(s.role_round))
    } else if let Some(first) = super::direct::selected(route)? {
        if first.assignment != s.parent_assignment || first.genesis != s.genesis
            || first.authority != s.parent_authority || first.reservations != cap.id() {
            return Err(invalid());
        }
        cap.check_plan_intervals(&first.plan, first.evidence_until_exclusive)?;
        (1, first.plan, first.seats, None)
    } else {
        let first: crate::palw_tb1::common_rebootstrap::CommonRecoveryReceipt =
            route.aux_row(TABLE, COMMON_RECOVERY_KEY).ok_or_else(invalid)?;
        let terms = first.terms;
        if terms.assignment() != s.parent_assignment || terms.genesis != s.genesis || terms.generation != 1 {
            return Err(invalid());
        }
        cap.check_plan_intervals(&terms.plan, terms.terms.evidence_until_exclusive)?;
        (terms.generation, terms.plan, terms.seats, None)
    };
    if generation.checked_add(1) != Some(s.generation) || s.deadline_exclusive_daa > plan.rounds[2].deadline_exclusive_daa {
        return Err(invalid());
    }
    Ok((seats, pointer))
}

pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    // A new successful decision carries its own opt-in marker. Check the
    // reverse edge as well so a missing row cannot downgrade a certified
    // generation to legacy semantics, even when Params have since changed.
    for ((_, key), raw) in route
        .aux
        .range((TABLE, generation::ROW.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(generation::ROW))
    {
        let decision: generation::Decision = borsh::from_slice(raw)?;
        if !decision.restart_enabled() {
            continue;
        }
        let id = Hash64::from_bytes(key[generation::ROW.len()..].try_into().map_err(|_| invalid())?);
        let has_certificate = route.aux.contains_key(&(TABLE, public_key(COHORT_CERTIFICATE, id)));
        let has_authority = route.aux.contains_key(&(TABLE, public_key(authorization::AUTHORITY, id)));
        if has_authority != has_certificate {
            return Err(invalid());
        }
        // CommonHandover writes both rows in one transition. ACTIVE is a
        // rolling index, so consult the original assignment even after expiry.
        let round = common_round_ref(id, RecoveryPurpose::Role);
        let started = route.aux.contains_key(&(TABLE, public_key(handover::RECORD, round)));
        let reserved = route.aux.contains_key(&(TABLE, public_key(stage_capacity::RECORD, id)));
        if started != reserved || (started && !has_certificate) {
            return Err(invalid());
        }
        if !has_certificate {
            continue;
        }
        let retained: Vec<u8> = read(route, COHORT_CERTIFICATE, id)?;
        let size = retained.len().checked_sub(authorization::CERTIFICATE_BYTES).ok_or_else(invalid)?;
        let signed: authorization::Statement = borsh::from_slice(&retained[..size])?;
        if signed.freeze != id || !route.aux.contains_key(&(TABLE, public_key(ledger::ROW, ledger::consumption_key(&signed)))) {
            return Err(invalid());
        }
    }
    let mut latest = None;
    let mut pending = None;
    for ((_, key), raw) in route
        .aux
        .range((TABLE, ledger::ROW.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(ledger::ROW))
    {
        let row: Record = borsh::from_slice(raw)?;
        let retained: Vec<u8> = read(route, COHORT_CERTIFICATE, row.assignment)?;
        let (message, packet) = retained.split_at(retained.len().checked_sub(authorization::CERTIFICATE_BYTES).ok_or_else(invalid)?);
        let s: authorization::Statement = borsh::from_slice(message)?;
        let decision: generation::Decision = read(route, generation::ROW, row.assignment)?;
        let freeze: CommonRoleFreeze = read(route, COMMON_ROLE_FREEZE, s.role_round)?;
        let selected: CommonRoleAssignment = read(route, COMMON_ROLE_ASSIGNMENT, s.role_round)?;
        let (prior_seats, prior_pointer) = predecessor(route, &s)?;
        let predecessor: Hash64 = read(route, authorization::AUTHORITY, s.parent_assignment)?;
        let authority: Hash64 = read(route, authorization::AUTHORITY, row.assignment)?;
        let edge: [Hash64; 3] = read(route, authorization::SUCCESSOR, predecessor)?;
        if key != &public_key(ledger::ROW, ledger::consumption_key(&s))
            || predecessor != s.parent_authority
            || authority != row.authority
            || row.certified_block == Hash64::default()
            || edge != [row.assignment, authority, row.certified_block]
            || freeze.id() != row.assignment
            || selected.freeze != row.assignment
            || selected.round != s.role_round
            || freeze.round != s.role_round
            || s.role_round != common_round_ref(s.parent_assignment, RecoveryPurpose::Role)
            || freeze.terms.next_schedule != decision.rules
            || row.service_from != freeze.terms.service_from_daa
        {
            return Err(invalid());
        }
        let mut keys = [[0; 2592]; 4];
        for (i, key) in keys.iter_mut().enumerate() {
            let binding = |id| -> io::Result<CommonDutyKeyBinding> {
                route
                    .aux_row::<CommonDutyKeyBinding>(TABLE, &common_keys_row(id, i as u8))
                    .filter(|b| b.assignment == id && usize::from(b.seat) == i)
                    .ok_or_else(invalid)
            };
            let next = binding(row.assignment)?;
            let old = binding(s.parent_assignment)?;
            let _: (Hash64, u64) = route.aux_row(TABLE, &common_key_point_row(row.assignment, i as u8)).ok_or_else(invalid)?;
            let _: (Hash64, u64) = route.aux_row(TABLE, &common_key_point_row(s.parent_assignment, i as u8)).ok_or_else(invalid)?;
            if old.operator != prior_seats[i].operator
                || old.bond != prior_seats[i].bond
                || old.network != next.network
                || next.operator != selected.seats[i].operator
                || next.bond != selected.seats[i].bond
                || next.successor_key_commitment() != s.key_commitments[i]
            {
                return Err(invalid());
            }
            *key = old.signing_key;
        }
        let voters = s.verify_packet(decision.opening()?, &keys, packet)?;
        if row.voters != voters.into_iter().fold(0, |bits, seat| bits | (1 << seat)) {
            return Err(invalid());
        }
        let round = common_round_ref(row.assignment, RecoveryPurpose::Role);
        let started = route.aux.get(&(TABLE, public_key(handover::RECORD, round)));
        let empty = Record { consumed_block: Hash64::default(), consumed_at: 0, ..row };
        if let Some(bytes) = started {
            let receipt: handover::Handover = borsh::from_slice(bytes)?;
            let reservation: stage_capacity::Reservation = read(route, stage_capacity::RECORD, row.assignment)?;
            check_receipt(&row, &s, &decision, &freeze, &selected, &receipt, &reservation)?;
            if latest.is_none_or(|(epoch, _)| epoch < receipt.epoch_number) {
                latest = Some((receipt.epoch_number, round));
            }
        } else {
            // The exclusive successor slot makes the pending predecessor
            // the actual current roster, including after the window expires.
            let pointer = route.aux.get(&(TABLE, handover::CURRENT.to_vec())).map(|b| borsh::from_slice::<Hash64>(b)).transpose()?;
            if row != empty
                || !row.matches_decision(&s, &decision, &selected)?
                || !row.allows(&s, row.service_from)?
                || pointer != prior_pointer
                || pending.replace(s.parent_assignment).is_some()
            {
                return Err(invalid());
            }
        }
    }
    let mut current_assignment = pending;
    if let Some((epoch, round)) = latest {
        let current: Hash64 = route.aux_row(TABLE, handover::CURRENT).ok_or_else(invalid)?;
        let head: handover::Handover = read(route, handover::RECORD, current)?;
        // Later handovers may already have retired historical reservations.
        // The newest allocation itself is always inserted by the writer.
        if head.round() != current
            || head.epoch_number < epoch
            || (head.epoch_number == epoch && current != round)
            || pending.is_some_and(|id| id != head.assignment)
        {
            return Err(invalid());
        }
        current_assignment = Some(head.assignment);
    }
    if let Some(id) = current_assignment {
        let active: Vec<Hash64> = route.aux_row(TABLE, stage_capacity::ACTIVE).ok_or_else(invalid)?;
        let last: stage_capacity::Reservation = read(route, stage_capacity::RECORD, id)?;
        if last.assignment != id
            || active.len() > usize::from(u16::MAX)
            || active.windows(2).any(|pair| pair[0] >= pair[1])
            || active.binary_search(&id).is_err()
            || active.iter().any(|id| !route.aux.contains_key(&(TABLE, public_key(stage_capacity::RECORD, *id))))
        {
            return Err(invalid());
        }
        // The latest allocation is the last instant at which old rows could
        // have been released. A case may have closed since that instant, so
        // require all still-live rows but do not evict extra historical holds.
        for ((_, key), bytes) in route
            .aux
            .range((TABLE, stage_capacity::RECORD.to_vec())..)
            .take_while(|((table, key), _)| *table == TABLE && key.starts_with(stage_capacity::RECORD))
        {
            let cap: stage_capacity::Reservation = borsh::from_slice(bytes)?;
            if key != &public_key(stage_capacity::RECORD, cap.assignment) {
                return Err(invalid());
            }
            if active.binary_search(&cap.assignment).is_ok() {
                continue;
            }
            let prefix = public_key(crate::palw_state_v2::bmr1::common_tb1::OPEN_CASE, cap.assignment);
            let pending =
                route.aux.range((TABLE, prefix.clone())..).next().is_some_and(|((t, k), _)| *t == TABLE && k.starts_with(&prefix));
            if cap.retained_at(last.accepted_blue, last.accepted_daa, pending)? {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

fn check_receipt(
    row: &Record,
    s: &authorization::Statement,
    decision: &generation::Decision,
    freeze: &CommonRoleFreeze,
    selected: &CommonRoleAssignment,
    receipt: &handover::Handover,
    reservation: &stage_capacity::Reservation,
) -> io::Result<()> {
    let empty = Record { consumed_block: Hash64::default(), consumed_at: 0, ..*row };
    let expected = generation::plan(decision.opening()?, &freeze.terms, &selected.seats).ok_or_else(invalid)?;
    if !row.matches_decision(s, decision, selected)?
        || receipt.block != row.consumed_block
        || receipt.seats != selected.seats
        || borsh::to_vec(&receipt.plan)? != borsh::to_vec(&expected)?
        || reservation.assignment != row.assignment
        || reservation.policy != s.policy
        || reservation.accepted_daa != row.consumed_at
        || receipt.assignment != row.assignment
        || receipt.source_round != s.role_round
        || receipt.epoch_number != s.generation
        || receipt.opening.commitment() != s.schedule
        || !empty.allows(s, row.consumed_at)?
        || empty.consume(receipt.block, row.consumed_at)? != *row
    {
        return Err(invalid());
    }
    reservation.check_plan_intervals(&expected, freeze.terms.evidence_until_exclusive)?;
    Ok(())
}
