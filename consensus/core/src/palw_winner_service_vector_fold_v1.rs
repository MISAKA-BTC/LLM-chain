//! A covered winner slot holds one stage rate from close through its hard DAA.
//! A later registration starts at the current DAA, so every older overlapping
//! interval is already active. Legacy rows without a marker turn occupy every
//! block in that interval. A shared-calendar row occupies only its own marker
//! turn: compute and transient Mass of distinct turns are not simultaneous.
//! Verification units stay additive because replay is metered on every DAA.
//! Reserving a turn does not prove that a selected block will include it.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_state_v2::qf1_terminal_court::{CLAIM_SERVICE_RATE, CLOCKS, HARD_DUE, TABLE};
use crate::palw_tb1::{
    winner_capacity::{PeriodicCourtStages, ServiceVector},
    winner_clock::Deadlines,
};

pub(in crate::palw_state_v2) const WINNER_SERVICE_VECTOR: &[u8; 8] = b"G14SVEC1";
pub(in crate::palw_state_v2) const WINNER_MARKER_TURN: &[u8; 8] = b"G14TRSV5";
pub(in crate::palw_state_v2) const CLAIM_MARKER_TURN: &[u8; 8] = b"G14TRCL5";

/// One repeating marker turn in the DAA calendar. DAA identifies the turn;
/// actual delivery still requires a selected block in that turn.
#[path = "palw_state_v2/gc2_shared_phase.rs"]
pub(in crate::palw_state_v2) mod gc2_shared_phase;

type MarkerTurn = (u8, u8, u64); // (period, phase, window width in DAA)

fn marker_turn_key(deadline: u64, reservation: Hash64) -> Vec<u8> {
    [WINNER_MARKER_TURN.as_slice(), &deadline.to_be_bytes(), reservation.as_byte_slice()].concat()
}

fn claim_turn_key(claim: Hash64) -> Vec<u8> {
    [CLAIM_MARKER_TURN.as_slice(), claim.as_byte_slice()].concat()
}

fn turn_covers((period, phase, width): MarkerTurn, daa: u64) -> bool {
    (2..=16).contains(&period) && phase < period && width > 0 && (daa / width) % u64::from(period) == u64::from(phase)
}

/// First DAA at or after the requested point in the signed phase. Do not
/// materialize a cycle: period * width can exceed the numeric DAA range.
fn next_turn_daa((period, phase, width): MarkerTurn, daa: u64) -> Option<u64> {
    let bucket = daa / width;
    let current = bucket % u64::from(period);
    let distance = (u64::from(phase) + u64::from(period) - current) % u64::from(period);
    if distance == 0 {
        return Some(daa);
    }
    bucket.checked_add(distance)?.checked_mul(width)
}

/// Include only buckets actually owned by this phase, including their endpoints.
fn placement_hits(turn: MarkerTurn, placement: [[u64; 3]; 3], from: u64, through: u64) -> bool {
    placement.iter().any(|&[first, last, _]| next_turn_daa(turn, first.max(from)).is_some_and(|daa| daa <= last.min(through)))
}

/// Match distinct phases in bounded slot order. Following the previous owner
/// allows a flexible slot to move when another slot has only one legal phase.
fn match_marker_phases(eligible: &[u16]) -> Result<Vec<u8>, &'static str> {
    fn place(slot: usize, eligible: &[u16], owners: &mut [Option<usize>; 16], seen: &mut u16) -> bool {
        for phase in 0..16 {
            let bit = 1u16 << phase;
            if eligible[slot] & bit == 0 || *seen & bit != 0 {
                continue;
            }
            *seen |= bit;
            if owners[phase].is_none_or(|prior| place(prior, eligible, owners, seen)) {
                owners[phase] = Some(slot);
                return true;
            }
        }
        false
    }
    if eligible.len() > 16 {
        return Err("too many shared Court slots");
    }
    let mut owners = [None; 16];
    for slot in (0..eligible.len()).rev() {
        let mut seen = 0u16;
        if !place(slot, eligible, &mut owners, &mut seen) {
            return Err("no distinct Court phases meet all slot deadlines");
        }
    }
    let mut phases = vec![0; eligible.len()];
    for (phase, slot) in owners.into_iter().enumerate() {
        if let Some(slot) = slot {
            phases[slot] = phase as u8;
        }
    }
    Ok(phases)
}

/// Try to retain an alternating two-phase dealer service interval. Two adjacent
/// phases cannot carry consecutive full strips with a selected acceptance block
/// between them. Existing signed Court deadlines remain the final authority.
fn match_shared_court_phases(eligible: &[u16], free: u16) -> Result<Vec<u8>, &'static str> {
    for dealer_mask in [0b0101u16, 0b1010] {
        if free & dealer_mask != dealer_mask {
            continue;
        }
        let protected: Vec<_> = eligible.iter().map(|&choices| choices & !dealer_mask).collect();
        if let Ok(turns) = match_marker_phases(&protected) {
            return Ok(turns);
        }
    }
    match_marker_phases(eligible)
}

#[cfg(test)]
#[test]
fn prospective_shared_court_preserves_two_alternating_dealer_phases() {
    assert_eq!(match_shared_court_phases(&[0b1101], 0b1101).unwrap(), vec![3]);
    assert_eq!(match_shared_court_phases(&[0b0111], 0b0111).unwrap(), vec![1]);
    assert_eq!(match_shared_court_phases(&[0b1110], 0b1110).unwrap(), vec![2]);
    assert_eq!(match_shared_court_phases(&[0b0100], 0b1101).unwrap(), vec![2]);
    let batch = match_shared_court_phases(&[0b1010, 0b1010], 0b1111).unwrap();
    assert!(batch.contains(&1) && batch.contains(&3));
    assert!(match_shared_court_phases(&[0b0100, 0b0100], 0b1111).is_err());
}

/// Match immutable slot periods on a bounded common grid. Old four-phase slots
/// consume two cells of an eight-phase grid and retain their original phase ID.
/// The same-period legacy path keeps the established ordering byte-for-byte.
fn match_mixed_court_phases(
    calendars: &[(u8, u64)],
    eligible: &[u16],
    grid: u8,
    width: u64,
    free: u16,
    protect_dealers: bool,
) -> Result<Vec<u8>, &'static str> {
    if calendars.len() != eligible.len() || calendars.is_empty() || calendars.len() > 16 || !(2..=16).contains(&grid) || width == 0 {
        return Err("invalid mixed Court phase inputs");
    }
    let mut options = Vec::with_capacity(calendars.len());
    for (&(period, own_width), &mask) in calendars.iter().zip(eligible) {
        if !(2..=16).contains(&period) || own_width != width || !grid.is_multiple_of(period) {
            return Err("incompatible bounded Court grid");
        }
        let mut choices = Vec::new();
        for phase in 0..period {
            if mask & (1u16 << phase) == 0 {
                continue;
            }
            let cells = gc2_shared_phase::calendar::blocked_mask(grid, width, (period, phase, width))?;
            if cells & !free == 0 {
                choices.push((phase, cells));
            }
        }
        if choices.is_empty() {
            return Err("no distinct Court phases meet all slot deadlines");
        }
        options.push(choices);
    }
    let mut order: Vec<_> = (0..options.len()).collect();
    // Place coarser historical reservations first, then the most constrained
    // domain. Both ties use the original slot order; no hash iteration occurs.
    order.sort_by_key(|&i| (std::cmp::Reverse(grid / calendars[i].0), options[i].len(), i));
    fn place(
        index: usize,
        order: &[usize],
        choices: &[Vec<(u8, u16)>],
        used: u16,
        remaining: &mut usize,
        phases: &mut [u8],
    ) -> Result<bool, &'static str> {
        if index == order.len() {
            return Ok(true);
        }
        let slot = order[index];
        for &(phase, cells) in &choices[slot] {
            *remaining = remaining.checked_sub(1).ok_or("mixed Court phase search bound exceeded")?;
            if cells & used != 0 {
                continue;
            }
            phases[slot] = phase;
            if place(index + 1, order, choices, used | cells, remaining, phases)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    let mut remaining = 65_536usize;
    let mut phases = vec![0; calendars.len()];
    if protect_dealers {
        if !grid.is_multiple_of(2) {
            return Err("shared Court grid cannot protect an opposite dealer pair");
        }
        for phase in 0..grid / 2 {
            let dealer = (1u16 << phase) | (1u16 << (phase + grid / 2));
            if dealer & !free != 0 {
                continue;
            }
            if place(0, &order, &options, !free | dealer, &mut remaining, &mut phases)? {
                return Ok(phases);
            }
        }
        return Err("no distinct Court phases preserve the funded dealer pair");
    }
    if place(0, &order, &options, !free, &mut remaining, &mut phases)? {
        return Ok(phases);
    }
    Err("no distinct Court phases meet all slot deadlines")
}

#[cfg(test)]
#[test]
fn capacity_eight_phases_keep_old_turn_four_new_pools_and_two_dealer_turns() {
    let old = (4, 1, 10);
    let free = free_marker_phases(8, 10, [Some(old)]).unwrap();
    assert_eq!(free, 0b1101_1101);
    let phases = match_mixed_court_phases(&[(8, 10); 4], &[free; 4], 8, 10, free, true).unwrap();
    let mut occupied = !free;
    for phase in phases {
        let bit = 1u16 << phase;
        assert_eq!(occupied & bit, 0);
        assert!(!gc2_shared_phase::calendar::overlap(old, (8, phase, 10)).unwrap());
        occupied |= bit;
    }
    let dealer = !occupied & 0xff;
    assert_eq!(dealer.count_ones(), 2);
    let first = dealer.trailing_zeros() as u8;
    assert_eq!(dealer, (1u16 << first) | (1u16 << (first + 4)));
    assert!(match_mixed_court_phases(&[(8, 10); 5], &[free; 5], 8, 10, free, true).is_err());
    // A crossing close may contain both original signed periods.
    let mixed = match_mixed_court_phases(&[(4, 10), (8, 10), (8, 10)], &[0b1101, free, free], 8, 10, free, true).unwrap();
    let turns = [(4, mixed[0], 10), (8, mixed[1], 10), (8, mixed[2], 10)];
    for (i, &a) in turns.iter().enumerate() {
        assert!(!gc2_shared_phase::calendar::overlap(old, a).unwrap());
        for &b in &turns[..i] {
            assert!(!gc2_shared_phase::calendar::overlap(a, b).unwrap());
        }
    }
}

#[cfg(test)]
#[test]
fn capacity_sixteen_phases_keep_two_old_turns_and_three_follow_on_pools() {
    // The original target may already hold an R11 four-phase contract when
    // capacity is adopted. Keep it and the older reservation unchanged.
    let mut combinations = 0;
    for first in 0..4 {
        assert!(free_marker_phases(16, 10, [Some((4, first, 10)); 2]).is_err());
        for second in first + 1..4 {
            combinations += 1;
            let old = [(4, first, 10), (4, second, 10)];
            let free = free_marker_phases(16, 10, old.map(Some)).unwrap();
            assert_eq!(free.count_ones(), 8);
            assert_eq!(free_marker_phases(16, 10, [Some(old[1]), Some(old[0])]).unwrap(), free);
            // Eight phases cannot keep both old turns, three new pools and
            // two dealer turns. Increasing stock alone cannot change this.
            let eight = free_marker_phases(8, 10, old.map(Some)).unwrap();
            assert_eq!(eight.count_ones(), 4);
            assert!(match_mixed_court_phases(&[(8, 10); 3], &[eight; 3], 8, 10, eight, true).is_err());
            let phases = match_mixed_court_phases(&[(16, 10); 3], &[free; 3], 16, 10, free, true).unwrap();
            let mut held = old.to_vec();
            for phase in phases {
                let new = (16, phase, 10);
                assert!(held.iter().all(|&turn| !gc2_shared_phase::calendar::overlap(turn, new).unwrap()));
                held.push(new);
            }
            let remaining = free_marker_phases(16, 10, held.iter().copied().map(Some)).unwrap();
            assert_eq!(remaining.count_ones(), 5);
            assert!((0..8).any(|phase| {
                let dealer = (1u16 << phase) | (1u16 << (phase + 8));
                dealer & remaining == dealer
            }));
            assert_eq!(&held[..2], &old);
            // The normal sequential arrival order preserves the same pair
            // without changing either old signed phase or later admitted turns.
            let mut sequential = old.to_vec();
            for _ in 0..3 {
                let free = free_marker_phases(16, 10, sequential.iter().copied().map(Some)).unwrap();
                let phase = match_mixed_court_phases(&[(16, 10)], &[free], 16, 10, free, true).unwrap()[0];
                sequential.push((16, phase, 10));
            }
            let remaining = free_marker_phases(16, 10, sequential.iter().copied().map(Some)).unwrap();
            assert_eq!(remaining.count_ones(), 5);
            assert!((0..8).any(|phase| {
                let dealer = (1u16 << phase) | (1u16 << (phase + 8));
                dealer & remaining == dealer
            }));
            assert_eq!(&sequential[..2], &old);
        }
    }
    assert_eq!(combinations, 6);
}

