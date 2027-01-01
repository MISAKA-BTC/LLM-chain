//! Cross-index checks for cold checkpoints and typed pruning carriages.
use super::{
    CURSOR, ConsumedCredit, CreditHold, FrozenInventory, HELD, INVENTORY, LOCK, ROUND_FREEZE, RoundPublication, ScheduleFreeze, SchedulePolicy, TABLE, USED, VOID,
};
use crate::{
    Hash64,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_state_v2::moe3_award::row,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Error, ErrorKind},
};

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidData, "inconsistent EXEC credit snapshot")
}

fn required<T: borsh::BorshDeserialize>(
    route: &PalwKernelRouteStateV1,
    key: Vec<u8>,
) -> io::Result<T> {
    borsh::from_slice(route.aux.get(&(TABLE, key)).ok_or_else(invalid)?)
}

fn rows<'a>(
    route: &'a PalwKernelRouteStateV1,
    prefix: &'a [u8],
) -> impl Iterator<Item = (&'a [u8], &'a [u8])> {
    route
        .aux
        .range((TABLE, prefix.to_vec())..)
        .take_while(move |((table, key), _)| *table == TABLE && key.starts_with(prefix))
        .map(move |((_, key), raw)| (&key[prefix.len()..], raw.as_slice()))
}

fn id(raw: &[u8]) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(raw.try_into().map_err(|_| invalid())?))
}

pub(super) fn decode_seal(raw: &[u8]) -> io::Result<(Hash64, ScheduleFreeze, RoundPublication)> {
    let mut bytes = raw;
    let (block, freeze) = <(Hash64, ScheduleFreeze) as borsh::BorshDeserialize>::deserialize(&mut bytes)?;
    match bytes {
        [] => Ok((block, freeze, RoundPublication::Legacy)),
        [1] => Ok((block, freeze, RoundPublication::CreditSetOnly)),
        [2] => Ok((block, freeze, RoundPublication::Pending)),
        [4, root @ ..] => Ok((block, freeze, RoundPublication::InventoryPending(id(root)?))),
        [5, opening @ ..] => {
            let (seed, root, round_ref, freeze_id, slots_root) = borsh::from_slice(opening)?;
            Ok((block, freeze, RoundPublication::InventoryPublished(seed, root, round_ref, freeze_id, slots_root)))
        }
        [3, opening @ ..] => {
            let (seed, root) = borsh::from_slice(opening)?;
            Ok((block, freeze, RoundPublication::Published(seed, root)))
        }
        _ => Err(invalid()),
    }
}

fn validate_hold(
    route: &PalwKernelRouteStateV1,
    work: Hash64,
    hold: &CreditHold,
) -> io::Result<()> {
    let freeze = &hold.freeze;
    let seal_key = [ROUND_FREEZE, &freeze.generation.to_be_bytes(), &freeze.round.to_be_bytes()].concat();
    let sealed = decode_seal(route.aux.get(&(TABLE, seal_key)).ok_or_else(invalid)?)?;
    let lock_key = [LOCK, work.as_byte_slice(), freeze.reservation.as_byte_slice()].concat();
    let raw = route.aux.get(&(TABLE, lock_key)).ok_or_else(invalid)?;
    let lock = if raw.len() == 64 {
        borsh::from_slice::<Hash64>(raw)?
    } else {
        let (block, generation, round, purpose): super::FreezeLock = borsh::from_slice(raw)?;
        if (generation, round, purpose) != (freeze.generation, freeze.round, hold.purpose) {
            return Err(invalid());
        }
        block
    };
    if lock != hold.freeze_block || sealed.0 != hold.freeze_block || sealed.1 != *freeze {
        return Err(invalid());
    }
    Ok(())
}

/// The original journal runs in forward order even for undo. Each accepted
/// spend removes its own hold and writes its cursor before the next carrier.
/// Do not confuse a merged carrier's identity with the accepting block.
pub(super) fn check_debits(block: Hash64, entries: &[crate::palw_state_v2::PalwDeltaEntryV2]) -> io::Result<()> {
    use crate::palw_state_v2::PalwDeltaEntryV2::KernelRouteRow;
    let mut previous: Option<&crate::palw_state_v2::PalwDeltaEntryV2> = None;
    let mut pending = None;
    let mut last: Option<&[u8]> = None;
    for e in entries {
        let KernelRouteRow { table: TABLE, key, old, new } = e else { continue };
        if let Some(work) = key.strip_prefix(USED) {
            let Some(KernelRouteRow { table: TABLE, key: held, old: Some(before), new: None }) = previous else {
                return Err(invalid());
            };
            let credit: ConsumedCredit = borsh::from_slice(new.as_deref().ok_or_else(invalid)?)?;
            if old.is_some() || pending.is_some() || held.strip_prefix(HELD) != Some(work)
                || credit.accepting != block || credit.spend.work.as_byte_slice() != work
                || credit.reservation != borsh::from_slice::<CreditHold>(before)?
                || credit.reservation.purpose != credit.spend.purpose
                || !(credit.reservation.freeze.first_slot..credit.reservation.freeze.end_slot_exclusive).contains(&credit.spend.slot)
            {
                return Err(invalid());
            }
            pending = Some((credit.carrier, credit.spend.slot));
        } else if key == CURSOR {
            let bytes = new.as_deref().ok_or_else(invalid)?;
            let (slot, clock) = super::decode_carrier_cursor(bytes)?;
            if last.is_some_and(|expected| old.as_deref() != Some(expected))
                || old.as_deref().map(super::decode_carrier_cursor).transpose()?.is_some_and(|(prior, _)| prior >= slot)
            {
                return Err(invalid());
            }
            match (clock, pending.take()) {
                (Some(c), Some((carrier, used))) if !c.control && (c.block, slot) == (carrier, used) => {}
                (Some(c), None) if c.control && c.block == block => {}
                // Legacy u64 cursors do not attest a carrier identity.
                (None, Some((_, used))) if used == slot => {}
                (None, None) => {}
                _ => return Err(invalid()),
            }
            last = Some(bytes);
        } else if pending.is_some() {
            return Err(invalid());
        }
        previous = Some(e);
    }
    if pending.is_some() { return Err(invalid()); }
    Ok(())
}

fn check_acceptance_ring(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    use super::history::{NEXT, PLAN, POINT, SLOT, ScheduleAcceptance, is_retained_payload};
    for (suffix, raw) in rows(route, PLAN) {
        let anchor = id(suffix)?;
        let (score, payload) = super::history::plan_record(raw)?;
        if let Some(view) = borsh::from_slice::<Option<ScheduleAcceptance>>(payload)? {
            let mut positions = BTreeSet::new();
            let mut transactions = BTreeSet::new();
            if view.rows.len() as u64 > view.entries || view.rows.iter().any(|(source, index, tx, payload)|
                *index == 0 || !positions.insert((*source, *index)) || !transactions.insert(*tx) || !payload.starts_with(b"TB1SPL01")
            ) { return Err(invalid()); }
            // Modern captures split a single native acceptance at the anchor.
            // The rolling half can rotate out or exceed its own byte allowance.
            if score.is_some()
                && let Some(other) = route.aux.get(&(TABLE, super::key(POINT, anchor)))
                && let Some(other) = borsh::from_slice::<Option<ScheduleAcceptance>>(other)?
                && (view.entries != other.entries || other.rows.len() as u64 > view.entries - view.rows.len() as u64
                    || other.rows.iter().any(|(source, index, tx, payload)| positions.contains(&(*source, *index))
                        || transactions.contains(tx) || payload.starts_with(b"TB1SPL01")))
            {
                return Err(invalid());
            }
        }
    }
    let mut blocks = BTreeSet::new();
    for (index, (suffix, raw)) in rows(route, SLOT).enumerate() {
        let slot = u32::from_be_bytes(suffix.try_into().map_err(|_| invalid())?);
        if slot as usize != index || !blocks.insert(borsh::from_slice::<Hash64>(raw)?) {
            return Err(invalid());
        }
    }
    let mut cursors = rows(route, NEXT);
    match cursors.next() {
        None if blocks.is_empty() => {}
        Some(([], bytes)) if !blocks.is_empty() && borsh::from_slice::<u32>(bytes)? as usize <= blocks.len() => {}
        _ => return Err(invalid()),
    }
    if cursors.next().is_some() { return Err(invalid()); }
    for (suffix, raw) in rows(route, POINT) {
        if !blocks.remove(&id(suffix)?) { return Err(invalid()); }
        let Some(view) = borsh::from_slice::<Option<ScheduleAcceptance>>(raw)? else { continue };
        let mut positions = BTreeSet::new();
        let mut transactions = BTreeSet::new();
        if view.rows.len() as u64 > view.entries || view.rows.iter().any(|(source, index, tx, payload)|
            *index == 0 || !positions.insert((*source, *index)) || !transactions.insert(*tx) || !is_retained_payload(payload)
        ) { return Err(invalid()); }
    }
    if !blocks.is_empty() { return Err(invalid()); }
    Ok(())
}

