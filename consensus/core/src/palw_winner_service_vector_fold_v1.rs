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
use crate::palw_tb1::{winner_capacity::ServiceVector, winner_clock::Deadlines};

pub(in crate::palw_state_v2) const WINNER_SERVICE_VECTOR: &[u8; 8] = b"G14SVEC1";
pub(in crate::palw_state_v2) const WINNER_MARKER_TURN: &[u8; 8] = b"G14TRSV5";
pub(in crate::palw_state_v2) const CLAIM_MARKER_TURN: &[u8; 8] = b"G14TRCL5";

/// One repeating marker turn in the DAA calendar. DAA identifies the turn;
/// actual delivery still requires a selected block in that turn.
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

fn read_marker_turn(raw: &[u8]) -> Result<MarkerTurn, &'static str> {
    let (period, phase, width) = borsh::from_slice(raw).map_err(|_| "invalid Court marker turn")?;
    if !(2..=16).contains(&period) || phase >= period || width == 0 { return Err("invalid Court marker period, phase or width"); }
    Ok((period, phase, width))
}

fn available_marker_phase(period: u8, width: u64, turns: impl IntoIterator<Item = Option<MarkerTurn>>) -> Result<MarkerTurn, &'static str> {
    if !(2..=16).contains(&period) || width == 0 { return Err("invalid Court marker period or width"); }
    let mut used = 0u16;
    for turn in turns {
        let (other_period, phase, other_width) = turn.ok_or("legacy winner still has an exclusive Court marker")?;
        if other_period != period || other_width != width || phase >= period { return Err("incompatible Court marker calendars"); }
        let bit = 1u16 << phase;
        if used & bit != 0 { return Err("Court marker phase reserved twice"); }
        used |= bit;
    }
    (0..period).find(|phase| used & (1u16 << *phase) == 0).map(|phase| (period, phase, width))
        .ok_or("no remaining independent Court marker turn")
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
    let mut marker_intervals = std::collections::BTreeMap::<MarkerTurn, Vec<(u64, u64)>>::new();
    for (key, raw) in rows(route, WINNER_MARKER_TURN) {
        let (deadline, reservation) = identity(key)?;
        let turn = read_marker_turn(raw)?;
        let vector = route.aux.get(&(TABLE, vector_key(deadline, reservation))).ok_or("marker turn missing service vector")?;
        let (close, hard, _, _, _) = read_row(vector, deadline)?;
        marker_intervals.entry(turn).or_default().push((close, hard));
        if let Some(claim) = checked_owner(route, deadline, reservation, close, hard)?
            && route.aux_row(TABLE, &claim_turn_key(claim)) != Some((deadline, reservation, turn))
        {
            return Err("winner marker turn differs from its assigned Claim");
        }
    }
    for intervals in marker_intervals.values_mut() {
        intervals.sort_unstable();
        if intervals.windows(2).any(|pair| pair[0].1 >= pair[1].0) {
            return Err("overlapping Court reservations share a marker turn");
        }
    }
    for (key, raw) in rows(route, CLAIM_MARKER_TURN) {
        let claim = Hash64::from_bytes(key[8..].try_into().map_err(|_| "invalid Claim marker turn key")?);
        let (deadline, reservation, turn): (u64, Hash64, MarkerTurn) =
            borsh::from_slice(raw).map_err(|_| "invalid Claim marker turn value")?;
        let vector = route.aux.get(&(TABLE, vector_key(deadline, reservation))).ok_or("Claim marker turn missing service vector")?;
        let (close, hard, _, _, _) = read_row(vector, deadline)?;
        if checked_owner(route, deadline, reservation, close, hard)? != Some(claim)
            || route.aux_row(TABLE, &marker_turn_key(deadline, reservation)) != Some(turn)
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

    pub fn winner_service_room_at(&self, blue: u64, daa: u64, cap: ServiceVector, shared: Option<[u64; 2]>)
        -> Result<ServiceVector, &'static str> {
        let Some(partition) = shared else { return Ok(cap); };
        let used = crate::palw_tb1::stage_capacity::future_mass_peak(self, blue, daa, None)
            .map_err(|_| "invalid selected TB1 calendar")?;
        shared_room(cap, partition, used)
    }

    pub(crate) fn tb1_mass_fits_winners(&self, daa: u64, cap: ServiceVector, partition: [u64; 2], used: [u64; 2])
        -> Result<bool, &'static str> {
        let room = shared_room(cap, partition, used)?;
        // Untimed history keeps the dedicated Court baseline. A new covered
        // reservation cannot coexist with unquantified historical service.
        let Some(route) = &self.kernel_route else { return Ok(true); };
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
        &self, now: u64, last_hard: u64, demand: ServiceVector, limit: ServiceVector, period: u8, width: u64,
    ) -> Result<(), &'static str> {
        self.admit_shared_winner_service_at(now, last_hard, demand, limit, period, width, None, 0, &[]).map(|_| ())
    }

    fn admit_shared_winner_service_at(
        &self, now: u64, last_hard: u64, demand: ServiceVector, limit: ServiceVector, period: u8, width: u64,
        installing: Option<&[u8]>, extra_verification: u64, extra_turns: &[MarkerTurn],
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
        self.winner_marker_turn_with(now, period, width, extra_turns)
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
    pub fn winner_marker_turn(
        &self, now: u64, period: u8, width: u64,
    ) -> Result<MarkerTurn, &'static str> {
        self.winner_marker_turn_with(now, period, width, &[])
    }

    /// Earlier slots in one EXEC close count before any of them is written.
    /// Their Mass stays on separate turns. Their verification units add.
    pub fn preview_shared_winner_slots(
        &self, now: u64, limit: ServiceVector, slots: &[(u64, ServiceVector, u8, u64)],
    ) -> Result<(), &'static str> {
        let mut extra_verification = 0u64;
        let mut taken = Vec::new();
        for &(last_hard, demand, period, width) in slots {
            let turn = self.admit_shared_winner_service_at(
                now, last_hard, demand, limit, period, width, None, extra_verification, &taken,
            )?;
            taken.push(turn);
            extra_verification = extra_verification.checked_add(demand.verification_units)
                .ok_or("winner service verification capacity exhausted")?;
        }
        Ok(())
    }

    fn winner_marker_turn_with(
        &self, now: u64, period: u8, width: u64, extra: &[MarkerTurn],
    ) -> Result<MarkerTurn, &'static str> {
        let Some(route) = &self.kernel_route else {
            return available_marker_phase(period, width, extra.iter().copied().map(Some));
        };
        let mut occupied = [None; 16];
        let mut count = 0;
        for (key, raw) in rows(route, WINNER_SERVICE_VECTOR) {
            let (deadline, reservation) = identity(key)?;
            let (close, hard, _, _, _) = read_row(raw, deadline)?;
            let owner = checked_owner(route, deadline, reservation, close, hard)?;
            if now > hard && owner.is_none_or(|claim| !self.qf1_unresolved_post_final_duty(claim)) { continue; }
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
        available_marker_phase(period, width, occupied.into_iter().take(count))
    }

    /// Whether this candidate DAA belongs to the Claim's reserved marker turn.
    pub fn qf1_marker_turn_at(&self, claim: Hash64, daa: u64) -> bool {
        let Some(route) = &self.kernel_route else { return true };
        let Some(raw) = route.aux.get(&(TABLE, claim_turn_key(claim))) else { return true };
        borsh::from_slice::<(u64, Hash64, MarkerTurn)>(raw).is_ok_and(|(_, _, turn)| turn_covers(turn, daa))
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
        &self, now: u64, last_hard: u64, demand: ServiceVector, limit: ServiceVector,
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
        if now > last_hard || demand.compute_mass == 0 || demand.transient_mass == 0 || demand.verification_units == 0 {
            return Err("empty winner service vector or interval");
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

    /// Mass that can share the candidate's block, plus every live verification total.
    /// Another shared turn is a different block. An unphased candidate can meet the busiest turn.
    fn service_occupancy(
        &self, route: &PalwKernelRouteStateV1, now: u64, demand: ServiceVector, candidate_phased: bool,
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
    shared_marker_calendar: Option<(u8, u64)>,
) -> Result<(), PalwStateV2Error> {
    let limit = builder.state.winner_service_room_at(point.blue_score, point.daa_score, limit, builder.extras.winner_tb1_mass_partition).map_err(refused)?;
    let window = service_window_key(deadline, reservation);
    // Split filing makes witness carriage available. It does not by itself
    // exclusive-lock the Court. Only a close without a shared marker calendar
    // keeps the legacy overlap refusal.
    let marker_turn = if let Some((period, width)) = shared_marker_calendar {
        Some(builder.state.admit_shared_winner_service_at(
            point.daa_score, last_hard, demand, limit, period, width, Some(&window), 0, &[],
        ).map_err(refused)?)
    } else {
        let legacy_exclusive = builder.extras.winner_exclusive_marker;
        builder.state.check_service_vector_at_close(
            point.daa_score, last_hard, demand, limit, Some(&window), legacy_exclusive, false,
        ).map_err(refused)?;
        None
    };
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
    let row: WireRow = (point.daa_score, last_hard, demand.compute_mass, demand.transient_mass, demand.verification_units);
    builder.write_kernel_row_encoded_v1(TABLE, &window, Some(&(first, last, true)))?;
    if let Some(turn) = marker_turn {
        builder.write_kernel_row_encoded_v1(TABLE, &marker_turn_key(deadline, reservation), Some(&turn))?;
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
                let turn = read_marker_turn(raw).map_err(refused)?;
                builder.write_kernel_row_encoded_v1(TABLE, &claim_turn_key(claim), Some(&(deadline, reservation, turn)))?;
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
    fn shared_marker_turns_are_deterministic_and_keep_legacy_exclusivity() {
        assert_eq!(available_marker_phase(2, 3, []), Ok((2, 0, 3)));
        assert_eq!(available_marker_phase(2, 3, [Some((2, 0, 3))]), Ok((2, 1, 3)));
        assert_eq!(available_marker_phase(2, 3, [Some((2, 1, 3))]), Ok((2, 0, 3)));
        assert!(available_marker_phase(2, 3, [None]).is_err());
        assert!(available_marker_phase(2, 3, [Some((2, 0, 3)), Some((2, 1, 3))]).is_err());
        assert!(available_marker_phase(2, 3, [Some((2, 0, 3)), Some((2, 0, 3))]).is_err());
        assert!(available_marker_phase(2, 3, [Some((3, 0, 3))]).is_err());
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
        state.kernel_route.as_mut().unwrap().aux.insert(
            (TABLE, marker_turn_key(11, reservation)),
            borsh::to_vec(&(2u8, 0u8, 180u64)).unwrap(),
        );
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
        state.kernel_route.as_mut().unwrap().aux.insert(
            (TABLE, marker_turn_key(11, reservation)),
            borsh::to_vec(&(2u8, 0u8, 180u64)).unwrap(),
        );
        assert!(state.admit_shared_winner_service(5, 11, demand, limit, 2, 180).is_ok());
        let second = Hash64::from_u64_word(9);
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, service_window_key(13, second)), borsh::to_vec(&(5u64, 11u64, true)).unwrap());
        route.aux.insert((TABLE, vector_key(13, second)), borsh::to_vec(&(5u64, 11u64, 3u64, 5u64, 7u64)).unwrap());
        route.aux.insert((TABLE, marker_turn_key(13, second)), borsh::to_vec(&(2u8, 1u8, 180u64)).unwrap());
        assert_eq!(
            state.admit_shared_winner_service(5, 11, demand, limit, 2, 180),
            Err("no remaining independent Court marker turn"),
        );
    }

    #[test]
    fn one_close_previews_every_slot_before_writing() {
        let state = PalwChainStateV2::genesis();
        let slot = vector(1, 1, 5);
        let two = [(11, slot, 2u8, 180u64), (11, slot, 2, 180)];
        assert_eq!(
            state.preview_shared_winner_slots(5, vector(1, 1, 5), &two),
            Err("winner service verification capacity exhausted"),
        );
        assert!(state.preview_shared_winner_slots(5, vector(1, 1, 10), &two).is_ok());
        let three = [two[0], two[1], two[0]];
        assert_eq!(
            state.preview_shared_winner_slots(5, vector(1, 1, 20), &three),
            Err("no remaining independent Court marker turn"),
        );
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
        route.aux.insert((TABLE, [CLOCKS.as_slice(), claim.as_byte_slice()].concat()), borsh::to_vec(&Deadlines {
            accepted: 1_485,
            notice_until: 5_275,
            hard_until: hard,
            material_until: 1_457_618,
            liability_until: 1_457_618,
            evidence_bytes: 1,
            source_body_bytes: 1,
            max_position_tiles: 1,
        }).unwrap());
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
        assert_eq!(
            state.check_winner_service_vector(5, 11, slot, occupied),
            Err("winner service transient Mass exhausted")
        );
        // The same rate on the free turn fits, because the two turns cannot share a block.
        assert!(state.check_shared_winner_service_vector(5, 11, slot, occupied).is_ok());
        let short = vector(occupied.compute_mass, slot.transient_mass - 1, occupied.verification_units);
        assert_eq!(
            state.check_shared_winner_service_vector(5, 11, slot, short),
            Err("winner service transient Mass exhausted")
        );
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