fn read_marker_turn(raw: &[u8]) -> Result<MarkerTurn, &'static str> {
    read_marker_booking(raw).map(|(turn, _)| turn)
}

#[derive(Clone, Copy)]
struct BookedStages {
    terms: PeriodicCourtStages,
    /// First acquisition phase when a prior TB1 close displaced the default.
    first: Option<u64>,
}

impl BookedStages {
    fn placement(self, turn: MarkerTurn, hard: u64) -> Result<[[u64; 3]; 3], &'static str> {
        let initial = self.terms.placement(turn, hard)?;
        let Some(first) = self.first else { return Ok(initial) };
        if first <= initial[0][0] {
            return Err("redundant or early Court placement");
        }
        let shifted = self.terms.placement_after(turn, hard, first - 1)?;
        if shifted[0][0] != first {
            return Err("unaligned Court placement");
        }
        Ok(shifted)
    }
}

fn read_marker_booking(raw: &[u8]) -> Result<(MarkerTurn, Option<BookedStages>), &'static str> {
    let invalid = "invalid Court stage reservation";
    let (turn, stages) = match raw.len() {
        10 => (borsh::from_slice::<MarkerTurn>(raw).map_err(|_| invalid)?, None),
        74 => {
            let (turn, terms) = borsh::from_slice::<(MarkerTurn, PeriodicCourtStages)>(raw).map_err(|_| invalid)?;
            (turn, Some(BookedStages { terms, first: None }))
        }
        82 => {
            let (turn, terms, first) = borsh::from_slice::<(MarkerTurn, PeriodicCourtStages, u64)>(raw).map_err(|_| invalid)?;
            (turn, Some(BookedStages { terms, first: Some(first) }))
        }
        _ => return Err(invalid),
    };
    let (period, phase, width) = turn;
    if !(2..=16).contains(&period) || phase >= period || width == 0 {
        return Err("invalid Court marker period, phase or width");
    }
    Ok((turn, stages))
}

pub(super) fn has_staged_marker_booking(
    route: &PalwKernelRouteStateV1,
    deadline: u64,
    reservation: Hash64,
) -> Result<bool, &'static str> {
    match route.aux.get(&(TABLE, marker_turn_key(deadline, reservation))) {
        Some(raw) => Ok(read_marker_booking(raw)?.1.is_some()),
        None => Ok(false),
    }
}

fn claim_booking(raw: &[u8]) -> Result<((u64, Hash64, MarkerTurn), bool), &'static str> {
    if raw.len() == 82 {
        return borsh::from_slice(raw).map(|booking| (booking, false)).map_err(|_| "invalid Claim marker booking");
    }
    let (booking, staged) = borsh::from_slice::<((u64, Hash64, MarkerTurn), bool)>(raw).map_err(|_| "invalid Claim stage booking")?;
    if !staged {
        return Err("invalid Claim stage booking version");
    }
    Ok((booking, true))
}

pub(in crate::palw_state_v2) fn staged_turn_covers(route: &PalwKernelRouteStateV1, claim: Hash64, daa: u64) -> bool {
    route
        .aux
        .get(&(TABLE, claim_turn_key(claim)))
        .and_then(|raw| claim_booking(raw).ok())
        .is_some_and(|((_, _, turn), staged)| staged && turn_covers(turn, daa))
}

/// Only the retained V2 activation selects finite, mixed-width occupancy.
struct PublicCourtSearch {
    work: usize,
    positions: usize,
    batch_size: usize,
}

impl PublicCourtSearch {
    /// Both owners draw from the same phase budget for this public quote.
    fn dealer_check<T>(
        search: &mut Option<Self>,
        dealer: &mut crate::palw_state_v2::gc2_dealer_lifecycle::shared_supply::DealerCalendar,
        check: impl FnOnce(&mut crate::palw_state_v2::gc2_dealer_lifecycle::shared_supply::DealerCalendar) -> std::io::Result<T>,
    ) -> std::io::Result<T> {
        if let Some(b) = search.as_ref() {
            dealer.remaining = dealer.remaining.min(b.work);
        }
        let result = check(dealer);
        if let Some(b) = search.as_mut() {
            b.work = dealer.remaining;
        }
        result
    }

    fn selected(state: &PalwChainStateV2) -> Result<Option<Self>, &'static str> {
        Ok(state.gc2_public_activation().map_err(|_| "invalid public Court calendar")?.and_then(|activation| {
            activation.adoption_v2.map(|adoption| Self {
                work: adoption.calendar.max_phase_work as usize,
                batch_size: 1,
                positions: usize::from(activation.rules.shared.positions.min(adoption.calendar.max_positions)),
            })
        }))
    }
}

fn free_marker_phases(period: u8, width: u64, turns: impl IntoIterator<Item = Option<MarkerTurn>>) -> Result<u16, &'static str> {
    if !(2..=16).contains(&period) || width == 0 {
        return Err("invalid Court marker period or width");
    }
    let mut used = 0u16;
    let mut previous = Vec::with_capacity(16);
    for turn in turns {
        let turn = turn.ok_or("legacy winner still has an exclusive Court marker")?;
        if previous.len() == 16 {
            return Err("too many live Court marker turns");
        }
        for &old in &previous {
            if gc2_shared_phase::calendar::overlap(old, turn)? {
                return Err("Court marker phase reserved twice");
            }
        }
        used |= gc2_shared_phase::calendar::blocked_mask(period, width, turn)?;
        previous.push(turn);
    }
    Ok((u16::MAX >> (16 - period)) & !used)
}

fn first_marker_turn(free: u16, period: u8, width: u64) -> Result<MarkerTurn, &'static str> {
    if free == 0 {
        return Err("no remaining independent Court marker turn");
    }
    Ok((period, free.trailing_zeros() as u8, width))
}

// Canonical fixed-width row scanned by the bounded snapshot reader. Keep the
// order independent of the in-memory layout of ServiceVector.
type WireRow = (u64, u64, u64, u64, u64);

fn vector_key(deadline: u64, reservation: Hash64) -> Vec<u8> {
    [WINNER_SERVICE_VECTOR.as_slice(), &deadline.to_be_bytes(), reservation.as_byte_slice()].concat()
}

pub(in crate::palw_state_v2) fn requires_service_vector(key: &[u8], raw: &[u8]) -> bool {
    (key.starts_with(WINNER_SERVICE_WINDOW) && raw.len() == 17) || (key.starts_with(WINNER_STOCK_SLOT) && raw.len() == 66)
}

pub(super) fn untag_owner<'a>(key: &[u8], raw: &'a [u8]) -> Result<&'a [u8], &'static str> {
    if !requires_service_vector(key, raw) {
        return Ok(raw);
    }
    if raw.last() != Some(&1) || (key.starts_with(WINNER_STOCK_SLOT) && raw.first() != Some(&1)) {
        return Err("invalid winner service ownership version");
    }
    Ok(&raw[..raw.len() - 1])
}

fn rows<'a>(route: &'a PalwKernelRouteStateV1, tag: &'static [u8; 8]) -> impl Iterator<Item = (&'a [u8], &'a [u8])> {
    route
        .aux
        .range((TABLE, tag.to_vec())..)
        .take_while(move |((table, key), _)| *table == TABLE && key.starts_with(tag))
        .map(|((_, key), raw)| (key.as_slice(), raw.as_slice()))
}

fn identity(key: &[u8]) -> Result<(u64, Hash64), &'static str> {
    let key: &[u8; 80] = key.try_into().map_err(|_| "invalid winner service vector key")?;
    Ok((
        u64::from_be_bytes(key[8..16].try_into().expect("fixed deadline")),
        Hash64::from_bytes(key[16..].try_into().expect("fixed ID")),
    ))
}

fn read_row(raw: &[u8], deadline: u64) -> Result<WireRow, &'static str> {
    let row: WireRow = borsh::from_slice(raw).map_err(|_| "invalid winner service vector")?;
    if row.0 > row.1 || row.1 > deadline || row.2 == 0 || row.3 == 0 || row.4 == 0 {
        return Err("invalid winner service vector bounds");
    }
    Ok(row)
}

/// Returns the only owner and verifies its signed upper bound. For assigned
/// stock the consuming Original stored the exact accepted and hard DAAs.
fn checked_owner(
    route: &PalwKernelRouteStateV1,
    deadline: u64,
    reservation: Hash64,
    close: u64,
    last_hard: u64,
) -> Result<Option<Hash64>, &'static str> {
    let window = service_window_key(deadline, reservation);
    let stock = stock_slot(deadline, reservation);
    match (route.aux.get(&(TABLE, window.clone())), route.aux.get(&(TABLE, stock.clone()))) {
        (Some(raw), None) if requires_service_vector(&window, raw) => {
            let (first, last) = decode_service_window(&window, raw)?;
            if close > first || last != last_hard {
                return Err("winner service vector differs from registered window");
            }
            Ok(None)
        }
        (None, Some(raw)) if requires_service_vector(&stock, raw) => {
            let claim = decode_winner_slot_owner(&stock, raw)?.ok_or("assigned winner service vector missing Claim")?;
            let clocks_key = [CLOCKS.as_slice(), claim.as_byte_slice()].concat();
            let clock: Deadlines = route.aux_row(TABLE, &clocks_key).ok_or("assigned winner service vector missing clocks")?;
            if clock.accepted < close || clock.accepted > last_hard || clock.hard_until != last_hard {
                return Err("winner service vector differs from assigned Claim");
            }
            Ok(Some(claim))
        }
        _ => Err("missing or conflicting winner service vector owner"),
    }
}

pub(in crate::palw_state_v2) fn validate_service_vector_snapshot(route: &PalwKernelRouteStateV1) -> Result<(), &'static str> {
    let mut remaining = crate::palw_gc2::public_activation::PublicCalendarV2::RULES.max_phase_work as usize;
    validate_service_vector_snapshot_with_budget(route, &mut remaining)
}