struct MarketCheckpoints {
    policy: Option<SchedulePolicy>,
    certificates: BTreeMap<(u64, u64), (Hash64, Hash64)>,
}

// A first child can only use a funded seal from the most recent retained
// acceptance. This index exists even while importing a route without its
// outer point. An older unscored plan never supplies reusable enrollment.
fn scored_tip(route: &PalwKernelRouteStateV1, policy: &SchedulePolicy) -> io::Result<Option<Hash64>> {
    use super::history::{NEXT, PLAN, POINT, SLOT, plan_record};
    let Some(raw) = route.aux.get(&(TABLE, super::key(PLAN, policy.plan_anchor))) else { return Ok(None) };
    if plan_record(raw)?.0.is_none() { return Ok(None); }
    let Some(next) = route.aux.get(&(TABLE, NEXT.to_vec())) else { return Ok(None) };
    let next = borsh::from_slice::<u32>(next)?;
    if next >= policy.history_blocks { return Err(invalid()); }
    let prior = next.checked_sub(1).unwrap_or(policy.history_blocks - 1);
    let Some(row) = route.aux.get(&(TABLE, [SLOT, &prior.to_be_bytes()].concat())) else { return Ok(None) };
    let block = id(row)?;
    Ok(route.aux.contains_key(&(TABLE, super::key(POINT, block))).then_some(block))
}

impl super::PalwChainStateV2 {
    pub(crate) fn has_enrolled_opening(
        &self, policy: &SchedulePolicy, block: Hash64, coords: (u64, u64), intent: Hash64,
    ) -> io::Result<bool> {
        let Some((at, freeze)) = self.pending_schedule_freeze(coords.0, coords.1)? else { return Ok(false) };
        if at != block || !super::matches_carrier_policy(&freeze, policy) { return Ok(false); }
        let Some(inventory) = self.frozen_exec_inventory(&freeze, block)? else { return Ok(false) };
        Ok(!inventory.credits.is_empty() && super::control::ReserveOpening::new(freeze, inventory.credits).commitment()? == intent)
    }

    pub(crate) fn schedule_enrollment_tip(&self, policy: &SchedulePolicy) -> io::Result<Option<Hash64>> {
        let Some(contract) = self.gc2_minimal_contract()? else { return Ok(None) };
        if !contract.is_t13_market_1() || contract.schedule != *policy { return Ok(None); }
        let Some(point) = self.last_point().filter(|p| p.daa_score >= policy.activation_daa) else { return Ok(None) };
        Ok(scored_tip(self.kernel_route.as_ref().ok_or_else(invalid)?, policy)?.filter(|&tip| tip == point.block))
    }
}

fn check_schedule_checkpoints(route: &PalwKernelRouteStateV1) -> io::Result<MarketCheckpoints> {
    let market = crate::palw_state_v2::gc2_protocol_profile::read_minimal_contract(route)?
        .filter(|m| m.is_t13_market_1()).map(|m| m.schedule);
    check_checkpoint_origins(route, market)
}