fn validate_service_vector_snapshot_with_budget(route: &PalwKernelRouteStateV1, remaining: &mut usize) -> Result<(), &'static str> {
    for (key, raw) in rows(route, WINNER_SERVICE_VECTOR) {
        let (deadline, reservation) = identity(key)?;
        let (close, hard, compute_mass, transient_mass, verification_units) = read_row(raw, deadline)?;
        if let Some(claim) = checked_owner(route, deadline, reservation, close, hard)? {
            let rate_key = [CLAIM_SERVICE_RATE.as_slice(), claim.as_byte_slice()].concat();
            let rate = ServiceVector { compute_mass, transient_mass, verification_units };
            if route.aux_row::<ServiceVector>(TABLE, &rate_key) != Some(rate) {
                return Err("assigned winner service vector differs from the Original");
            }
        }
    }
    let public = crate::palw_state_v2::gc2_protocol_profile::read_public_activation(route)
        .map_err(|_| "invalid public Court calendar")?
        .and_then(|a| {
            a.adoption_v2.map(|v2| (a.manifest.activation_daa, usize::from(a.rules.shared.positions.min(v2.calendar.max_positions))))
        });
    let mut marker_intervals = Vec::new();
    for (key, raw) in rows(route, WINNER_MARKER_TURN) {
        let (deadline, reservation) = identity(key)?;
        let (turn, stages) = read_marker_booking(raw)?;
        let vector = route.aux.get(&(TABLE, vector_key(deadline, reservation))).ok_or("marker turn missing service vector")?;
        let (close, hard, _, _, _) = read_row(vector, deadline)?;
        if let Some(stages) = stages {
            let window = service_window_key(deadline, reservation);
            let earliest_hard = match route.aux.get(&(TABLE, window.clone())) {
                Some(bytes) => decode_service_window(&window, bytes)?.0,
                None => hard,
            };
            if stages.terms.notice < close {
                return Err("Court notice predates its reservation");
            }
            stages.placement(turn, earliest_hard)?;
        }
        marker_intervals.push((close, hard, turn));
        if let Some(claim) = checked_owner(route, deadline, reservation, close, hard)?
            && route.aux.get(&(TABLE, claim_turn_key(claim))).and_then(|raw| claim_booking(raw).ok())
                != Some(((deadline, reservation, turn), stages.is_some()))
        {
            return Err("winner marker turn differs from its assigned Claim");
        }
    }
    // Rows opened before the V2 fence retain the original calendar tests.
    // For a later row compare both immutable grids on its common live range.
    // Later in the sorted order also means later in DAA.
    marker_intervals.sort_unstable();
    let mut active: Vec<(u64, MarkerTurn)> = Vec::new();
    for (close, hard, turn) in marker_intervals {
        active.retain(|(end, _)| *end >= close);
        let positions = public.filter(|(at, _)| close >= *at).map(|(_, limit)| limit);
        if positions.is_some_and(|limit| active.len() >= limit) {
            return Err("public Court reservation position limit exceeded");
        }
        for &(other_hard, other) in &active {
            if positions.is_some() {
                if gc2_shared_phase::calendar::overlap_in_range(other, turn, close, hard.min(other_hard), remaining)? {
                    return Err("overlapping Court reservations share a marker turn");
                }
                continue;
            }
            if (other.0, other.2) != (turn.0, turn.2) {
                let capacity = crate::palw_state_v2::gc2_protocol_profile::read_capacity(route)
                    .map_err(|_| "invalid prospective Court capacity")?
                    .ok_or("incompatible Court marker calendars")?;
                let allowed = |t: MarkerTurn| t.2 == capacity.width && (t.0 == 4 || t.0 == capacity.period);
                if !allowed(other) || !allowed(turn) {
                    return Err("incompatible Court marker calendars");
                }
            }
            if gc2_shared_phase::calendar::overlap(other, turn)? {
                return Err("overlapping Court reservations share a marker turn");
            }
        }
        // The public search and legacy phase bounds limit live competitors.
        active.push((hard, turn));
    }
    for (key, raw) in rows(route, CLAIM_MARKER_TURN) {
        let claim = Hash64::from_bytes(key[8..].try_into().map_err(|_| "invalid Claim marker turn key")?);
        let ((deadline, reservation, turn), staged) = claim_booking(raw)?;
        let vector = route.aux.get(&(TABLE, vector_key(deadline, reservation))).ok_or("Claim marker turn missing service vector")?;
        let (close, hard, _, _, _) = read_row(vector, deadline)?;
        if checked_owner(route, deadline, reservation, close, hard)? != Some(claim)
            || route
                .aux
                .get(&(TABLE, marker_turn_key(deadline, reservation)))
                .and_then(|raw| read_marker_booking(raw).ok())
                .map(|(turn, stages)| (turn, stages.is_some()))
                != Some((turn, staged))
        {
            return Err("Claim marker turn has no matching owned reservation");
        }
    }
    for tag in [WINNER_SERVICE_WINDOW, WINNER_STOCK_SLOT] {
        for (key, raw) in rows(route, tag) {
            if requires_service_vector(key, raw) {
                let (deadline, reservation) = identity(key)?;
                if !route.aux.contains_key(&(TABLE, vector_key(deadline, reservation))) {
                    return Err("versioned winner service reservation missing its capacity");
                }
            }
        }
    }
    Ok(())
}

fn unlent_mass(partition: [u64; 2], baseline: [u64; 2], used: [u64; 2]) -> Result<[u64; 2], &'static str> {
    let mut free = partition;
    for i in 0..2 {
        let borrowed = used[i].saturating_sub(baseline[i]);
        free[i] = partition[i].checked_sub(borrowed).ok_or("Court exceeds shared TB1 mass")?;
    }
    Ok(free)
}

#[test]
fn only_court_mass_above_the_dedicated_slice_uses_tb1_supply() {
    assert_eq!(unlent_mass([10, 20], [30, 40], [29, 40]), Ok([10, 20]));
    assert_eq!(unlent_mass([10, 20], [30, 40], [35, 60]), Ok([5, 0]));
    assert!(unlent_mass([10, 20], [30, 40], [41, 40]).is_err());
    assert!(unlent_mass([10, 20], [30, 40], [30, 61]).is_err());
}

/// Allow only currently unreserved TB1 Mass under the original combined cap.
/// No verification work, storage or room reserved for ordinary blocks is lent.
fn shared_room(mut court: ServiceVector, partition: [u64; 2], used: [u64; 2]) -> Result<ServiceVector, &'static str> {
    let free = |axis: usize| partition[axis].checked_sub(used[axis]).ok_or("TB1 windows exceed adopted partition");
    court.compute_mass = court.compute_mass.checked_add(free(0)?).ok_or("shared compute Mass overflows")?;
    court.transient_mass = court.transient_mass.checked_add(free(1)?).ok_or("shared transient Mass overflows")?;
    Ok(court)
}

impl PalwChainStateV2 {
    pub(in crate::palw_state_v2) fn registered_winner_service_rate(
        &self,
        deadline: u64,
        reservation: Hash64,
    ) -> Result<Option<ServiceVector>, &'static str> {
        let route = self.kernel_route.as_ref().ok_or("missing winner registration route")?;
        let window = service_window_key(deadline, reservation);
        let value = route.aux.get(&(TABLE, window.clone()));
        let stock = stock_slot(deadline, reservation);
        let old_stock = route.aux.get(&(TABLE, stock.clone()));
        if (value.is_some() && old_stock.is_some())
            || (value.is_none()
                && match old_stock {
                    Some(raw) => decode_winner_slot_owner(&stock, raw)?.is_some(),
                    None => true,
                })
        {
            return Err("winner rate requires exactly one unassigned timed registration");
        }
        let tagged = if let Some(raw) = value {
            decode_service_window(&window, raw)?;
            requires_service_vector(&window, raw)
        } else {
            false
        };
        match (tagged, route.aux.get(&(TABLE, vector_key(deadline, reservation)))) {
            (false, None) => Ok(None),
            (true, Some(raw)) => {
                let (close, hard, compute_mass, transient_mass, verification_units) = read_row(raw, deadline)?;
                if checked_owner(route, deadline, reservation, close, hard)?.is_some() {
                    return Err("winner service vector already assigned");
                }
                Ok(Some(ServiceVector { compute_mass, transient_mass, verification_units }))
            }
            _ => Err("missing or unexpected winner service vector"),
        }
    }

    pub(crate) fn gc2_legacy_court_load(&self, now: u64) -> Result<(ServiceVector, bool), &'static str> {
        let Some(route) = &self.kernel_route else { return Ok((ServiceVector::default(), false)) };
        let occupied = self.service_occupancy(route, now, ServiceVector::default(), false)?;
        let unit = ServiceVector { compute_mass: 1, transient_mass: 1, verification_units: 1 };
        let maximum = ServiceVector { compute_mass: u64::MAX, transient_mass: u64::MAX, verification_units: u64::MAX };
        let marker_occupied = match self.check_service_vector_at_close(now, now, unit, maximum, None, false, false) {
            Ok(()) => occupied.other_live,
            Err("historical winner still holds unquantified Court service" | "GC2 occupies the shared Court marker window") => true,
            Err(error) => return Err(error),
        };
        Ok((occupied.used, marker_occupied))
    }

    pub fn winner_service_room_at(
        &self,
        blue: u64,
        daa: u64,
        cap: ServiceVector,
        shared: Option<[u64; 2]>,
    ) -> Result<ServiceVector, &'static str> {
        let Some(partition) = shared else {
            return Ok(cap);
        };
        let used =
            crate::palw_tb1::stage_capacity::future_mass_peak(self, blue, daa, None).map_err(|_| "invalid selected TB1 calendar")?;
        shared_room(cap, partition, used)
    }

    /// Subtract only the part of existing Court occupancy that was lent by
    /// TB1. The dedicated Court baseline is outside the TB1 partition.
    pub(crate) fn tb1_unlent_mass(&self, daa: u64, cap: ServiceVector, partition: [u64; 2]) -> Result<[u64; 2], &'static str> {
        let route = self.kernel_route.as_ref().ok_or("missing selected Court route")?;
        let used = self.service_occupancy(route, daa, ServiceVector::default(), false)?.used;
        unlent_mass(partition, [cap.compute_mass, cap.transient_mass], [used.compute_mass, used.transient_mass])
    }

    pub(crate) fn tb1_mass_fits_winners(
        &self,
        daa: u64,
        cap: ServiceVector,
        partition: [u64; 2],
        used: [u64; 2],
    ) -> Result<bool, &'static str> {
        let room = shared_room(cap, partition, used)?;
        // Untimed history keeps the dedicated Court baseline. A new covered
        // reservation cannot coexist with unquantified historical service.
        let Some(route) = &self.kernel_route else {
            return Ok(true);
        };
        let occupied = self.service_occupancy(route, daa, ServiceVector::default(), false)?;
        // Court verification units stay on Court admission. TB1 verifier work is
        // not the same unit and does not share this Mass check.
        Ok(occupied.used.compute_mass <= room.compute_mass && occupied.used.transient_mass <= room.transient_mass)
    }

    /// Check a reservation that can land on any block. Distinct shared turns do
    /// not cancel that: this candidate is added to the busiest turn.
    pub fn check_winner_service_vector(
        &self,
        now: u64,
        last_hard: u64,
        demand: ServiceVector,
        limit: ServiceVector,
    ) -> Result<(), &'static str> {
        self.check_service_vector_at_close(now, last_hard, demand, limit, None, false, false)
    }

    /// Check one new shared-calendar slot. Its Mass shares a block only with
    /// legacy exclusive reservations, not with a different marker turn.
    /// Verification units of every live slot still add. A free turn is a
    /// separate `winner_marker_turn` check.
    pub fn admit_shared_winner_service(
        &self,
        now: u64,
        last_hard: u64,
        demand: ServiceVector,
        limit: ServiceVector,
        period: u8,
        width: u64,
    ) -> Result<(), &'static str> {
        self.admit_shared_winner_service_at(
            now,
            last_hard,
            demand,
            limit,
            period,
            width,
            None,
            0,
            &[],
            &mut PublicCourtSearch::selected(self)?,
        )
        .map(|_| ())
    }

    #[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
    fn admit_shared_winner_service_at(
        &self,
        now: u64,
        last_hard: u64,
        demand: ServiceVector,
        limit: ServiceVector,
        period: u8,
        width: u64,
        installing: Option<&[u8]>,
        extra_verification: u64,
        extra_turns: &[MarkerTurn],
        search: &mut Option<PublicCourtSearch>,
    ) -> Result<MarkerTurn, &'static str> {
        self.check_service_vector_at_close(now, last_hard, demand, limit, installing, false, true)?;
        if extra_verification > 0 {
            let base = match &self.kernel_route {
                Some(route) => self.service_occupancy(route, now, demand, true)?.used.verification_units,
                None => demand.verification_units,
            };
            let total = base.checked_add(extra_verification).ok_or("winner service verification capacity exhausted")?;
            if total > limit.verification_units {
                return Err("winner service verification capacity exhausted");
            }
        }
        first_marker_turn(self.free_winner_marker_phases_until(now, last_hard, period, width, extra_turns, search)?, period, width)
    }

    pub fn check_shared_winner_service_vector(
        &self,
        now: u64,
        last_hard: u64,
        demand: ServiceVector,
        limit: ServiceVector,
    ) -> Result<(), &'static str> {
        self.check_service_vector_at_close(now, last_hard, demand, limit, None, false, true)
    }

    /// A split-capable slot needs independent native marker turns for every
    /// funded part. The chain accepts only one such marker in a block, so even
    /// two small slots may not promise the same block to different Claims.
    pub fn winner_marker_turn(&self, now: u64, period: u8, width: u64) -> Result<MarkerTurn, &'static str> {
        self.winner_marker_turn_with(now, period, width, &[])
    }

    /// Earlier slots in one EXEC close count before any of them is written.
    /// Their Mass stays on separate turns. Their verification units add.
    pub fn preview_shared_winner_slots(
        &self,
        now: u64,
        limit: ServiceVector,
        slots: &[(u64, ServiceVector, u8, u64)],
    ) -> Result<Vec<MarkerTurn>, &'static str> {
        let mut extra_verification = 0u64;
        let mut taken = Vec::new();
        let mut search = PublicCourtSearch::selected(self)?;
        for &(last_hard, demand, period, width) in slots {
            let turn = self.admit_shared_winner_service_at(
                now,
                last_hard,
                demand,
                limit,
                period,
                width,
                None,
                extra_verification,
                &taken,
                &mut search,
            )?;
            taken.push(turn);
            extra_verification =
                extra_verification.checked_add(demand.verification_units).ok_or("winner service verification capacity exhausted")?;
        }
        Ok(taken)
    }

    /// Use the original signed dealer positions and ordinary reserve on prospective
    /// Court contracts. The ordinary caller supplies the authenticated batch.
    pub fn preview_shared_court_admission(
        &self,
        blue: u64,
        now: u64,
        limit: ServiceVector,
        stock: u64,
        slots: &[(u64, ServiceVector, u8, u64)],
        stages: &[Option<(PeriodicCourtStages, u64)>],
        planned_close: Option<u64>,
    ) -> Result<Vec<MarkerTurn>, &'static str> {
        let mut dealer = crate::palw_state_v2::gc2_dealer_lifecycle::shared_supply::DealerCalendar::load(self, None)
            .map_err(|_| "invalid paid dealer calendar")?;
        self.preview_court_with_dealer(blue, now, limit, stock, slots, stages, planned_close, &mut dealer)
    }
    pub(in crate::palw_state_v2) fn preview_court_with_dealer(
        &self,
        blue: u64,
        now: u64,
        limit: ServiceVector,
        stock: u64,
        slots: &[(u64, ServiceVector, u8, u64)],
        stages: &[Option<(PeriodicCourtStages, u64)>],
        planned_close: Option<u64>,
        dealer: &mut crate::palw_state_v2::gc2_dealer_lifecycle::shared_supply::DealerCalendar,
    ) -> Result<Vec<MarkerTurn>, &'static str> {
        use crate::palw_gc2::shared_court_schedule::{PERIOD, UNIT_WIDTH, calendar_for_state};
        if slots.len() != stages.len() || slots.is_empty() || slots.len() > 16 || stock == 0 {
            return Err("invalid prospective Court batch");
        }
        let (selected_period, width) = calendar_for_state(self).map_err(|_| "invalid selected Court calendar")?;
        let calendars: Vec<_> = slots.iter().map(|s| (s.2, s.3)).collect();
        let mut search = PublicCourtSearch::selected(self)?;
        if let Some(budget) = &mut search {
            budget.batch_size = slots.len();
        }
        let grid = if search.is_some() {
            if calendars.iter().any(|&(period, w)| !(2..=16).contains(&period) || (w != width && (period, w) != (PERIOD, UNIT_WIDTH)))
            {
                return Err("shared Court uses an unauthenticated native phase period");
            }
            selected_period
        } else {
            if calendars.iter().any(|&(period, w)| w != width || (period != selected_period && (period, w) != (PERIOD, UNIT_WIDTH))) {
                return Err("shared Court uses an unauthenticated native phase period");
            }
            gc2_shared_phase::calendar::common_period(std::iter::once(selected_period).chain(calendars.iter().map(|c| c.0)))?
        };
        let until = slots.iter().map(|s| s.0).max().ok_or("missing shared Court horizon")?;
        let (verification, mass) = PublicCourtSearch::dealer_check(&mut search, dealer, |d| d.court_bounds(self, now, until, stock))
            .map_err(|_| "shared stock or ordinary supply exhausted")?;
        let shared = ServiceVector {
            compute_mass: limit.compute_mass.min(mass[0]),
            transient_mass: limit.transient_mass.min(mass[1]),
            verification_units: limit.verification_units.min(verification),
        };
        let close = crate::palw_tb1::stage_capacity::latest_reserved_mining_close(self, blue, now, width)
            .map_err(|_| "invalid active TB1 close reservations")?
            .max(planned_close)
            .unwrap_or(now);
        let free = self.free_winner_marker_phases_until(now, until, grid, width, &[], &mut search)?;
        let mut eligible = Vec::with_capacity(slots.len());
        let mut verification = 0;
        for (&(last, demand, period, width), staged) in slots.iter().zip(stages) {
            self.check_service_vector_with_calendar(now, last, demand, shared, None, false, true, true)?;
            verification = u64::checked_add(verification, demand.verification_units).ok_or("shared Court verifier overflows")?;
            let mut mask = self.free_winner_marker_phases_until(now, last, period, width, &[], &mut search)?;
            for phase in 0..period {
                let turn = (period, phase, width);
                if mask & (1 << phase) == 0 {
                    continue;
                }
                if !PublicCourtSearch::dealer_check(&mut search, dealer, |d| d.court_turn_fits(turn, now, last))
                    .map_err(|_| "invalid shared dealer window")?
                    || staged.is_some_and(|(s, h)| s.notice < now || s.placement_after(turn, h, close).is_err())
                {
                    mask &= !(1 << phase);
                }
            }
            eligible.push(mask);
        }
        let old = match self.kernel_route.as_ref() {
            Some(r) => self.service_occupancy(r, now, ServiceVector::default(), true)?.used.verification_units,
            None => 0,
        };
        if old.checked_add(verification).is_none_or(|n| n > shared.verification_units) {
            return Err("shared ordinary and Court verification capacity exhausted");
        }
        let phases = if let Some(search) = &mut search {
            if slots.len() > search.positions {
                return Err("public Court reservation position limit exceeded");
            }
            let choices: Vec<_> = slots.iter().zip(&eligible).map(|(&(last, _, period, w), &mask)| (period, w, last, mask)).collect();
            gc2_shared_phase::calendar::match_public_batch(now, &choices, (selected_period, width), free, &mut search.work)?
        } else if selected_period == PERIOD && grid == PERIOD {
            match_shared_court_phases(&eligible, free)?
        } else {
            // New slots keep two opposite cells available for dealer progress.
            // Pure historical batches retain the old permissive fallback only
            // after trying the same protection on the enlarged physical grid.
            let protect = calendars.iter().any(|c| c.0 == selected_period);
            if protect {
                match_mixed_court_phases(&calendars, &eligible, grid, width, free, true)?
            } else {
                match_mixed_court_phases(&calendars, &eligible, grid, width, free, true)
                    .or_else(|_| match_mixed_court_phases(&calendars, &eligible, grid, width, free, false))?
            }
        };
        if let Some(search) = search {
            dealer.remaining = search.work;
        }
        Ok(phases.into_iter().zip(calendars).map(|(phase, (period, width))| (period, phase, width)).collect())
    }

    /// Select phases for a single verified batch after aggregate service admission.
    /// Keep the historical first-free assignment for batches without staged slots.
    pub fn plan_court_phases(
        &self,
        blue: u64,
        daa: u64,
        period: u8,
        width: u64,
        slots: &[Option<(PeriodicCourtStages, u64)>],
        planned_close_bound: Option<u64>,
    ) -> Result<Vec<MarkerTurn>, &'static str> {
        let mut search = PublicCourtSearch::selected(self)?;
        let free = if search.is_some() { u16::MAX } else { self.free_winner_marker_phases(daa, period, width, &[])? };
        if slots.len() > free.count_ones() as usize {
            return Err("no remaining independent Court marker turn");
        }
        let close = crate::palw_tb1::stage_capacity::latest_reserved_mining_close(self, blue, daa, width)
            .map_err(|_| "invalid active TB1 close reservations")?
            .max(planned_close_bound);
        let mut eligible = Vec::with_capacity(slots.len());
        for slot in slots {
            let mut mask = if search.is_some() {
                self.free_winner_marker_phases_until(daa, slot.map_or(u64::MAX, |(_, hard)| hard), period, width, &[], &mut search)?
            } else {
                free
            };
            if let Some((stages, hard)) = slot {
                if stages.notice < daa {
                    return Err("Court notice predates close");
                }
                for phase in 0..period {
                    let turn = (period, phase, width);
                    if mask & (1 << phase) != 0 && stages.placement_after(turn, *hard, close.unwrap_or(daa)).is_err() {
                        mask &= !(1 << phase);
                    }
                }
            }
            eligible.push(mask);
        }
        Ok(match_marker_phases(&eligible)?.into_iter().map(|phase| (period, phase, width)).collect())
    }

    fn winner_marker_turn_with(&self, now: u64, period: u8, width: u64, extra: &[MarkerTurn]) -> Result<MarkerTurn, &'static str> {
        first_marker_turn(self.free_winner_marker_phases(now, period, width, extra)?, period, width)
    }

    pub fn remaining_winner_marker_turns(&self, now: u64, period: u8, width: u64) -> Result<usize, &'static str> {
        Ok(self.free_winner_marker_phases(now, period, width, &[])?.count_ones() as usize)
    }

    fn free_winner_marker_phases(&self, now: u64, period: u8, width: u64, extra: &[MarkerTurn]) -> Result<u16, &'static str> {
        self.free_winner_marker_phases_until(now, u64::MAX, period, width, extra, &mut PublicCourtSearch::selected(self)?)
    }

    fn free_winner_marker_phases_until(
        &self,
        now: u64,
        last: u64,
        period: u8,
        width: u64,
        extra: &[MarkerTurn],
        search: &mut Option<PublicCourtSearch>,
    ) -> Result<u16, &'static str> {
        if let Some(search) = search {
            let mut free = gc2_shared_phase::calendar::available_in_range(period, width, now, last, &mut search.work)?;
            let mut occupied = extra.len();
            if let Some(route) = &self.kernel_route {
                for (key, raw) in rows(route, WINNER_SERVICE_VECTOR) {
                    search.work = search.work.checked_sub(1).ok_or("public Court phase search bound exceeded")?;
                    let (deadline, reservation) = identity(key)?;
                    let (close, hard, _, _, _) = read_row(raw, deadline)?;
                    let owner = checked_owner(route, deadline, reservation, close, hard)?;
                    let end = if owner.is_some_and(|c| self.qf1_unresolved_post_final_duty(c)) { last } else { last.min(hard) };
                    let start = now.max(close);
                    if start > end {
                        continue;
                    }
                    occupied += 1;
                    if occupied > search.positions {
                        return Err("public Court reservation position limit exceeded");
                    }
                    let turn = route
                        .aux
                        .get(&(TABLE, marker_turn_key(deadline, reservation)))
                        .ok_or("legacy winner still has an exclusive Court marker")?;
                    gc2_shared_phase::calendar::subtract_occupied(
                        &mut free,
                        period,
                        width,
                        read_marker_turn(turn)?,
                        start,
                        end,
                        &mut search.work,
                    )?;
                }
            }
            if occupied.checked_add(search.batch_size).is_none_or(|n| n > search.positions) {
                return Ok(0);
            }
            for &turn in extra {
                gc2_shared_phase::calendar::subtract_occupied(&mut free, period, width, turn, now, last, &mut search.work)?;
            }
            return Ok(free);
        }
        let Some(route) = &self.kernel_route else {
            return free_marker_phases(period, width, extra.iter().copied().map(Some));
        };
        let mut occupied = [None; 16];
        let mut count = 0;
        for (key, raw) in rows(route, WINNER_SERVICE_VECTOR) {
            let (deadline, reservation) = identity(key)?;
            let (close, hard, _, _, _) = read_row(raw, deadline)?;
            let owner = checked_owner(route, deadline, reservation, close, hard)?;
            if now > hard && owner.is_none_or(|claim| !self.qf1_unresolved_post_final_duty(claim)) {
                continue;
            }
            let Some(raw) = route.aux.get(&(TABLE, marker_turn_key(deadline, reservation))) else {
                return Err("legacy winner still has an exclusive Court marker");
            };
            *occupied.get_mut(count).ok_or("too many live Court marker turns")? = Some(read_marker_turn(raw)?);
            count += 1;
        }
        for turn in extra {
            *occupied.get_mut(count).ok_or("too many live Court marker turns")? = Some(*turn);
            count += 1;
        }
        free_marker_phases(period, width, occupied.into_iter().take(count))
    }

    /// Whether this candidate DAA belongs to the Claim's reserved marker turn.
    pub fn qf1_marker_turn_at(&self, claim: Hash64, daa: u64) -> bool {
        match self.fast_court_marker_available(claim) {
            Ok(Some(available)) => return available,
            Err(_) => return false,
            Ok(None) => {}
        }
        self.qf1_next_marker_daa(claim, daa) == Some(daa)
    }

    pub(crate) fn court_stages_overlap(&self, from: u64, through: u64) -> Result<bool, &'static str> {
        let Some(route) = &self.kernel_route else { return Ok(false) };
        let prefix = [WINNER_MARKER_TURN.as_slice(), &from.to_be_bytes()].concat();
        for ((table, key), raw) in route.aux.range((TABLE, prefix)..) {
            if *table != TABLE || !key.starts_with(WINNER_MARKER_TURN) {
                break;
            }
            let (turn, stages) = read_marker_booking(raw)?;
            let Some(stages) = stages else { continue };
            let (deadline, _) = identity(key)?;
            if placement_hits(turn, stages.placement(turn, deadline)?, from, through) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(in crate::palw_state_v2) fn check_stage_close_markers(
        &self,
        point: &PalwBlockContextV2,
        turn: MarkerTurn,
        stages: PeriodicCourtStages,
        hard: u64,
        planned_close_bound: Option<u64>,
    ) -> Result<Option<u64>, &'static str> {
        let booked = stages.placement(turn, hard)?;
        let last = crate::palw_tb1::stage_capacity::latest_reserved_mining_close(self, point.blue_score, point.daa_score, turn.2)
            .map_err(|_| "invalid active TB1 close reservations")?
            .max(planned_close_bound);
        let shifted = stages.placement_after(turn, hard, last.unwrap_or(point.daa_score))?;
        Ok((shifted[0][0] != booked[0][0]).then_some(shifted[0][0]))
    }

    /// New stage contracts pin the mergeset DAA step as their marker width.
    pub(in crate::palw_state_v2) fn staged_marker_step(&self, claim: Hash64) -> Result<Option<u64>, &'static str> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, claim_turn_key(claim)))) else {
            return Ok(None);
        };
        let ((_, _, (_, _, width)), staged) = claim_booking(raw)?;
        Ok(staged.then_some(width))
    }

    pub(crate) fn staged_claim_reservation(&self, claim: Hash64) -> Option<Hash64> {
        let raw = self.kernel_route.as_ref()?.aux.get(&(TABLE, claim_turn_key(claim)))?;
        let ((_, reservation, _), staged) = claim_booking(raw).ok()?;
        staged.then_some(reservation)
    }

    pub(in crate::palw_state_v2) fn qf1_next_marker_daa(&self, claim: Hash64, daa: u64) -> Option<u64> {
        let raw = self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, claim_turn_key(claim))));
        let Some(raw) = raw else { return Some(daa) };
        let ((_, _, turn), _) = claim_booking(raw).ok()?;
        let (period, phase, width) = turn;
        if !(2..=16).contains(&period) || phase >= period || width == 0 {
            return None;
        }
        next_turn_daa(turn, daa)
    }

    pub(in crate::palw_state_v2) fn registered_periodic_court_stages(
        &self,
        deadline: u64,
        reservation: Hash64,
    ) -> Result<Option<PeriodicCourtStages>, &'static str> {
        let raw = self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, marker_turn_key(deadline, reservation))));
        match raw {
            Some(raw) => read_marker_booking(raw).map(|(_, stages)| stages.map(|booking| booking.terms)),
            None => Ok(None),
        }
    }

    /// Recover the same latest-notice booking after ownership transfer or
    /// replay. Kept on the source reservation until its ordinary release.
    pub fn qf1_periodic_court_stages(&self, claim: Hash64) -> Result<Option<([[u64; 3]; 3], [u64; 3], u64)>, &'static str> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(raw) = route.aux.get(&(TABLE, claim_turn_key(claim))) else { return Ok(None) };
        let ((deadline, reservation, turn), staged) = claim_booking(raw)?;
        let raw = route.aux.get(&(TABLE, marker_turn_key(deadline, reservation))).ok_or("missing original marker reservation")?;
        let (booked, stages) = read_marker_booking(raw)?;
        if turn != booked || stages.is_some() != staged {
            return Err("Claim phase differs from original reservation");
        }
        let Some(stages) = stages else { return Ok(None) };
        let clock = self.qf1_deadlines(claim).ok_or("missing assigned Court deadline")?;
        let cycle = u64::from(turn.0).checked_mul(turn.2).ok_or("Court cycle overflow")?;
        Ok(Some((stages.placement(turn, clock.hard_until)?, stages.terms.markers, cycle)))
    }

    /// Another live reservation already owns this DAA's single primary marker.
    /// A shared turn owns only its own phase. A legacy row owns every DAA until
    /// it ends. The Claim's own reservation does not block its own carriage.
    pub fn court_marker_held_by_other(&self, claim: Hash64, daa: u64) -> bool {
        let Some(route) = &self.kernel_route else { return false };
        for (key, raw) in rows(route, WINNER_SERVICE_VECTOR) {
            let Ok((deadline, reservation)) = identity(key) else { return true };
            let Ok((close, hard, _, _, _)) = read_row(raw, deadline) else { return true };
            let Ok(owner) = checked_owner(route, deadline, reservation, close, hard) else { return true };
            if owner.is_some_and(|c| self.fast_final_contract_exists(c).unwrap_or(false))
                || self.fast_court_owns_reservation(reservation).unwrap_or(false)
            {
                continue;
            }
            if daa > hard && owner.is_none_or(|owner| !self.qf1_unresolved_post_final_duty(owner)) {
                continue;
            }
            if owner == Some(claim) {
                continue;
            }
            match route.aux.get(&(TABLE, marker_turn_key(deadline, reservation))) {
                None => return true,
                Some(raw) => match read_marker_turn(raw) {
                    Ok(turn) if turn_covers(turn, daa) => return true,
                    Ok(_) => {}
                    Err(_) => return true,
                },
            }
        }
        false
    }

    pub fn check_exclusive_winner_service_vector(
        &self,
        now: u64,
        last_hard: u64,
        demand: ServiceVector,
        limit: ServiceVector,
    ) -> Result<(), &'static str> {
        self.check_service_vector_at_close(now, last_hard, demand, limit, None, true, false)
    }

    fn check_service_vector_at_close(
        &self,
        now: u64,
        last_hard: u64,
        demand: ServiceVector,
        limit: ServiceVector,
        installing: Option<&[u8]>,
        exclusive_marker: bool,
        candidate_phased: bool,
    ) -> Result<(), &'static str> {
        self.check_service_vector_with_calendar(now, last_hard, demand, limit, installing, exclusive_marker, candidate_phased, false)
    }
    fn check_service_vector_with_calendar(
        &self,
        now: u64,
        last_hard: u64,
        demand: ServiceVector,
        limit: ServiceVector,
        installing: Option<&[u8]>,
        exclusive_marker: bool,
        candidate_phased: bool,
        dealer_phase_checked: bool,
    ) -> Result<(), &'static str> {
        if now > last_hard || demand.compute_mass == 0 || demand.transient_mass == 0 || demand.verification_units == 0 {
            return Err("empty winner service vector or interval");
        }
        if !dealer_phase_checked && self.gc2_marker_overlaps(now, last_hard).map_err(|_| "invalid GC2 shared calendar")? {
            return Err("GC2 occupies the shared Court marker window");
        }
        // The candidate's own rate must fit before an older exclusive row can
        // be the reason for refusal.
        fits(limit, demand)?;
        let Some(route) = self.kernel_route.as_ref() else { return Ok(()) };
        // Earlier timed contracts promised service without recording its rate.
        // Keep those contracts whole until their last possible hard DAA or until
        // the selected branch has retired an assigned service duty. Material
        // retention by itself does not occupy this service pool.
        for tag in [WINNER_SERVICE_WINDOW, WINNER_STOCK_SLOT] {
            for (key, raw) in rows(route, tag) {
                if requires_service_vector(key, raw) || Some(key) == installing {
                    continue;
                }
                let (funded, _) = identity(key)?;
                let live = if tag == WINNER_SERVICE_WINDOW {
                    decode_service_window(key, raw)?.1 >= now
                } else if let Some(claim) = decode_winner_slot_owner(key, raw)? {
                    let clocks_key = [CLOCKS.as_slice(), claim.as_byte_slice()].concat();
                    let clocks: Deadlines = route.aux_row(TABLE, &clocks_key).ok_or("historical winner missing its Court clock")?;
                    let due = [HARD_DUE.as_slice(), &clocks.hard_until.to_be_bytes(), claim.as_byte_slice()].concat();
                    self.qf1_unresolved_post_final_duty(claim) || (clocks.hard_until >= now && route.aux.contains_key(&(TABLE, due)))
                } else {
                    now <= funded
                };
                if live {
                    return Err("historical winner still holds unquantified Court service");
                }
            }
        }
        let occupied = self.service_occupancy(route, now, demand, candidate_phased)?;
        if exclusive_marker && occupied.other_live {
            return Err("native Court marker is reserved by another winner slot");
        }
        fits(limit, occupied.used)
    }

    /// Native legacy residue before admitting the separate ms Court lane.
    pub(crate) fn fast_court_legacy_service(&self, now: u64) -> Result<(ServiceVector, bool), &'static str> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok((ServiceVector::default(), false)) };
        let base = self.service_occupancy_base(route, now, ServiceVector::default(), false, false)?;
        let unit = ServiceVector { compute_mass: 1, transient_mass: 1, verification_units: 1 };
        let maximum = ServiceVector { compute_mass: u64::MAX, transient_mass: u64::MAX, verification_units: u64::MAX };
        let marker = match self.check_service_vector_at_close(now, now, unit, maximum, None, false, false) {
            Ok(()) => base.other_live,
            Err("historical winner still holds unquantified Court service" | "GC2 occupies the shared Court marker window") => true,
            Err(e) => return Err(e),
        };
        Ok((base.used, marker))
    }

    /// Mass that can share the candidate's block, plus every live verification total.
    /// Another shared turn is a different block. An unphased candidate can meet the busiest turn.
    fn service_occupancy(
        &self,
        route: &PalwKernelRouteStateV1,
        now: u64,
        demand: ServiceVector,
        candidate_phased: bool,
    ) -> Result<ServiceOccupancy, &'static str> {
        self.service_occupancy_base(route, now, demand, candidate_phased, true)
    }
    fn service_occupancy_base(
        &self,
        route: &PalwKernelRouteStateV1,
        now: u64,
        demand: ServiceVector,
        candidate_phased: bool,
        include_ms: bool,
    ) -> Result<ServiceOccupancy, &'static str> {
        let mut legacy_compute = if candidate_phased { 0 } else { demand.compute_mass };
        let mut legacy_transient = if candidate_phased { 0 } else { demand.transient_mass };
        let mut phased_compute = if candidate_phased { demand.compute_mass } else { 0 };
        let mut phased_transient = if candidate_phased { demand.transient_mass } else { 0 };
        let mut verification = demand.verification_units;
        let mut other_live = false;
        for (key, raw) in rows(route, WINNER_SERVICE_VECTOR) {
            let (deadline, reservation) = identity(key)?;
            let (close, hard, compute, transient, row_verification) = read_row(raw, deadline)?;
            if close > now {
                return Err("winner service vector starts after candidate DAA");
            }
            let owner = checked_owner(route, deadline, reservation, close, hard)?;
            if self.fast_court_owns_reservation(reservation).map_err(|_| "invalid prior ms Court capacity")? {
                continue;
            }
            // Only a newly signed ms contract transfers service ownership.
            // Actual stock/funding keep their original native ownership.
            if let Some(claim) = owner
                && self.fast_final_contract_exists(claim).map_err(|_| "invalid native ms Court contract")?
            {
                continue;
            }
            // Same duty as the marker turn: open material, split filing, or
            // opening exhaustion keeps the Mass after the hard DAA.
            if now > hard && owner.is_none_or(|claim| !self.qf1_unresolved_post_final_duty(claim)) {
                continue;
            }
            other_live = true;
            verification = verification.checked_add(row_verification).ok_or("winner service verification capacity exhausted")?;
            let phased = match route.aux.get(&(TABLE, marker_turn_key(deadline, reservation))) {
                Some(raw) => {
                    read_marker_turn(raw)?;
                    true
                }
                None => false,
            };
            if phased {
                // A shared candidate occupies its own turn. Another turn is a
                // different block, so its Mass is not part of this admission.
                // An unphased candidate can land on the busiest existing turn.
                if !candidate_phased {
                    phased_compute = phased_compute.max(compute);
                    phased_transient = phased_transient.max(transient);
                }
            } else {
                legacy_compute = legacy_compute.checked_add(compute).ok_or("winner service compute Mass exhausted")?;
                legacy_transient = legacy_transient.checked_add(transient).ok_or("winner service transient Mass exhausted")?;
            }
        }
        if include_ms {
            let (count, ms) = self.fast_court_reserved_service().map_err(|_| "invalid reserved ms Court service")?;
            other_live |= count > 0;
            legacy_compute = legacy_compute.checked_add(ms.compute_mass).ok_or("ms Court compute capacity overflow")?;
            legacy_transient = legacy_transient.checked_add(ms.transient_mass).ok_or("ms Court transient capacity overflow")?;
            verification = verification.checked_add(ms.verification_units).ok_or("ms Court verification capacity overflow")?;
        }
        Ok(ServiceOccupancy {
            other_live,
            used: ServiceVector {
                compute_mass: legacy_compute.checked_add(phased_compute).ok_or("winner service compute Mass exhausted")?,
                transient_mass: legacy_transient.checked_add(phased_transient).ok_or("winner service transient Mass exhausted")?,
                verification_units: verification,
            },
        })
    }
}