fn check_checkpoint_origins(route: &PalwKernelRouteStateV1, market: Option<SchedulePolicy>) -> io::Result<MarketCheckpoints> {
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::checkpoint::{CUT, Cut, PUBLICATION, Publication};
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePlanBody;

    struct Origin {
        cut: Option<Cut>,
        intent: Hash64,
        network: Hash64,
        carrier_network: [u8; 32],
        policy_generation: u64,
        roster: Hash64,
        enrolled: u8,
        enrollment: crate::pq_accounts::auth_limits::rechecks::ScheduleEnrollment,
    }

    let mut certificates = BTreeMap::new();
    let mut origins = BTreeMap::<Hash64, BTreeMap<(u64, u64), Origin>>::new();
    let mut frozen = BTreeSet::new();
    for (suffix, raw) in rows(route, CUT) {
        let cut: Cut = borsh::from_slice(raw)?;
        let key = [ROUND_FREEZE, &cut.generation.to_be_bytes(), &cut.round.to_be_bytes()].concat();
        let (at, freeze, phase) = decode_seal(route.aux.get(&(TABLE, key)).ok_or_else(invalid)?)?;
        if !frozen.insert((cut.generation, cut.round))
            || (freeze.generation, freeze.round) != (cut.generation, cut.round)
            || matches!(&phase, RoundPublication::InventoryPublished(_, _, round, id, _) if *round != cut.round_ref || *id != cut.freeze_id)
            || cut.round_ref != id(suffix)? || at != cut.freeze || !matches!(phase, RoundPublication::InventoryPending(_) | RoundPublication::InventoryPublished(..))
            || !matches!(cut.dealers, 7 | 11 | 13 | 14 | 15) || cut.deadline > cut.freeze_blue
            || cut.freeze_id != freeze.tb1_freeze_id(cut.round_ref, &cut.qual, at)
            || !route.aux.contains_key(&(TABLE, [super::history::PLAN, cut.anchor.as_byte_slice()].concat()))
            || cut.freeze_slot >= freeze.first_slot || cut.evidence_end == 0 { return Err(invalid()); }
        if let Some(policy) = market.filter(|p| p.purpose_domain == freeze.purpose_domain) {
            let earliest = cut.freeze_slot.checked_mul(crate::palw_unified_carrier_and_eligibility_v1::UAI1_CARRIER_SLOT_MS_V1)
                .ok_or_else(invalid)?;
            if cut.anchor != policy.plan_anchor || !super::matches_carrier_policy(&freeze, &policy)
                || !crate::palw_state_v2::qf1_terminal_court::position::from_route(route,&policy)?.market_freeze_fits(cut.freeze_slot, earliest, freeze.first_slot)
            {
                return Err(invalid());
            }
        }
        let inventory: FrozenInventory = required(route, super::inventory_key(cut.generation, cut.round))?;
        let origin = Origin {
            cut: Some(cut),
            network: freeze.network,
            carrier_network: freeze.carrier_network,
            policy_generation: freeze.policy_generation,
            roster: freeze.roster,
            intent: super::control::ReserveOpening::new(freeze, inventory.credits).commitment()?,
            enrolled: 0,
            enrollment: Default::default(),
        };
        origins.entry(cut.anchor).or_default().insert((cut.generation, cut.round), origin);
    }
    // The freeze transition checked the complete enrolled plan before
    // writing any holds. A cold parent must establish the same fact even
    // when its first child has not yet produced a qualification checkpoint.
    if let Some(policy) = market && let Some(tip) = scored_tip(route, &policy)? {
        for (_, raw) in rows(route, ROUND_FREEZE) {
            let (at, freeze, phase) = decode_seal(raw)?;
            let coords = (freeze.generation, freeze.round);
            if at != tip || !matches!(phase, RoundPublication::InventoryPending(_))
                || !super::matches_carrier_policy(&freeze, &policy) || frozen.contains(&coords) {
                continue;
            }
            let inventory: FrozenInventory = required(route, super::inventory_key(coords.0, coords.1))?;
            let wanted = origins.entry(policy.plan_anchor).or_default();
            if wanted.len() >= policy.max_plan_entries as usize { return Err(invalid()); }
            wanted.insert(coords, Origin {
                cut: None,
                network: freeze.network,
                carrier_network: freeze.carrier_network,
                policy_generation: freeze.policy_generation,
                roster: freeze.roster,
                intent: super::control::ReserveOpening::new(freeze, inventory.credits).commitment()?,
                enrolled: 0,
                enrollment: Default::default(),
            });
        }
    }
    drop(frozen);
    for (anchor, mut wanted) in origins {
        let raw = route.aux.get(&(TABLE, [super::history::PLAN, anchor.as_byte_slice()].concat())).ok_or_else(invalid)?;
        let (anchor_blue, payload) = super::history::plan_record(raw)?;
        let projection = borsh::from_slice::<Option<super::history::ScheduleAcceptance>>(payload)?.ok_or_else(invalid)?;
        let mut plans = BTreeMap::new();
        // The RoundRef binds the whole plan body. Funding retransmissions
        // have the same identity even with distinct enrollment signatures.
        for (_, _, _, payload) in projection.rows {
            let (body, votes) = SchedulePlanBody::decode_funded(&payload)?;
            let (round, timing) = body.checked_opening(anchor_blue)?;
            let round_ref = round.round_ref();
            // Check the whole anchor, including rows after the fourth enrollment.
            if plans.insert((round.generation, round.round), round_ref).is_some_and(|prior| prior != round_ref) {
                return Err(invalid());
            }
            let Some(Origin { cut, intent, network, carrier_network, policy_generation, roster, enrolled, enrollment }) =
                wanted.get_mut(&(round.generation, round.round)) else { continue };
            if body.network != *network || body.carrier_network != *carrier_network || body.policy_generation != *policy_generation
                || body.reservation_intent != *intent || body.roster != *roster
                || cut.as_ref().is_some_and(|cut| round_ref != cut.round_ref || body.assignment != cut.assignment
                    || body.limits != cut.limits || timing.ready_through != cut.deadline || timing.release_from != cut.release_from
                    || timing.deadline_exclusive != cut.release_end || body.evidence_until_exclusive_daa != cut.evidence_end) {
                return Err(invalid());
            }
            use crate::{palw_tb1::{bootstrap::Tb1BootstrapPlan,common_keys::CommonDutyKeyBinding,qualification::Tb1Roster},
                palw_state_v2::qf1_terminal_court::common_keys_row};
            let mut keys = Vec::with_capacity(4);
            for seat in 0..4 {
                let binding: CommonDutyKeyBinding = required(route,common_keys_row(body.assignment,seat as u8))?;
                if binding.seat as usize != seat || binding.assignment != body.assignment || binding.network != body.network { return Err(invalid()); }
                let key = libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(binding.signing_key);
                if *enrolled & (1 << seat) == 0 && enrollment.read(|| body.has_enrollment(seat, &key, votes))? {
                    *enrolled |= 1 << seat;
                }
                keys.push(key);
            }
            let coordinates = Tb1BootstrapPlan::coordinates();
            if (Tb1Roster { coordinates: &coordinates, holder_keys: &keys, f: 1 }).root().map_err(|_| invalid())? != roster.as_bytes() {
                return Err(invalid());
            }
            if *enrolled == 15 { wanted.remove(&(round.generation, round.round)); }
        }
        if !wanted.is_empty() { return Err(invalid()); }
    }
    for (suffix, raw) in rows(route, PUBLICATION) {
        let p: Publication = borsh::from_slice(raw)?;
        let cut: Cut = required(route, [CUT, p.round_ref.as_byte_slice()].concat())?;
        let (g,r) = (p.generation, p.round);
        if suffix != [g.to_be_bytes(),r.to_be_bytes()].concat() { return Err(invalid()); }
        let key = [ROUND_FREEZE, &g.to_be_bytes(), &r.to_be_bytes()].concat();
        let (_, freeze, phase) = decode_seal(route.aux.get(&(TABLE, key)).ok_or_else(invalid)?)?;
        if let RoundPublication::InventoryPublished(seed, ..) = phase
            && seed != p.seed { return Err(invalid()); }
        // Only a matching versioned contract can strengthen the historical
        // universal lower bound. A legacy row keeps its original lead at use.
        let current = market.filter(|p| p.purpose_domain == freeze.purpose_domain);
        let timing = p.verify_opening(route, &freeze, &cut, current.map_or(0, |p| p.publication_lead_slots))?;
        if let Some(policy) = current {
            if !crate::palw_state_v2::qf1_terminal_court::position::from_route(route,&policy)?.market_publication_fits(timing, freeze.first_slot) {
                return Err(invalid());
            }
            certificates.insert((g, r), (p.block, p.marker));
        }
    }
    Ok(MarketCheckpoints { policy: market, certificates })
}

// A cancelled hold and an unused assignment both keep the complete frozen
// calendar occupied. Recheck overlap even for unpublished or empty rounds.
fn retain_market_slots(policy: &SchedulePolicy, inventory: &FrozenInventory, occupied: &mut BTreeSet<u64>) -> io::Result<()> {
    if !policy.market_inventory_fits(inventory.credits.len(), &inventory.eligible_slots)
        || inventory.eligible_slots.iter().any(|&slot| !occupied.insert(slot))
    {
        return Err(invalid());
    }
    Ok(())
}