struct ServiceOccupancy {
    other_live: bool,
    used: ServiceVector,
}

fn fits(limit: ServiceVector, used: ServiceVector) -> Result<(), &'static str> {
    if used.compute_mass > limit.compute_mass {
        return Err("winner service compute Mass exhausted");
    }
    if used.transient_mass > limit.transient_mass {
        return Err("winner service transient Mass exhausted");
    }
    if used.verification_units > limit.verification_units {
        return Err("winner service verification capacity exhausted");
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn reserve_winner_service_vector(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    deadline: u64,
    reservation: Hash64,
    last_hard: u64,
    demand: ServiceVector,
    limit: ServiceVector,
    marker_turn: Option<MarkerTurn>,
    stages: Option<PeriodicCourtStages>,
    planned_close_bound: Option<u64>,
) -> Result<(), PalwStateV2Error> {
    reserve_winner_service_vector_with_calendar(
        builder,
        point,
        deadline,
        reservation,
        last_hard,
        demand,
        limit,
        marker_turn,
        stages,
        planned_close_bound,
        false,
    )
}
#[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
pub(in crate::palw_state_v2) fn reserve_winner_service_vector_with_calendar(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    deadline: u64,
    reservation: Hash64,
    last_hard: u64,
    demand: ServiceVector,
    limit: ServiceVector,
    marker_turn: Option<MarkerTurn>,
    stages: Option<PeriodicCourtStages>,
    planned_close_bound: Option<u64>,
    dealer_phase_checked: bool,
) -> Result<(), PalwStateV2Error> {
    let dedicated = limit;
    let limit = builder
        .state
        .winner_service_room_at(point.blue_score, point.daa_score, limit, builder.extras.winner_tb1_mass_partition)
        .map_err(refused)?;
    let window = service_window_key(deadline, reservation);
    // Split filing makes witness carriage available. It does not by itself
    // exclusive-lock the Court. Only a close without a shared marker calendar
    // keeps the legacy overlap refusal.
    if let Some((period, phase, width)) = marker_turn {
        builder
            .state
            .check_service_vector_with_calendar(
                point.daa_score,
                last_hard,
                demand,
                limit,
                Some(&window),
                false,
                true,
                dealer_phase_checked,
            )
            .map_err(refused)?;
        let mut search = PublicCourtSearch::selected(&builder.state).map_err(refused)?;
        let free = builder
            .state
            .free_winner_marker_phases_until(point.daa_score, last_hard, period, width, &[], &mut search)
            .map_err(refused)?;
        if phase >= period || free & (1 << phase) == 0 {
            return Err(refused("no remaining independent Court marker turn"));
        }
    } else {
        let legacy_exclusive = builder.extras.winner_exclusive_marker;
        builder
            .state
            .check_service_vector_at_close(point.daa_score, last_hard, demand, limit, Some(&window), legacy_exclusive, false)
            .map_err(refused)?;
    }
    let route = builder.state.kernel_route.as_ref().ok_or_else(|| refused("winner service vector has no registered slot"))?;
    let key = vector_key(deadline, reservation);
    let raw = route.aux.get(&(TABLE, window.clone())).ok_or_else(|| refused("winner service vector requires an unassigned window"))?;
    let (first, last) = decode_service_window(&window, raw).map_err(refused)?;
    if requires_service_vector(&window, raw)
        || last != last_hard
        || point.daa_score > first
        || route.aux.contains_key(&(TABLE, key.clone()))
    {
        return Err(refused("winner service vector window mismatch or duplicate"));
    }
    let displaced_first = if let Some(stages) = stages {
        let turn = marker_turn.ok_or_else(|| refused("Court stage reservation has no phase"))?;
        if stages.notice < point.daa_score {
            return Err(refused("Court notice predates close"));
        }
        let displaced = builder.state.check_stage_close_markers(point, turn, stages, first, planned_close_bound).map_err(refused)?;
        if planned_close_bound.is_some() {
            // Future assignments may use the whole TB1 partition. The Court
            // booking must fit without borrowing their unassigned room.
            fits(dedicated, demand).map_err(refused)?;
        } else if let Some(partition) = builder.extras.winner_tb1_mass_partition {
            use crate::palw_tb1::stage_capacity::{SelectedPositionBounds, selected_position_upper_bounds};
            let layout = BookedStages { terms: stages, first: displaced }.placement(turn, first).map_err(refused)?;
            let bounds = layout.map(|[daa_min, daa_max, _]| SelectedPositionBounds {
                blue_min: point.blue_score,
                blue_max: u64::MAX,
                daa_min,
                daa_max,
            });
            let occupied = selected_position_upper_bounds(&builder.state, &bounds)
                .map_err(|_| refused("invalid TB1 capacity at reserved Court positions"))?;
            for used in occupied {
                let room = shared_room(dedicated, partition, [used.0[0], used.0[1]]).map_err(refused)?;
                fits(room, demand).map_err(refused)?;
            }
        }
        displaced
    } else {
        None
    };
    let row: WireRow = (point.daa_score, last_hard, demand.compute_mass, demand.transient_mass, demand.verification_units);
    builder.write_kernel_row_encoded_v1(TABLE, &window, Some(&(first, last, true)))?;
    if let Some(turn) = marker_turn {
        let key = marker_turn_key(deadline, reservation);
        if let Some(stages) = stages {
            if let Some(first) = displaced_first {
                builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&(turn, stages, first)))?;
            } else {
                builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&(turn, stages)))?;
            }
        } else {
            builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&turn))?;
        }
    }
    builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&row))
}

pub(super) fn assign(
    builder: &mut TransitionBuilder<'_>,
    deadline: u64,
    reservation: Hash64,
    now: u64,
    last: u64,
    hard: u64,
    claim: Hash64,
    required: bool,
) -> Result<(), PalwStateV2Error> {
    let route = builder.state.kernel_route.as_ref().ok_or_else(|| refused("winner service vector route missing"))?;
    let key = vector_key(deadline, reservation);
    match (required, route.aux.get(&(TABLE, key.clone()))) {
        (false, None) => Ok(()),
        (true, Some(raw)) => {
            let (close, funded_hard, compute, transient, verification) = read_row(raw, deadline).map_err(refused)?;
            if close > now || hard < now || hard > last || funded_hard != last {
                return Err(refused("winner service vector assignment exceeds registered interval"));
            }
            if let Some(raw) = route.aux.get(&(TABLE, marker_turn_key(deadline, reservation))) {
                let (turn, stages) = read_marker_booking(raw).map_err(refused)?;
                let booking = (deadline, reservation, turn);
                if let Some(stages) = stages {
                    stages.placement(turn, hard).map_err(refused)?;
                    builder.write_kernel_row_encoded_v1(TABLE, &claim_turn_key(claim), Some(&(booking, true)))?;
                } else {
                    builder.write_kernel_row_encoded_v1(TABLE, &claim_turn_key(claim), Some(&booking))?;
                }
            }
            builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&(close, hard, compute, transient, verification)))
        }
        _ => Err(refused("winner service vector ownership version mismatch")),
    }
}