pub(crate) fn check_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    check_acceptance_ring(route)?;
    let MarketCheckpoints { policy: market, certificates } = check_schedule_checkpoints(route)?;
    // Missing issuance rows are valid for awards predating the profile. Every
    // present issuance must have its own work pointer and paid award.
    for (work, _) in rows(route, b"MOE3e") {
        route.check_issued_exec_credit_maturity(id(work)?).map_err(|_| invalid())?;
    }

    let mut cursor = None;
    for (suffix, raw) in rows(route, CURSOR) {
        if !suffix.is_empty() {
            return Err(invalid());
        }
        cursor = Some(super::decode_carrier_cursor(raw)?.0);
    }
    // Released holds leave their lock and round freeze in history.
    let mut locks = BTreeSet::new();
    let mut freezes = BTreeSet::new();
    let mut rounds = BTreeMap::new();
    for (coords, raw) in rows(route, ROUND_FREEZE) {
        let (block, freeze, typed) = decode_seal(raw)?;
        if coords
            != [freeze.generation.to_be_bytes(), freeze.round.to_be_bytes()]
                .concat()
                .as_slice()
            || freeze.network.as_bytes() != route.header.policy.network_domain
            || freeze.first_slot >= freeze.end_slot_exclusive
            || cursor.is_none()
        {
            return Err(invalid());
        }
        if market.is_some_and(|p| p.purpose_domain == freeze.purpose_domain
            && (!super::matches_carrier_policy(&freeze, &p)
                || !matches!(typed, RoundPublication::InventoryPending(_) | RoundPublication::InventoryPublished(..))))
        {
            return Err(invalid());
        }
        freezes.insert((block, freeze.reservation));
        rounds.insert((freeze.generation, freeze.round), (block, freeze, typed));
    }
    let mut openings = BTreeMap::new();
    let mut legacy = BTreeSet::new();
    // LOCK keys are ordered by work, then reservation. Keep only this
    // work's freeze blocks while validating the current seal format.
    let mut current_work = None;
    let mut freeze_blocks = BTreeSet::new();
    for (suffix, raw) in rows(route, LOCK) {
        let (work, reservation) = suffix.split_at_checked(64).ok_or_else(invalid)?;
        let work = id(work)?;
        let reservation = id(reservation)?;
        if current_work != Some(work) {
            current_work = Some(work);
            freeze_blocks.clear();
        }
        if super::tx_budget::child(route, work).is_none() {
            let _: u64 = required(route, row(b'e', work.as_byte_slice()))?;
        }
        let block = if raw.len() == 64 {
            let block: Hash64 = borsh::from_slice(raw)?;
            legacy.insert((block, reservation));
            block
        } else {
            let (block, generation, round, purpose): super::FreezeLock = borsh::from_slice(raw)?;
            let (anchor, freeze, typed) = rounds.get(&(generation, round)).ok_or_else(invalid)?;
            if super::tx_budget::owner(route, work, purpose, freeze.allocation_policy).is_none()
                || matches!(typed, RoundPublication::Legacy) || *anchor != block || freeze.reservation != reservation {
                return Err(invalid());
            }
            if matches!(typed, RoundPublication::Pending | RoundPublication::Published(..) | RoundPublication::InventoryPending(_) | RoundPublication::InventoryPublished(..))
                && !freeze_blocks.insert(block)
            {
                return Err(invalid());
            }
            openings.entry((generation, round)).or_insert_with(BTreeMap::new).insert(work, purpose);
            block
        };
        locks.insert((block, reservation));
    }
    if locks != freezes {
        return Err(invalid());
    }

    // The versioned seal makes omission of an inventory detectable at restart
    // or pruning import. Rebuild the same ranked allocation once per opened round.
    let mut inventories = BTreeSet::new();
    let mut assigned_slots = BTreeMap::new();
    let mut occupied = BTreeSet::new();
    for (suffix, raw) in rows(route, INVENTORY) {
        let (generation, round) = suffix.split_at_checked(8).ok_or_else(invalid)?;
        let coords = (u64::from_be_bytes(generation.try_into().map_err(|_| invalid())?),
            u64::from_be_bytes(round.try_into().map_err(|_| invalid())?));
        let (_, freeze, phase) = rounds.get(&coords).ok_or_else(invalid)?;
        let inventory: FrozenInventory = borsh::from_slice(raw)?;
        if !matches!(phase, RoundPublication::InventoryPending(_) | RoundPublication::InventoryPublished(..))
            || inventory.credits.is_empty() || inventory.credits.len() > inventory.eligible_slots.len()
            || openings.get(&coords) != Some(&inventory.credits) {
            return Err(invalid());
        }
        if let Some(policy) = market.filter(|p| p.purpose_domain == freeze.purpose_domain) {
            retain_market_slots(&policy, &inventory, &mut occupied)?;
        }
        let slots = crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::EligibleSlots::new(
            &inventory.eligible_slots, freeze.first_slot..freeze.end_slot_exclusive, freeze.end_slot_exclusive - freeze.first_slot
        ).ok_or_else(invalid)?;
        match phase {
            RoundPublication::InventoryPending(root) | RoundPublication::InventoryPublished(_, _, _, _, root) if *root == slots.root() => (),
            _ => return Err(invalid()),
        }
        if let RoundPublication::InventoryPublished(seed, root, round_ref, freeze_id, _) = phase {
            let (assigned, computed_root) = slots.allocate_for(freeze.allocation_policy, *round_ref, *freeze_id, seed, &inventory.credits).ok_or_else(invalid)?;
            if *root != computed_root { return Err(invalid()); }
            assigned_slots.insert(coords, assigned);
        }
        inventories.insert(coords);
    }
    let mut published = BTreeSet::new();
    for (&coords, (block, freeze, typed)) in &rounds {
        if matches!(typed, RoundPublication::Published(..) | RoundPublication::InventoryPublished(..)) { published.insert(coords); }
        if matches!(typed, RoundPublication::InventoryPending(_) | RoundPublication::InventoryPublished(..)) != inventories.contains(&coords) {
            return Err(invalid());
        }
        match openings.get(&coords) {
            Some(members) if !legacy.contains(&(*block, freeze.reservation))
                && super::credit_set_for(freeze.allocation_policy, members) == freeze.credit_set => (),
            None if matches!(typed, RoundPublication::Legacy) && legacy.contains(&(*block, freeze.reservation)) => (),
            _ => return Err(invalid()),
        }
    }

    let mut stages = BTreeSet::new();
    let mut spent_slots = BTreeSet::new();
    for prefix in [HELD, VOID, USED] {
        for (work, raw) in rows(route, prefix) {
            let work = id(work)?;
            if super::tx_budget::child(route, work).is_none() {
                let _: u64 = required(route, row(b'e', work.as_byte_slice()))?;
            }
            let last_slot = cursor.ok_or_else(invalid)?;
            if !stages.insert(work) {
                return Err(invalid());
            }
            if prefix == HELD {
                validate_hold(route, work, &borsh::from_slice(raw)?)?;
            } else if prefix == USED {
                let used: ConsumedCredit = borsh::from_slice(raw)?;
                let hold = &used.reservation;
                validate_hold(route, work, hold)?;
                let coords = (hold.freeze.generation, hold.freeze.round);
                // The assignment alone cannot reconstruct the marker and its
                // original publication clock when a checkpoint is missing.
                if market.is_some_and(|p| p.purpose_domain == hold.freeze.purpose_domain)
                    && certificates.get(&coords) != Some(&(used.certificate_block, used.certificate_id))
                {
                    return Err(invalid());
                }
                let (_, _, seal) = rounds.get(&coords).ok_or_else(invalid)?;
                match seal {
                    RoundPublication::Pending | RoundPublication::InventoryPending(_) => return Err(invalid()),
                    RoundPublication::Published(seed, root) | RoundPublication::InventoryPublished(seed, root, ..) => {
                        if matches!(seal, RoundPublication::InventoryPublished(..))
                            && assigned_slots.get(&coords).and_then(|assigned| assigned.get(&used.spend.slot)) != Some(&(work, used.spend.purpose)) {
                            return Err(invalid());
                        }
                        if hold.freeze.schedule_id(hold.freeze_block, seed, *root) != used.spend.schedule_id {
                            return Err(invalid());
                        }
                        published.remove(&coords);
                    }
                    _ => (),
                }
                let award = super::tx_budget::owner(route, work, hold.purpose, hold.freeze.allocation_policy).ok_or_else(invalid)?;
                if used.spend.work != work
                    || !super::distinct_schedule_blocks(hold.freeze_block, used.certificate_block, used.carrier)
                    || !super::distinct_schedule_blocks(hold.freeze_block, used.certificate_block, used.accepting)
                    || used.spend.producer != award.miner
                    || (used.spend.purpose == super::ExecPurpose::Slice && used.accepting == used.carrier)
                    || used.spend.purpose != hold.purpose
                    || used.spend.slot > last_slot
                    || !(hold.freeze.first_slot..hold.freeze.end_slot_exclusive)
                        .contains(&used.spend.slot)
                    || !spent_slots.insert(used.spend.slot)
                {
                    return Err(invalid());
                }
            } else {
                let _: Hash64 = borsh::from_slice(raw)?;
            }
        }
    }
    if !published.is_empty() { return Err(invalid()); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_kernel_route_v1::palw_kernel_route_policy_v1,
        palw_state_v2::{PalwBondKeyV2, moe3_award::AwardReceipt},
        palw_unified_carrier_and_eligibility_v1::schedule::{ExecPurpose, ScheduledSpend},
        tx::TransactionOutpoint,
    };

    #[test]
    fn market_snapshot_keeps_unconsumed_slots_reserved_across_rounds() {
        let (_, activation) = crate::palw_gc2::minimal_activation_v1::fixture();
        let policy = SchedulePolicy {
            exec_slot_mask: crate::palw_tx_profile::TxProfile::MARKET_1_EXEC_MASK,
            ..activation.schedule
        };
        let inventory = |id, slots| FrozenInventory {
            credits: BTreeMap::from([(Hash64::from_u64_word(id), ExecPurpose::Transactions)]),
            eligible_slots: slots,
        };
        let mut occupied = BTreeSet::new();
        retain_market_slots(&policy, &inventory(1, vec![62, 63]), &mut occupied).unwrap();
        assert!(retain_market_slots(&policy, &inventory(2, vec![63]), &mut occupied).is_err());
        assert!(retain_market_slots(&policy, &inventory(2, vec![64]), &mut occupied).is_err());
        retain_market_slots(&policy, &inventory(2, vec![65]), &mut occupied).unwrap();
    }

    #[test]
    fn retained_plan_and_packets_cannot_share_a_position_or_an_accepted_transaction() {
        use super::super::history::{NEXT, PLAN, POINT, SLOT, ScheduleAcceptance};
        let id = Hash64::from_u64_word;
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(1), id(2)), None, Default::default());
        let packet = |index, tx, entries, data: &[u8]| borsh::to_vec(&Some(ScheduleAcceptance {
            entries, rows: vec![(id(8), index, id(tx), data.to_vec())]
        })).unwrap();
        let plan = [b"TB1SAP01".as_slice(), &42u64.to_be_bytes(), &packet(1, 9, 2, b"TB1SPL01")].concat();
        route.aux.insert((TABLE, super::super::key(PLAN, id(7))), plan);
        check_acceptance_ring(&route).unwrap();
        route.aux.insert((TABLE, NEXT.to_vec()), borsh::to_vec(&1u32).unwrap());
        route.aux.insert((TABLE, [SLOT, &0u32.to_be_bytes()].concat()), borsh::to_vec(&id(7)).unwrap());
        let point = (TABLE, super::super::key(POINT, id(7)));
        for (index, tx, count, ok) in [(2, 10, 2, true), (2, 9, 2, false), (1, 10, 2, false), (2, 10, 3, false)] {
            route.aux.insert(point.clone(), packet(index, tx, count, b"TB1VSP01"));
            assert_eq!(check_acceptance_ring(&route).is_ok(), ok);
        }
        route.aux.insert(point, vec![0]);
        check_acceptance_ring(&route).unwrap();
    }

    #[test]
    fn acceptance_snapshot_binds_positions_to_the_rotating_block_index() {
        use super::super::history::{NEXT, POINT, SLOT, ScheduleAcceptance};
        let id = Hash64::from_u64_word;
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(1), id(2)), None, Default::default());
        let block = id(7);
        let row = (id(8), 1, id(9), b"TB1VSP01".to_vec());
        let index = (TABLE, [SLOT, &0u32.to_be_bytes()].concat());
        let point = (TABLE, [POINT, block.as_byte_slice()].concat());
        route.aux.insert((TABLE, NEXT.to_vec()), borsh::to_vec(&1u32).unwrap());
        route.aux.insert(index.clone(), borsh::to_vec(&block).unwrap());
        assert!(check_snapshot(&route).is_err());
        route.aux.insert(point.clone(), borsh::to_vec(&Some(ScheduleAcceptance { entries: 1, rows: vec![row.clone()] })).unwrap());
        assert!(check_snapshot(&route).is_ok());
        route.aux.insert(point.clone(), borsh::to_vec(&Some(ScheduleAcceptance { entries: 2, rows: vec![row.clone(), row] })).unwrap());
        assert!(check_snapshot(&route).is_err());
        route.aux.insert(point, vec![0]);
        assert!(check_snapshot(&route).is_ok());
        route.aux.remove(&index);
        assert!(check_snapshot(&route).is_err());
    }

    #[test]
    fn template_publication_skips_late_round_and_reloads_selected_cuts() {
        use crate::{
            palw_state_v2::{PalwBlockContextV2, PalwChainStateV2},
            palw_unified_carrier_and_eligibility_v1::schedule::{SchedulePlan, checkpoint::{CUT, Cut}},
        };
        let id = Hash64::from_u64_word;
        let (policy, plans) = SchedulePlan::two_publication_plans_for_tests();
        let parent = id(505);
        let mut state = PalwChainStateV2::genesis();
        state.last_point = Some(PalwBlockContextV2 { block: parent, daa_score: 300, blue_score: 213, subsidy: 0 });
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(1), id(2)), None, Default::default());
        route.aux.insert((TABLE, CURSOR.to_vec()), borsh::to_vec(&15u64).unwrap());
        let cut_key = |i: usize| (TABLE, [CUT, plans[i].round().round_ref().as_byte_slice()].concat());
        for (i, plan) in plans.iter().enumerate() {
            let round = plan.round();
            let first = [18, 24][i];
            let freeze = ScheduleFreeze {
                network: round.network, carrier_network: policy.carrier_network, policy_generation: policy.generation,
                generation: round.generation, round: round.round, roster: round.roster, purpose_domain: policy.purpose_domain,
                credit_set: id(60 + round.round), reservation: id(70 + round.round), allocation_policy: policy.allocation_policy,
                first_slot: first, end_slot_exclusive: first + 4,
            };
            let at = id(80 + round.round);
            let qual = [7; 64];
            let cut = Cut {
                anchor: policy.plan_anchor, assignment: plan.assignment(), freeze: at, round_ref: round.round_ref(),
                qual, freeze_id: freeze.tb1_freeze_id(round.round_ref(), &qual, at), dealers: 0b1011,
                generation: round.generation, round: round.round, freeze_slot: 9 + 2 * round.round, freeze_blue: 200,
                evidence_end: plan.evidence_until_exclusive_daa(), deadline: plan.timing().ready_through,
                release_from: plan.timing().release_from, release_end: plan.timing().deadline_exclusive, limits: plan.limits(),
            };
            let seal = (TABLE, [ROUND_FREEZE, &round.generation.to_be_bytes(), &round.round.to_be_bytes()].concat());
            route.aux.insert(seal, borsh::to_vec(&(at, freeze, 4u8, id(99))).unwrap());
            route.aux.insert(cut_key(i), borsh::to_vec(&cut).unwrap());
        }
        state.kernel_route = Some(route);
        let order = |s: &PalwChainStateV2, ms, blue, daa| policy.publication_order(&plans, s, parent, ms, blue, daa);
        assert_eq!(order(&state, 17_000, 214, 301).unwrap(), [0, 1]);
        assert_eq!(order(&state, 18_000, 214, 301).unwrap(), [1]);
        assert!(order(&state, 18_000, 250, 301).unwrap().is_empty());
        assert!(order(&state, 18_000, 214, 9000).unwrap().is_empty());
        assert!(policy.publication_order(&plans, &state, id(506), 18_000, 214, 301).is_err());
        let rows = &mut state.kernel_route.as_mut().unwrap().aux;
        let cut = rows.remove(&cut_key(1)).unwrap();
        assert!(order(&state, 18_000, 214, 301).unwrap().is_empty());
        state.kernel_route.as_mut().unwrap().aux.insert(cut_key(1), vec![0]);
        assert!(order(&state, 18_000, 214, 301).is_err());
        state.kernel_route.as_mut().unwrap().aux.insert(cut_key(1), cut);
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, CURSOR.to_vec()), borsh::to_vec(&17u64).unwrap());
        assert!(order(&state, 18_000, 214, 301).unwrap().is_empty());
        assert_eq!(order(&state, 19_000, 214, 301).unwrap(), [1]);
    }

    #[test]
    fn first_child_enrollment_requires_original_inventory_and_paid_freeze_coordinates() {
        use crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::eligible_slot_root;
        let id = Hash64::from_u64_word;
        let (_, profile) = crate::palw_gc2::minimal_activation_v1::fixture();
        let policy = SchedulePolicy { max_schedule_slots: 8, ..profile.schedule };
        let freeze = ScheduleFreeze {
            network: id(1), carrier_network: policy.carrier_network, policy_generation: policy.generation,
            generation: 2, round: 3, roster: id(2), purpose_domain: policy.purpose_domain, credit_set: id(4),
            reservation: id(5), allocation_policy: policy.allocation_policy, first_slot: 20, end_slot_exclusive: 25,
        };
        let credits = BTreeMap::from([(id(14), ExecPurpose::Transactions)]);
        let opening = super::super::control::ReserveOpening::new(freeze, credits.clone());
        let intent = opening.commitment().unwrap();
        let inventory = FrozenInventory { credits, eligible_slots: vec![20] };
        let seal = (TABLE, [ROUND_FREEZE, &2u64.to_be_bytes(), &3u64.to_be_bytes()].concat());
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(1), id(2)), None, Default::default());
        let root = eligible_slot_root(&inventory.eligible_slots);
        route.aux.insert(seal.clone(), borsh::to_vec(&(id(8), &opening.freeze, 4u8, root)).unwrap());
        route.aux.insert((TABLE, super::super::inventory_key(2, 3)), borsh::to_vec(&inventory).unwrap());
        let mut state = crate::palw_state_v2::PalwChainStateV2::genesis();
        state.kernel_route = Some(route);
        assert!(state.has_enrolled_opening(&policy, id(8), (2, 3), intent).unwrap());
        assert!(!state.has_enrolled_opening(&policy, id(9), (2, 3), intent).unwrap());
        assert!(!state.has_enrolled_opening(&policy, id(8), (2, 3), id(9)).unwrap());
        assert!(!state.has_enrolled_opening(&policy, id(8), (2, 4), intent).unwrap());
        let old = borsh::to_vec(&(id(8), &opening.freeze, 2u8)).unwrap();
        state.kernel_route.as_mut().unwrap().aux.insert(seal, old);
        assert!(!state.has_enrolled_opening(&policy, id(8), (2, 3), intent).unwrap());
    }

    #[test]
    fn cold_qualification_binds_the_original_seal_after_ring_rotation() {
        use crate::palw_unified_carrier_and_eligibility_v1::schedule::{ScheduleLimits, checkpoint::{CUT, Cut}};
        let id = Hash64::from_u64_word;
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(1), id(2)), None, Default::default());
        let freeze = ScheduleFreeze { network: id(1), carrier_network: [7;32], policy_generation: 1, generation: 2, round: 3,
            roster: id(2), purpose_domain: id(3), credit_set: id(4), reservation: id(5), allocation_policy: id(6),
            first_slot: 20, end_slot_exclusive: 25 };
        let original = id(8);
        let anchor = id(10);
        let credits = [(id(14), ExecPurpose::Slice)].into_iter().collect();
        use libcrux_ml_dsa::ml_dsa_87::{generate_key_pair, sign};
        let seats = [1,2,3,4].map(|s| generate_key_pair([s;32]));
        let channels = [5,6,7,8].map(|s| generate_key_pair([s;32]));
        let coordinates = crate::palw_tb1::bootstrap::Tb1BootstrapPlan::coordinates();
        let keys = seats.each_ref().map(|s| libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(s.verification_key.as_slice().try_into().unwrap()));
        let roster = crate::palw_tb1::qualification::Tb1Roster { coordinates: &coordinates, holder_keys: &keys, f: 1 }.root().unwrap();
        let freeze = ScheduleFreeze { roster: Hash64::from_bytes(roster), ..freeze };
        for (i,key) in keys.iter().enumerate() {
            let binding = crate::palw_tb1::common_keys::CommonDutyKeyBinding { network: freeze.network,
                assignment: id(12), operator: id(30 + i as u64), bond: PalwBondKeyV2(TransactionOutpoint::new(id(40 + i as u64),0)),
                seat: i as u8, signing_key: key.as_slice().try_into().unwrap(), channels: [id(50);3] };
            route.aux.insert((TABLE,crate::palw_state_v2::qf1_terminal_court::common_keys_row(id(12),i as u8)),borsh::to_vec(&binding).unwrap());
        }
        let intent = super::super::control::ReserveOpening::new(freeze, credits);
        let freeze = intent.freeze.clone();
        let inventory = FrozenInventory { credits: intent.credits.iter().copied().collect(), eligible_slots: vec![20] };
        route.aux.insert((TABLE,super::super::inventory_key(2,3)),borsh::to_vec(&inventory).unwrap());
        let limits = ScheduleLimits { max_span: 100,max_entries: 128,max_ready: 16,max_release_message: 484,max_matrix_cells: 80 };
        use crate::palw_unified_carrier_and_eligibility_v1::schedule::{SchedulePlanBody, CHANNEL_DOMAIN, SEAT_DOMAIN};
        let plan = SchedulePlanBody { network: freeze.network, carrier_network: freeze.carrier_network, policy_generation: 1,
            suite: id(17), generation: 2, round: 3, assignment: id(12), cohort_authority: id(19), roster: freeze.roster,
            channel_keys: channels.each_ref().map(|k| k.verification_key.as_slice().try_into().unwrap()), cuts: [150,160,170,180,196,210,250],
            evidence_until_exclusive_daa: 9000, phases: crate::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY.phases[0],
            reservation_intent: intent.commitment().unwrap(), limits };
        let seats: [_;4] = std::array::from_fn(|i| sign(&seats[i].signing_key, &plan.signing_statement(i as u8).unwrap(), SEAT_DOMAIN,[0;32]).unwrap());
        let channels: [_;4] = std::array::from_fn(|i| sign(&channels[i].signing_key, &plan.signing_statement(i as u8).unwrap(), CHANNEL_DOMAIN,[0;32]).unwrap());
        let packet = plan.encode(seats.each_ref().map(|s| s.as_slice() as &[u8]), channels.each_ref().map(|s| s.as_slice() as &[u8])).unwrap();
        let round_ref = plan.round_opening().unwrap().0.round_ref();
        let q = [11;64];
        let cut = Cut { anchor, assignment: id(12), freeze: original, round_ref, qual: q, freeze_id: freeze.tb1_freeze_id(round_ref, &q, original),
            dealers: 0b1011, generation: 2, round: 3, freeze_slot: 10, freeze_blue: 200, evidence_end: 9000, deadline: 196,
            release_from: 210, release_end: 250, limits };
        let seal = (TABLE, [ROUND_FREEZE, &2u64.to_be_bytes(), &3u64.to_be_bytes()].concat());
        route.aux.insert(seal.clone(),borsh::to_vec(&(original, &freeze, 4u8, id(13))).unwrap());
        let project = |packets: &[&[u8]]| {
            let rows = packets.iter().enumerate().map(|(i, payload)| {
                (id(21), i as u32 + 1, id(22 + i as u64), payload.to_vec())
            }).collect();
            let projection = super::super::history::ScheduleAcceptance { entries: packets.len() as u64, rows };
            borsh::to_vec(&Some(projection)).unwrap()
        };
        let plan_key = (TABLE,[super::super::history::PLAN,anchor.as_byte_slice()].concat());
        let original_plan = project(&[&packet]);
        route.aux.insert(plan_key.clone(), original_plan.clone());
        // A checkpoint can end on the funding block itself. No CUT row
        // exists yet, but the first child must see authenticated enrollment.
        {
            use super::super::history::{NEXT, POINT, SLOT};
            use crate::pq_accounts::auth_limits::{Block, Scheme, with_selected_fold};
            let (_, profile) = crate::palw_gc2::minimal_activation_v1::fixture();
            let policy = SchedulePolicy {
                plan_anchor: anchor, generation: freeze.policy_generation, history_blocks: 1,
                allocation_policy: freeze.allocation_policy, purpose_domain: freeze.purpose_domain,
                carrier_network: freeze.carrier_network, max_schedule_slots: 5, ..profile.schedule
            };
            let next = (TABLE, NEXT.to_vec());
            let slot = (TABLE, [SLOT, &0u32.to_be_bytes()].concat());
            let point = (TABLE, [POINT, original.as_byte_slice()].concat());
            route.aux.insert(next.clone(), 0u32.to_le_bytes().to_vec());
            route.aux.insert(slot.clone(), original.as_byte_slice().to_vec());
            route.aux.insert(point.clone(), vec![0]);
            assert_eq!(scored_tip(&route, &policy).unwrap(), None);
            let scored = |bytes: &[u8]| [b"TB1SAP01".as_slice(), &149u64.to_be_bytes(), bytes].concat();
            route.aux.insert(plan_key.clone(), scored(&original_plan));
            assert_eq!(scored_tip(&route, &policy).unwrap(), Some(original));
            let mut block = Block::default();
            with_selected_fold(Some(&mut block), || check_checkpoint_origins(&route, Some(policy))).unwrap().unwrap();
            assert_eq!(block.used(), Scheme::MlDsa87.cost().times(8).unwrap());
            let mut bad = packet.clone();
            *bad.last_mut().unwrap() ^= 1;
            route.aux.insert(plan_key.clone(), scored(&project(&[&bad])));
            assert!(check_checkpoint_origins(&route, Some(policy)).is_err());
            route.aux.insert(plan_key.clone(), scored(&project(&[&bad, &packet])));
            let mut block = Block::default();
            with_selected_fold(Some(&mut block), || check_checkpoint_origins(&route, Some(policy))).unwrap().unwrap();
            assert_eq!(block.used(), Scheme::MlDsa87.cost().times(10).unwrap());
            route.aux.remove(&point);
            assert_eq!(scored_tip(&route, &policy).unwrap(), None);
            route.aux.remove(&slot);
            route.aux.remove(&next);
            route.aux.insert(plan_key.clone(), original_plan.clone());
        }
        let key = (TABLE,[CUT,round_ref.as_byte_slice()].concat());
        route.aux.insert(key.clone(),borsh::to_vec(&cut).unwrap());
        check_schedule_checkpoints(&route).unwrap();
        // Window checks are separate from the full packet verification.
        use crate::palw_unified_carrier_and_eligibility_v1::schedule::checkpoint::Publication;
        let mut stable_packet = b"TB1SFS01".to_vec();
        stable_packet.resize(72 + 3 * crate::palw_tb1::short_freeze::VOTE_BYTES, 0);
        let mut published = Publication {
            round_ref, generation: 2, round: 3, block: id(89), blue: 212,
            marker: id(90), seed: [0; 32], publication_slot: 18, clock_slot: 19,
            stable_at: 205, accepted_at: 210, stable_source: [id(91); 3], release_source: [id(92); 3],
            stable_packet, release_packet: b"TB1REL01".to_vec(),
        };
        published.checked_window(&freeze, &cut, 1).unwrap();
        assert!(published.checked_window(&freeze, &cut, 2).is_err());
        published.clock_slot = 21;
        assert!(published.checked_window(&freeze, &cut, 0).is_err());
        published.clock_slot = 20;
        published.publication_slot = 20;
        assert!(published.checked_window(&freeze, &cut, 0).is_err());

        // The unscored legacy projection above remains usable. A scored
        // anchor must leave time for exchange even after the ring rotates.
        let scored = |blue: u64| [b"TB1SAP01".as_slice(), &blue.to_be_bytes(), &original_plan].concat();
        route.aux.insert(plan_key.clone(), scored(149));
        check_schedule_checkpoints(&route).unwrap();
        route.aux.insert(plan_key.clone(), scored(150));
        assert!(check_schedule_checkpoints(&route).is_err());

        // Two retransmissions can complete the original enrollment together.
        let mut left = packet.clone();
        *left.last_mut().unwrap() ^= 1;
        let mut right = packet.clone();
        let first_vote = right.len() - SchedulePlanBody::decode_funded(&right).unwrap().1.len();
        right[first_vote] ^= 1;
        route.aux.insert(plan_key.clone(), project(&[&left, &right]));
        check_schedule_checkpoints(&route).unwrap();

        // Three seats pass at once. A single failed fourth seat still
        // consumes a pair on every copy. Five failures and one success
        // reach 18 checks; one more failure exceeds the operation limit.
        use crate::pq_accounts::auth_limits::{Block, Scheme, with_selected_fold};
        for failures in [5, 6] {
            let mut records = vec![left.as_slice(); failures];
            records.push(right.as_slice());
            route.aux.insert(plan_key.clone(), project(&records));
            check_schedule_checkpoints(&route).unwrap(); // historical, no meter
            let mut block = Block::default();
            let result = with_selected_fold(Some(&mut block), || check_schedule_checkpoints(&route));
            if failures == 5 {
                result.unwrap().unwrap();
                assert_eq!(block.used(), Scheme::MlDsa87.cost().times(18).unwrap());
            } else {
                assert!(result.is_err());
                assert_eq!(block.used(), Default::default());
            }
        }

        // An unrelated round can coexist. A different body at the same
        // coordinates invalidates the anchor regardless of funding order.
        let encode = |body: SchedulePlanBody| body.encode(
            seats.each_ref().map(|s| s.as_slice() as &[u8]),
            channels.each_ref().map(|s| s.as_slice() as &[u8]),
        ).unwrap();
        let next = encode(SchedulePlanBody { round: 4, ..plan.clone() });
        route.aux.insert(plan_key.clone(), project(&[&packet, &next]));
        check_schedule_checkpoints(&route).unwrap();
        let conflict = encode(SchedulePlanBody { cohort_authority: id(91), ..plan.clone() });
        for records in [project(&[&packet, &conflict]), project(&[&conflict, &packet])] {
            route.aux.insert(plan_key.clone(), records);
            assert!(check_schedule_checkpoints(&route).is_err());
        }
        route.aux.insert(plan_key.clone(), original_plan.clone());
        let pending = route.aux.insert(seal.clone(), borsh::to_vec(&(
            original, &freeze, 5u8, [1u8; 32], id(80), id(81), cut.freeze_id, id(13),
        )).unwrap()).unwrap();
        assert!(check_schedule_checkpoints(&route).is_err());
        route.aux.insert(seal.clone(), pending);

        // A changed channel signature preserves the plan body but loses one
        // of the original four enrollments needed to authenticate the cut.
        *route.aux.get_mut(&plan_key).unwrap().last_mut().unwrap() ^= 1;
        assert!(check_schedule_checkpoints(&route).is_err());
        route.aux.insert(plan_key,original_plan);
        route.aux.insert(key.clone(),borsh::to_vec(&Cut { dealers: 3, ..cut }).unwrap());
        assert!(check_schedule_checkpoints(&route).is_err());
        route.aux.insert(key.clone(),borsh::to_vec(&Cut { assignment: id(27), ..cut }).unwrap());
        assert!(check_schedule_checkpoints(&route).is_err());
        route.aux.insert(key.clone(),borsh::to_vec(&Cut { qual: [13;64], ..cut }).unwrap());
        assert!(check_schedule_checkpoints(&route).is_err());
        route.aux.insert(key,borsh::to_vec(&cut).unwrap());
        route.aux.remove(&seal);
        assert!(check_schedule_checkpoints(&route).is_err());
    }

    #[test]
    fn restored_credit_follows_its_award_reservation_and_common_cursor() {
        let id = Hash64::from_u64_word;
        let mut route = PalwKernelRouteStateV1::new(
            palw_kernel_route_policy_v1(id(1), id(2)),
            None,
            Default::default(),
        );
        let (work, claim) = (id(3), id(4));
        let miner = PalwBondKeyV2(TransactionOutpoint::new(id(5), 0));
        let award = AwardReceipt {
            source: id(6),
            block: id(7),
            work,
            model: id(8),
            reservation: id(9),
            miner,
            coinbase: 100,
            purchase: 70,
            lp_cash: 20,
            panel: 5,
            bft: 5,
            bft_authority: id(10),
            bft_paid: false,
            deadline: 10,
            market_terminal: None,
            unallocated_cash: 0,
            gross_atoms: 0,
            lp_atoms: 0,
            miner_atoms: 0,
        };
        route.aux.insert(
            (TABLE, row(b'r', claim.as_byte_slice())),
            borsh::to_vec(&award).unwrap(),
        );
        let source = (TABLE, row(b's', award.source.as_byte_slice()));
        route.aux.insert(source.clone(), borsh::to_vec(&claim).unwrap());
        route.aux.insert(
            (TABLE, row(b'w', work.as_byte_slice())),
            borsh::to_vec(&claim).unwrap(),
        );
        check_snapshot(&route).unwrap(); // historical award without an issued credit
        let issued = (TABLE, row(b'e', work.as_byte_slice()));
        route
            .aux
            .insert(issued.clone(), borsh::to_vec(&13u64).unwrap());
        check_snapshot(&route).unwrap();
        route.aux.insert(source.clone(), borsh::to_vec(&id(12)).unwrap());
        assert!(check_snapshot(&route).is_err());
        route.aux.insert(source, borsh::to_vec(&claim).unwrap());
        let freeze = ScheduleFreeze {
            network: id(1),
            carrier_network: [1; 32],
            policy_generation: 0,
            generation: 2,
            round: 1,
            roster: id(12),
            purpose_domain: id(13),
            credit_set: id(14),
            reservation: id(15),
            allocation_policy: id(16),
            first_slot: 7,
            end_slot_exclusive: 9,
        };
        let hold = CreditHold {
            freeze: freeze.clone(),
            freeze_block: id(17),
            purpose: ExecPurpose::Slice,
        };
        let lock = (
            TABLE,
            [
                LOCK,
                work.as_byte_slice(),
                freeze.reservation.as_byte_slice(),
            ]
            .concat(),
        );
        let sealed = (
            TABLE,
            [ROUND_FREEZE, &2u64.to_be_bytes(), &1u64.to_be_bytes()].concat(),
        );
        let held = (TABLE, super::super::key(HELD, work));
        let spent = (TABLE, super::super::key(USED, work));
        let cursor = (TABLE, CURSOR.to_vec());
        route
            .aux
            .insert(cursor.clone(), borsh::to_vec(&6u64).unwrap());
        route
            .aux
            .insert(sealed.clone(), borsh::to_vec(&(hold.freeze_block, freeze.clone())).unwrap());
        route
            .aux
            .insert(held.clone(), borsh::to_vec(&hold).unwrap());
        assert!(check_snapshot(&route).is_err()); // missing freeze lock
        route
            .aux
            .insert(lock.clone(), borsh::to_vec(&hold.freeze_block).unwrap());
        check_snapshot(&route).unwrap();
        route.aux.remove(&held);
        check_snapshot(&route).unwrap(); // released: lock and freeze retained
        let mut typed_route = route.clone();
        let mut typed_freeze = freeze;
        typed_freeze.credit_set = super::super::credit_set_root(&BTreeMap::from([(work, hold.purpose)]));
        typed_route.aux.insert(sealed.clone(), borsh::to_vec(&(hold.freeze_block, typed_freeze.clone(), 1u8)).unwrap());
        assert!(check_snapshot(&typed_route).is_err()); // legacy lock cannot open the new seal
        let typed_lock = (hold.freeze_block, typed_freeze.generation, typed_freeze.round, hold.purpose);
        typed_route.aux.insert(lock.clone(), borsh::to_vec(&typed_lock).unwrap());
        check_snapshot(&typed_route).unwrap(); // exact set remains available after release
        let mut released = typed_route.clone();
        released.aux.insert(sealed.clone(), borsh::to_vec(&(hold.freeze_block, &typed_freeze, 2u8)).unwrap());
        let mut next = typed_freeze.clone();
        next.round += 1;
        next.reservation = id(42);
        let next_seal = (TABLE, [ROUND_FREEZE, &next.generation.to_be_bytes(), &next.round.to_be_bytes()].concat());
        let next_lock = (TABLE, [LOCK, work.as_byte_slice(), next.reservation.as_byte_slice()].concat());
        for block in [hold.freeze_block, id(43)] {
            released.aux.insert(next_seal.clone(), borsh::to_vec(&(block, &next, 2u8)).unwrap());
            released.aux.insert(next_lock.clone(), borsh::to_vec(&(block, next.generation, next.round, hold.purpose)).unwrap());
            assert_eq!(check_snapshot(&released).is_ok(), block != hold.freeze_block);
        }
        typed_route.aux.insert(lock.clone(), borsh::to_vec(&(typed_lock.0, typed_lock.1, typed_lock.2, ExecPurpose::Transactions)).unwrap());
        assert!(check_snapshot(&typed_route).is_err());
        let spent_row = ConsumedCredit {
            accepting: id(18),
            carrier: id(19),
            certificate_block: id(20),
            certificate_id: id(21),
            spend: ScheduledSpend {
                work,
                producer: miner,
                slot: 8,
                schedule_id: id(22),
                signed_anchor: id(23),
                signed_round: 3,
                permit_index: 0,
                header: [0; 32],
                purpose: hold.purpose,
            },
            reservation: hold,
        };
        route.aux.insert(spent.clone(), borsh::to_vec(&spent_row).unwrap());
        assert!(check_snapshot(&route).is_err()); // consumption is ahead of selected cursor
        route.aux.insert(cursor, borsh::to_vec(&12u64).unwrap());
        check_snapshot(&route).unwrap(); // later heartbeat advanced the cursor
        let seed = [31u8; 32];
        let allocation = id(32);
        let mut published = route.clone();
        let mut opened_use = spent_row.clone();
        opened_use.reservation.freeze = typed_freeze.clone();
        opened_use.spend.schedule_id = typed_freeze.schedule_id(opened_use.reservation.freeze_block, &seed, allocation);
        published.aux.insert(lock, borsh::to_vec(&typed_lock).unwrap());
        published.aux.insert(spent.clone(), borsh::to_vec(&opened_use).unwrap());
        let freeze_block = opened_use.reservation.freeze_block;
        published.aux.insert(sealed.clone(), borsh::to_vec(&(freeze_block, &typed_freeze, 2u8)).unwrap());
        assert!(check_snapshot(&published).is_err()); // consumed before publication
        published.aux.insert(sealed.clone(), borsh::to_vec(&(freeze_block, &typed_freeze, 3u8, seed, allocation)).unwrap());
        check_snapshot(&published).unwrap();
        // The new seal retains the eligible slots as well as the credit set.
        // Restore authenticates the allocation and checks the individual spend.
        let mut ranked = published.clone();
        let inventory_key = (TABLE, super::super::inventory_key(typed_freeze.generation, typed_freeze.round));
        let inventory = FrozenInventory { credits: BTreeMap::from([(work, typed_lock.3)]), eligible_slots: vec![7, 8] };
        let round_ref = id(36);
        let freeze_id = id(37);
        let slots = crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::EligibleSlots::new(
            &inventory.eligible_slots, 7..9, 2
        ).unwrap();
        let (assignments, ranked_root) = slots.allocate(round_ref, freeze_id, &seed, &inventory.credits).unwrap();
        let ranked_slot = *assignments.keys().next().unwrap();
        let mut ranked_use = opened_use.clone();
        ranked_use.spend.slot = ranked_slot;
        ranked_use.spend.schedule_id = typed_freeze.schedule_id(freeze_block, &seed, ranked_root);
        ranked.aux.insert(spent.clone(), borsh::to_vec(&ranked_use).unwrap());
        let ranked_seal = (freeze_block, &typed_freeze, 5u8, seed, ranked_root, round_ref, freeze_id, slots.root());
        ranked.aux.insert(sealed.clone(), borsh::to_vec(&ranked_seal).unwrap());
        assert!(check_snapshot(&ranked).is_err());
        ranked.aux.insert(inventory_key.clone(), borsh::to_vec(&inventory).unwrap());
        check_snapshot(&ranked).unwrap();
        ranked_use.spend.slot = if ranked_slot == 7 { 8 } else { 7 };
        ranked.aux.insert(spent.clone(), borsh::to_vec(&ranked_use).unwrap());
        assert!(check_snapshot(&ranked).is_err());
        ranked.aux.remove(&spent);
        ranked.aux.insert(sealed.clone(), borsh::to_vec(&(freeze_block, &typed_freeze, 4u8, slots.root())).unwrap());
        check_snapshot(&ranked).unwrap();
        ranked.aux.insert(inventory_key, borsh::to_vec(&FrozenInventory { eligible_slots: vec![8], ..inventory }).unwrap());
        assert!(check_snapshot(&ranked).is_err());

        for circular_block in [freeze_block, opened_use.certificate_block] {
            for (carrier, accepting) in [(circular_block, opened_use.accepting), (opened_use.carrier, circular_block)] {
                let circular = ConsumedCredit { carrier, accepting, ..opened_use.clone() };
                published.aux.insert(spent.clone(), borsh::to_vec(&circular).unwrap());
                assert!(check_snapshot(&published).is_err());
            }
        }
        published.aux.insert(spent.clone(), borsh::to_vec(&opened_use).unwrap());
        published.aux.insert(sealed, borsh::to_vec(&(freeze_block, &typed_freeze, 3u8, seed, id(33))).unwrap());
        assert!(check_snapshot(&published).is_err()); // another allocation for the recorded spend
        published.aux.remove(&spent);
        assert!(check_snapshot(&published).is_err()); // opening recorded without a first use
        let mut self_settled = spent_row.clone();
        self_settled.accepting = self_settled.carrier;
        route.aux.insert(spent.clone(), borsh::to_vec(&self_settled).unwrap());
        assert!(check_snapshot(&route).is_err()); // no distinct covering anchor for this slice
        let mut premature = spent_row.clone();
        premature.certificate_block = premature.reservation.freeze_block;
        route.aux.insert(spent.clone(), borsh::to_vec(&premature).unwrap());
        assert!(check_snapshot(&route).is_err()); // publication cannot be its own freeze
        route.aux.insert(spent, borsh::to_vec(&spent_row).unwrap());
        let void = (TABLE, super::super::key(VOID, work));
        route
            .aux
            .insert(void.clone(), borsh::to_vec(&id(24)).unwrap());
        assert!(check_snapshot(&route).is_err());
        route.aux.remove(&void);
        route.aux.remove(&issued);
        assert!(check_snapshot(&route).is_err());
    }
}