pub(super) fn release(builder: &mut TransitionBuilder<'_>, deadline: u64, reservation: Hash64) -> Result<(), PalwStateV2Error> {
    let key = vector_key(deadline, reservation);
    if builder.state.kernel_route.as_ref().is_none_or(|route| !route.aux.contains_key(&(TABLE, key.clone()))) {
        return Err(refused("winner service vector missing at release"));
    }
    let marker = marker_turn_key(deadline, reservation);
    if let Some(route) = builder.state.kernel_route.as_ref()
        && route.aux.contains_key(&(TABLE, marker.clone()))
    {
        let raw = route.aux.get(&(TABLE, key.clone())).ok_or_else(|| refused("missing Court service vector"))?;
        let (close, hard, _, _, _) = read_row(raw, deadline).map_err(refused)?;
        if let Some(claim) = checked_owner(route, deadline, reservation, close, hard).map_err(refused)? {
            builder.write_kernel_row(TABLE, claim_turn_key(claim), None)?;
        }
        builder.write_kernel_row(TABLE, marker, None)?;
    }
    builder.write_kernel_row(TABLE, key, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;

    #[test]
    fn shared_phases_match_all_slots_or_refuse() {
        assert_eq!(match_marker_phases(&[0b11, 0b01]), Ok(vec![1, 0]));
        assert_eq!(match_marker_phases(&[0b01, 0b11, 0b110]), Ok(vec![0, 1, 2]));
        assert!(match_marker_phases(&[0b11; 3]).is_err());
        assert_eq!(match_marker_phases(&[u16::MAX; 16]).unwrap(), (0..16).collect::<Vec<u8>>());
    }

    #[test]
    fn marker_phase_jump_matches_first_eligible_daa() {
        for period in 2u8..=16 {
            for phase in 0..period {
                for width in 1..=4 {
                    let turn = (period, phase, width);
                    let cycle = u64::from(period) * width;
                    for start in 0..2 * cycle {
                        assert_eq!(next_turn_daa(turn, start), (start..=start + cycle).find(|&daa| turn_covers(turn, daa)));
                    }
                }
            }
        }
        assert_eq!(next_turn_daa((16, 1, u64::MAX), 0), Some(u64::MAX));
        assert_eq!(next_turn_daa((16, 2, u64::MAX), 0), None);
    }

    #[test]
    fn shared_marker_turns_are_deterministic_and_keep_legacy_exclusivity() {
        let first = |turns: &[Option<MarkerTurn>]| first_marker_turn(free_marker_phases(2, 3, turns.iter().copied())?, 2, 3);
        assert_eq!(first(&[]), Ok((2, 0, 3)));
        assert_eq!(first(&[Some((2, 0, 3))]), Ok((2, 1, 3)));
        assert_eq!(first(&[Some((2, 1, 3))]), Ok((2, 0, 3)));
        assert!(first(&[None]).is_err());
        assert!(first(&[Some((2, 0, 3)), Some((2, 1, 3))]).is_err());
        assert!(first(&[Some((2, 0, 3)), Some((2, 0, 3))]).is_err());
        assert!(first(&[Some((3, 0, 3))]).is_err());
        assert_eq!(free_marker_phases(16, 1, []), Ok(u16::MAX));
    }

    fn state_with_window(close: u64, first: u64, last: u64, deadline: u64) -> (PalwChainStateV2, Hash64) {
        let id = Hash64::from_u64_word;
        let reservation = id(5);
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(1), id(2)), None, Default::default());
        route.aux.insert((TABLE, service_window_key(deadline, reservation)), borsh::to_vec(&(first, last, true)).unwrap());
        let vector: WireRow = (close, last, 3, 5, 7);
        route.aux.insert((TABLE, vector_key(deadline, reservation)), borsh::to_vec(&vector).unwrap());
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route);
        (state, reservation)
    }

    #[test]
    fn public_quote_preserves_legacy_marker_through_its_original_deadline() {
        let (mut state, reservation) = state_with_window(170, 179, 209, 250);
        let original = borsh::to_vec(&(4u8, 1u8, 10u64)).unwrap();
        let key = (TABLE, marker_turn_key(250, reservation));
        state.kernel_route.as_mut().unwrap().aux.insert(key.clone(), original.clone());
        let mut budget = Some(PublicCourtSearch { work: 65_536, positions: 128, batch_size: 1 });
        // The old phase includes DAA 179. Its next bucket starts at 210,
        // after its original hard DAA. Public phase 1 is usable from 180.
        assert_eq!(state.free_winner_marker_phases_until(179, 219, 4, 180, &[], &mut budget), Ok(0b0010));
        assert_eq!(state.kernel_route.as_ref().unwrap().aux[&key], original);
        // Historical decoding still refuses to reinterpret unequal widths.
        assert!(state.free_winner_marker_phases_until(179, 219, 4, 180, &[], &mut None).is_err());
        let mut short = Some(PublicCourtSearch { work: 1, positions: 128, batch_size: 1 });
        assert!(state.free_winner_marker_phases_until(179, 219, 4, 180, &[], &mut short).is_err());
        let mut full = Some(PublicCourtSearch { work: 65_536, positions: 2, batch_size: 2 });
        assert_eq!(state.free_winner_marker_phases_until(179, 219, 4, 180, &[], &mut full), Ok(0));
    }

    #[test]
    fn public_v2_snapshot_rechecks_both_widths_and_inclusive_hard_after_restore() {
        use crate::palw_state_v2::gc2_protocol_profile::{PROFILE_KEY, PUBLIC_ACTIVATION_KEY, ProtocolProfileRow};
        let (_, activation) = crate::palw_gc2::public_activation::fixture_v2();
        let fence = activation.manifest.activation_daa;
        let cycle = (fence / 720 + 1) * 720;
        let (mut state, old) = state_with_window(fence - 1, cycle + 179, cycle + 209, cycle + 250);
        let route = state.kernel_route.as_mut().unwrap();
        let profile = ProtocolProfileRow { version: 1, manifest: activation.manifest };
        route.aux.insert((TABLE, PROFILE_KEY.to_vec()), borsh::to_vec(&profile).unwrap());
        route.aux.insert((TABLE, PUBLIC_ACTIVATION_KEY.to_vec()), borsh::to_vec(&activation).unwrap());
        route.aux.insert((TABLE, marker_turn_key(cycle + 250, old)), borsh::to_vec(&(4u8, 1u8, 10u64)).unwrap());
        let now = cycle + 179;
        let end = cycle + 219;
        let new = Hash64::from_u64_word(11);
        let key = |id| (TABLE, vector_key(cycle + 250, id));
        assert_eq!(state.admit_shared_winner_service(now, end, vector(1, 1, 1), vector(100, 100, 100), 4, 180), Ok(()));
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert(key(new), borsh::to_vec(&(now, end, 1u64, 1u64, 1u64)).unwrap());
        route.aux.insert((TABLE, service_window_key(cycle + 250, new)), borsh::to_vec(&(end, end, true)).unwrap());
        route.aux.insert((TABLE, marker_turn_key(cycle + 250, new)), borsh::to_vec(&(4u8, 1u8, 180u64)).unwrap());
        // Native restore requires each service window to retain its own positive material quantity.
        let material = |id| (TABLE, crate::palw_state_v2::palw_court_capacity_fold_v1::public_material_key(id).to_vec());
        route.aux.insert(material(old), borsh::to_vec(&128u64).unwrap());
        let incomplete = borsh::to_vec(route).unwrap();
        assert!(borsh::from_slice::<PalwKernelRouteStateV1>(&incomplete).is_err());
        route.aux.insert(material(new), borsh::to_vec(&256u64).unwrap());
        let raw = borsh::to_vec(route).unwrap();
        let mut restored: PalwKernelRouteStateV1 = borsh::from_slice(&raw).unwrap();
        assert_eq!(restored.aux_row::<u64>(TABLE, &material(old).1), Some(128));
        assert_eq!(restored.aux_row::<u64>(TABLE, &material(new).1), Some(256));
        validate_service_vector_snapshot(&restored).unwrap();
        // A nested snapshot check must spend the caller's remaining comparisons.
        let mut exhausted = 0;
        assert_eq!(
            validate_service_vector_snapshot_with_budget(&restored, &mut exhausted),
            Err("public Court phase search bound exceeded")
        );
        // One additional DAA now includes the old phase's next bucket.
        restored.aux.insert(key(old), borsh::to_vec(&(fence - 1, cycle + 210, 3u64, 5u64, 7u64)).unwrap());
        restored.aux.insert((TABLE, service_window_key(cycle + 250, old)), borsh::to_vec(&(now, cycle + 210, true)).unwrap());
        assert_eq!(validate_service_vector_snapshot(&restored), Err("overlapping Court reservations share a marker turn"));
    }

    #[test]
    fn displaced_acquisition_remains_protected_after_snapshot_read() {
        let (mut state, reservation) = state_with_window(8, 56, 58, 60);
        let turn: MarkerTurn = (2, 0, 3);
        let terms = PeriodicCourtStages { notice: 12, windows: [20, 1, 10, 12], markers: [2, 1, 1] };
        let key = marker_turn_key(60, reservation);
        let initial = terms.placement(turn, 56).unwrap();
        let shifted = terms.placement_after(turn, 56, 20).unwrap();
        assert_eq!(initial[0], [18, 26, 32]);
        assert_eq!(shifted[0], [24, 32, 32]);
        assert_eq!(initial[1..], shifted[1..]);
        assert!(terms.placement_after(turn, 56, 24).is_err());
        let set = |state: &mut PalwChainStateV2, first: u64| {
            state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key.clone()), borsh::to_vec(&(turn, terms, first)).unwrap());
        };
        set(&mut state, 24);
        validate_service_vector_snapshot(state.kernel_route.as_ref().unwrap()).unwrap();
        assert!(!state.court_stages_overlap(18, 20).unwrap());
        assert!(state.court_stages_overlap(30, 32).unwrap());
        for invalid in [0, 18, 25, 30] {
            set(&mut state, invalid);
            assert!(validate_service_vector_snapshot(state.kernel_route.as_ref().unwrap()).is_err());
        }
    }

    #[test]
    fn overlapping_protected_windows_have_distinct_marker_turns() {
        let (mut state, first) = state_with_window(3, 5, 9, 11);
        assert!(state.winner_marker_turn(5, 2, 3).is_err(), "existing legacy contract keeps its reserved marker");
        let second = Hash64::from_u64_word(9);
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, marker_turn_key(11, first)), borsh::to_vec(&(2u8, 0u8, 3u64)).unwrap());
        assert_eq!(state.winner_marker_turn(5, 2, 3), Ok((2, 1, 3)));
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, service_window_key(13, second)), borsh::to_vec(&(6u64, 11u64, true)).unwrap());
        let vector: WireRow = (5, 11, 3, 5, 7);
        route.aux.insert((TABLE, vector_key(13, second)), borsh::to_vec(&vector).unwrap());
        route.aux.insert((TABLE, marker_turn_key(13, second)), borsh::to_vec(&(2u8, 1u8, 3u64)).unwrap());
        validate_service_vector_snapshot(route).unwrap();
        assert!(state.winner_marker_turn(5, 2, 3).is_err());
        assert_eq!(state.winner_marker_turn(10, 2, 3), Ok((2, 0, 3)));
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, marker_turn_key(13, second)), borsh::to_vec(&(2u8, 0u8, 3u64)).unwrap());
        assert!(validate_service_vector_snapshot(route).is_err());
        for incompatible in [(3u8, 1u8, 3u64), (2, 1, 4)] {
            route.aux.insert((TABLE, marker_turn_key(13, second)), borsh::to_vec(&incompatible).unwrap());
            assert_eq!(validate_service_vector_snapshot(route), Err("incompatible Court marker calendars"));
        }
        // The original reservation occupies DAA 9 inclusively.
        for close in [9u64, 10] {
            route.aux.insert((TABLE, service_window_key(13, second)), borsh::to_vec(&(close, 11u64, true)).unwrap());
            let vector: WireRow = (close, 11, 3, 5, 7);
            route.aux.insert((TABLE, vector_key(13, second)), borsh::to_vec(&vector).unwrap());
            assert_eq!(validate_service_vector_snapshot(route).is_ok(), close == 10);
        }
    }

    #[test]
    fn another_reservation_holds_only_its_own_marker_phase() {
        let (mut state, reservation) = state_with_window(3, 5, 9, 11);
        let other = Hash64::from_u64_word(4);
        assert!(state.court_marker_held_by_other(other, 5), "a legacy row occupies every live DAA");
        assert!(!state.court_marker_held_by_other(other, 10), "the row ends at its hard DAA");
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, marker_turn_key(11, reservation)), borsh::to_vec(&(2u8, 0u8, 180u64)).unwrap());
        assert!(state.court_marker_held_by_other(other, 5));
        assert!(!state.court_marker_held_by_other(other, 180));
        assert!(!state.court_marker_held_by_other(other, 10));
    }

    #[test]
    fn dropping_a_marker_turn_returns_the_row_to_every_block() {
        let (mut state, reservation) = state_with_window(3, 5, 9, 11);
        state
            .kernel_route
            .as_mut()
            .unwrap()
            .aux
            .insert((TABLE, marker_turn_key(11, reservation)), borsh::to_vec(&(2u8, 0u8, 180u64)).unwrap());
        let limit = vector(3, 5, 8);
        assert!(state.check_shared_winner_service_vector(5, 11, vector(1, 1, 1), limit).is_ok());
        state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, marker_turn_key(11, reservation)));
        assert_eq!(
            state.check_shared_winner_service_vector(5, 11, vector(1, 1, 1), limit),
            Err("winner service compute Mass exhausted"),
        );
    }

    #[test]
    fn shared_admission_accepts_a_free_turn_and_stops_when_the_calendar_is_full() {
        let (mut state, reservation) = state_with_window(3, 5, 9, 11);
        let demand = vector(1, 1, 1);
        let limit = vector(100, 100, 100);
        assert!(state.admit_shared_winner_service(5, 11, demand, limit, 2, 180).is_err());
        state
            .kernel_route
            .as_mut()
            .unwrap()
            .aux
            .insert((TABLE, marker_turn_key(11, reservation)), borsh::to_vec(&(2u8, 0u8, 180u64)).unwrap());
        assert!(state.admit_shared_winner_service(5, 11, demand, limit, 2, 180).is_ok());
        let second = Hash64::from_u64_word(9);
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, service_window_key(13, second)), borsh::to_vec(&(5u64, 11u64, true)).unwrap());
        route.aux.insert((TABLE, vector_key(13, second)), borsh::to_vec(&(5u64, 11u64, 3u64, 5u64, 7u64)).unwrap());
        route.aux.insert((TABLE, marker_turn_key(13, second)), borsh::to_vec(&(2u8, 1u8, 180u64)).unwrap());
        assert_eq!(state.admit_shared_winner_service(5, 11, demand, limit, 2, 180), Err("no remaining independent Court marker turn"),);
    }

    #[test]
    fn one_close_previews_every_slot_before_writing() {
        let state = PalwChainStateV2::genesis();
        let slot = vector(1, 1, 5);
        let two = [(11, slot, 2u8, 180u64), (11, slot, 2, 180)];
        assert_eq!(state.preview_shared_winner_slots(5, vector(1, 1, 5), &two), Err("winner service verification capacity exhausted"),);
        assert!(state.preview_shared_winner_slots(5, vector(1, 1, 10), &two).is_ok());
        let three = [two[0], two[1], two[0]];
        assert_eq!(state.preview_shared_winner_slots(5, vector(1, 1, 20), &three), Err("no remaining independent Court marker turn"),);
    }

    #[test]
    fn a_legacy_row_blocks_shared_admission_through_its_inclusive_hard_daa() {
        let (state, _) = state_with_window(3, 5, 9, 11);
        let demand = vector(1, 1, 1);
        let limit = vector(10, 10, 10);
        assert!(state.admit_shared_winner_service(9, 20, demand, limit, 2, 180).is_err());
        assert!(state.admit_shared_winner_service(10, 20, demand, limit, 2, 180).is_ok());
    }

    #[test]
    fn two_overlapping_smol_slots_fit_in_the_remaining_transient_room() {
        let state = PalwChainStateV2::genesis();
        // The measured refusal summed both slots (400_920) against the room left
        // after the TB1 transient peak (301_075). Distinct turns do not share a block.
        let slot = vector(92_061, 200_460, 45_785_376_306);
        let room = vector(283_962, 301_075, 137_344_553_588);
        let two = [(11u64, slot, 2u8, 180u64), (11, slot, 2, 180)];
        assert!(state.preview_shared_winner_slots(5, room, &two).is_ok());
        let summed = vector(slot.compute_mass, slot.transient_mass * 2, slot.verification_units);
        assert!(state.preview_shared_winner_slots(5, room, &[(11u64, summed, 2u8, 180u64)]).is_err());

        let (mut state, reservation) = state_with_window(3, 5, 9, 20);
        let row: WireRow = (3, 9, slot.compute_mass, slot.transient_mass, slot.verification_units);
        {
            let route = state.kernel_route.as_mut().unwrap();
            route.aux.insert((TABLE, vector_key(20, reservation)), borsh::to_vec(&row).unwrap());
            route.aux.insert((TABLE, marker_turn_key(20, reservation)), borsh::to_vec(&(2u8, 0u8, 180u64)).unwrap());
        }
        assert!(state.admit_shared_winner_service(5, 20, slot, room, 2, 180).is_ok());
        assert!(state.check_winner_service_vector(5, 20, slot, room).is_err());
    }

    #[test]
    fn live_phase_zero_assignment_admits_the_same_rate_on_phase_one() {
        use crate::palw_tb1::winner_clock::Deadlines;
        let deadline = 1_457_629u64;
        let close = 1_480u64;
        let hard = 1_456_616u64;
        let now = 1_820u64;
        let claim = Hash64::from_u64_word(7);
        let reservation = Hash64::from_u64_word(5);
        let slot = vector(92_061, 200_460, 45_785_376_306);
        let room = vector(283_962, 301_075, 137_344_553_588);
        let mut route = PalwKernelRouteStateV1::new(
            palw_kernel_route_policy_v1(Hash64::from_u64_word(1), Hash64::from_u64_word(2)),
            None,
            Default::default(),
        );
        let row: WireRow = (close, hard, slot.compute_mass, slot.transient_mass, slot.verification_units);
        let turn = (2u8, 0u8, 180u64);
        route.aux.insert((TABLE, vector_key(deadline, reservation)), borsh::to_vec(&row).unwrap());
        route.aux.insert((TABLE, marker_turn_key(deadline, reservation)), borsh::to_vec(&turn).unwrap());
        route.aux.insert((TABLE, stock_slot(deadline, reservation)), borsh::to_vec(&(Some(claim), true)).unwrap());
        route.aux.insert(
            (TABLE, [CLOCKS.as_slice(), claim.as_byte_slice()].concat()),
            borsh::to_vec(&Deadlines {
                accepted: 1_485,
                notice_until: 5_275,
                hard_until: hard,
                material_until: 1_457_618,
                liability_until: 1_457_618,
                evidence_bytes: 1,
                source_body_bytes: 1,
                max_position_tiles: 1,
            })
            .unwrap(),
        );
        route.aux.insert((TABLE, [CLAIM_SERVICE_RATE.as_slice(), claim.as_byte_slice()].concat()), borsh::to_vec(&slot).unwrap());
        route.aux.insert((TABLE, claim_turn_key(claim)), borsh::to_vec(&(deadline, reservation, turn)).unwrap());
        validate_service_vector_snapshot(&route).unwrap();
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route);
        assert_eq!(state.winner_marker_turn(now, 2, 180), Ok((2, 1, 180)));
        assert!(state.admit_shared_winner_service(now, hard, slot, room, 2, 180).is_ok());
        assert!(state.check_winner_service_vector(now, hard, slot, room).is_err());
        assert!(state.court_marker_held_by_other(Hash64::from_u64_word(9), now));
        assert!(!state.court_marker_held_by_other(Hash64::from_u64_word(9), 1_980));
        assert!(state.qf1_marker_turn_at(claim, now));
        assert!(!state.qf1_marker_turn_at(claim, 1_980));
    }

    fn vector(compute_mass: u64, transient_mass: u64, verification_units: u64) -> ServiceVector {
        ServiceVector { compute_mass, transient_mass, verification_units }
    }

    #[test]
    fn split_registration_cannot_promise_the_marker_twice_even_with_spare_mass() {
        let (state, _) = state_with_window(3, 5, 9, 11);
        let capacity = vector(100, 100, 100);
        let slot = vector(1, 1, 1);
        assert!(state.check_winner_service_vector(3, 11, slot, capacity).is_ok());
        assert!(state.check_exclusive_winner_service_vector(3, 11, slot, capacity).is_err());
        assert!(state.check_exclusive_winner_service_vector(9, 11, slot, capacity).is_err());
        assert!(state.check_exclusive_winner_service_vector(10, 11, slot, capacity).is_ok());
    }

    #[test]
    fn paid_mass_reservation_and_subsequent_tb1_window_share_the_same_headroom() {
        let (state, _) = state_with_window(3, 5, 9, 11);
        let base = vector(2, 3, 7);
        let partition = [8, 10];
        assert_eq!(state.winner_service_room_at(6, 6, base, None), Ok(base));
        assert_eq!(state.winner_service_room_at(6, 6, base, Some(partition)), Ok(vector(10, 13, 7)));
        assert_eq!(state.tb1_mass_fits_winners(9, base, partition, [7, 8]), Ok(true));
        assert_eq!(state.tb1_mass_fits_winners(9, base, partition, [8, 8]), Ok(false));
        assert_eq!(state.tb1_mass_fits_winners(9, base, partition, [7, 9]), Ok(false));
        assert_eq!(state.tb1_mass_fits_winners(10, base, partition, partition), Ok(true));
        assert!(shared_room(base, partition, [9, 0]).is_err());
        assert!(shared_room(vector(u64::MAX, 1, 1), partition, [7, 10]).is_err());
    }

    #[test]
    fn shared_turns_do_not_sum_mass_and_still_sum_verification() {
        let (mut state, first) = state_with_window(3, 5, 9, 11);
        let slot = vector(92_061, 200_460, 45_785_376_306);
        let route = state.kernel_route.as_mut().unwrap();
        let row: WireRow = (3, 9, slot.compute_mass, slot.transient_mass, slot.verification_units);
        route.aux.insert((TABLE, vector_key(11, first)), borsh::to_vec(&row).unwrap());
        route.aux.insert((TABLE, marker_turn_key(11, first)), borsh::to_vec(&(2u8, 0u8, 180u64)).unwrap());
        assert_eq!(state.winner_marker_turn(5, 2, 180), Ok((2, 1, 180)));

        let base = vector(183_962, 239_999, 137_344_553_588);
        let partition = [100_000, 260_000];
        // Both EXEC release phases occupy the same signed DAA interval. Their
        // transient peak stays subtracted. It is not removed because a Court
        // turn is free.
        let occupied = shared_room(base, partition, [0, 111_852 + 87_072]).unwrap();
        assert_eq!(occupied.transient_mass, 301_075);
        // A candidate that may land on every block still stacks onto the busiest turn.
        assert_eq!(state.check_winner_service_vector(5, 11, slot, occupied), Err("winner service transient Mass exhausted"));
        // The same rate on the free turn fits, because the two turns cannot share a block.
        assert!(state.check_shared_winner_service_vector(5, 11, slot, occupied).is_ok());
        let short = vector(occupied.compute_mass, slot.transient_mass - 1, occupied.verification_units);
        assert_eq!(state.check_shared_winner_service_vector(5, 11, slot, short), Err("winner service transient Mass exhausted"));
        // Replay stays additive across turns. Two live totals exceed a one-slot verification budget.
        let one_verification = vector(occupied.compute_mass, occupied.transient_mass, slot.verification_units);
        assert_eq!(
            state.check_shared_winner_service_vector(5, 11, slot, one_verification),
            Err("winner service verification capacity exhausted")
        );
        assert!(state.check_exclusive_winner_service_vector(5, 11, slot, occupied).is_err());
        let huge: WireRow = (3, 9, slot.compute_mass, occupied.transient_mass + 1, slot.verification_units);
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, vector_key(11, first)), borsh::to_vec(&huge).unwrap());
        let modest = vector(1, 1, 1);
        assert!(state.check_shared_winner_service_vector(5, 11, modest, occupied).is_ok());
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, vector_key(11, first)), borsh::to_vec(&row).unwrap());

        let second = Hash64::from_u64_word(9);
        let second_row: WireRow = (5, 11, slot.compute_mass, slot.transient_mass, slot.verification_units);
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, service_window_key(13, second)), borsh::to_vec(&(5u64, 11u64, true)).unwrap());
        route.aux.insert((TABLE, vector_key(13, second)), borsh::to_vec(&second_row).unwrap());
        route.aux.insert((TABLE, marker_turn_key(13, second)), borsh::to_vec(&(2u8, 1u8, 180u64)).unwrap());
        // A later TB1 reservation must leave the busiest Court turn, not the sum of both turns.
        assert_eq!(state.tb1_mass_fits_winners(5, base, partition, partition), Ok(true));
        let below_one_turn = vector(base.compute_mass, slot.transient_mass - 1, base.verification_units);
        assert_eq!(state.tb1_mass_fits_winners(5, below_one_turn, partition, partition), Ok(false));
        let verification_only = vector(base.compute_mass, base.transient_mass, 1);
        assert_eq!(state.tb1_mass_fits_winners(5, verification_only, partition, partition), Ok(true));
    }

    #[test]
    fn rejects_overlap_on_any_axis_and_counts_the_inclusive_last_daa_once() {
        let (state, _) = state_with_window(4, 7, 12, 18);
        for now in [4, 8, 12] {
            assert!(state.check_winner_service_vector(now, u64::MAX, vector(2, 3, 4), vector(5, 8, 11)).is_ok());
            for limit in [vector(4, 8, 11), vector(5, 7, 11), vector(5, 8, 10)] {
                assert!(state.check_winner_service_vector(now, u64::MAX, vector(2, 3, 4), limit).is_err());
            }
        }
        assert!(state.check_winner_service_vector(3, 16, vector(1, 1, 1), vector(10, 10, 10)).is_err());
        assert!(state.check_winner_service_vector(13, 14, vector(2, 3, 4), vector(2, 3, 4)).is_ok());
    }

    #[test]
    fn owner_version_and_rate_row_must_survive_together() {
        let (mut state, reservation) = state_with_window(4, 7, 12, 18);
        let route = state.kernel_route.as_mut().unwrap();
        validate_service_vector_snapshot(route).unwrap();
        let key = (TABLE, vector_key(18, reservation));
        let raw = route.aux.remove(&key).unwrap();
        assert!(validate_service_vector_snapshot(route).is_err());
        let owner = (TABLE, service_window_key(18, reservation));
        route.aux.insert(owner.clone(), borsh::to_vec(&(7u64, 12u64)).unwrap());
        validate_service_vector_snapshot(route).unwrap(); // historical window
        route.aux.insert(key, raw);
        assert!(validate_service_vector_snapshot(route).is_err());
        route.aux.insert(owner, borsh::to_vec(&(7u64, 12u64, false)).unwrap());
        assert!(validate_service_vector_snapshot(route).is_err());
    }

    #[test]
    fn historical_stock_reserves_service_through_its_original_bound() {
        let (mut state, slot) = state_with_window(4, 7, 12, 18);
        assert_eq!(state.registered_winner_service_rate(18, slot), Ok(Some(vector(3, 5, 7))));
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.remove(&(TABLE, vector_key(18, slot)));
        route.aux.insert((TABLE, service_window_key(18, slot)), borsh::to_vec(&(7u64, 12u64)).unwrap());
        assert_eq!(state.registered_winner_service_rate(18, slot), Ok(None));
        assert!(state.check_winner_service_vector(12, 22, vector(1, 1, 1), vector(100, 100, 100)).is_err());
        assert!(state.check_winner_service_vector(13, 22, vector(1, 1, 1), vector(1, 1, 1)).is_ok());

        let route = state.kernel_route.as_mut().unwrap();
        route.aux.remove(&(TABLE, service_window_key(18, slot)));
        route.aux.insert((TABLE, stock_slot(18, slot)), borsh::to_vec(&Option::<Hash64>::None).unwrap());
        assert_eq!(state.registered_winner_service_rate(18, slot), Ok(None));
        assert!(state.check_winner_service_vector(18, 22, vector(1, 1, 1), vector(100, 100, 100)).is_err());
        assert!(state.check_winner_service_vector(19, 22, vector(1, 1, 1), vector(1, 1, 1)).is_ok());
    }

    #[test]
    fn assigned_service_keeps_its_rate_while_a_timely_duty_is_outstanding() {
        let (mut state, reservation) = state_with_window(4, 7, 12, 18);
        let claim = Hash64::from_u64_word(7);
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.remove(&(TABLE, service_window_key(18, reservation)));
        route.aux.insert((TABLE, stock_slot(18, reservation)), borsh::to_vec(&(Some(claim), true)).unwrap());
        let clocks = Deadlines {
            accepted: 5,
            notice_until: 6,
            hard_until: 9,
            material_until: 12,
            liability_until: 16,
            evidence_bytes: 1,
            source_body_bytes: 1,
            max_position_tiles: 1,
        };
        route.aux.insert((TABLE, [CLOCKS.as_slice(), claim.as_byte_slice()].concat()), borsh::to_vec(&clocks).unwrap());
        assert!(validate_service_vector_snapshot(route).is_err()); // still quotes pre-transfer hard 12
        let vector_row: WireRow = (4, 9, 3, 5, 7);
        route.aux.insert((TABLE, vector_key(18, reservation)), borsh::to_vec(&vector_row).unwrap());
        assert!(validate_service_vector_snapshot(route).is_err());
        let rate_key = [CLAIM_SERVICE_RATE.as_slice(), claim.as_byte_slice()].concat();
        route.aux.insert((TABLE, rate_key), borsh::to_vec(&vector(3, 5, 7)).unwrap());
        let pending = (TABLE, [b"G14MPND1".as_slice(), claim.as_byte_slice()].concat());
        route.aux.insert(pending.clone(), borsh::to_vec(&1u64).unwrap());
        validate_service_vector_snapshot(route).unwrap();
        assert!(state.check_winner_service_vector(19, 20, vector(1, 1, 1), vector(1, 1, 1)).is_err());
        state.kernel_route.as_mut().unwrap().aux.insert(pending, borsh::to_vec(&0u64).unwrap());
        assert!(state.check_winner_service_vector(19, 20, vector(1, 1, 1), vector(1, 1, 1)).is_ok());
    }
}
