//! Candidate funded lifecycle openings for the pre-authorized SCHEDULE profile.
use super::{
    CreditHold, ExecPurpose, Hash64, PalwChainStateV2, ReservationChange, ScheduleFreeze, SchedulePolicy, TABLE, credit_set_for,
    inventory_key, matches_carrier_policy,
};
use crate::{
    api::ConsensusApi,
    palw_unified_carrier_and_eligibility_v1::{ExecCreditLifecycleStateV1, schedule::{SchedulePlan, ScheduleTimingPlan}},
    tx::Transaction,
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

pub const RESERVE: &[u8; 8] = b"EXCRSV01";
pub const RESERVE_V2: &[u8; 8] = b"EXCRSV02";
fn reserve_tag(allocation: Hash64) -> &'static [u8; 8] {
    if crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy(allocation).is_some() {
        RESERVE_V2
    } else { RESERVE }
}
pub const RELEASE: &[u8; 8] = b"EXCREL01";
pub const CANCEL: &[u8; 8] = b"EXCCAN01";

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

/// Opening committed in the plan before VSS. It contains neither the containing
/// block hash nor a future seed, certificate, signature or ScheduleId.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ReserveOpening {
    pub freeze: ScheduleFreeze,
    pub credits: Vec<(Hash64, ExecPurpose)>,
}

impl ReserveOpening {
    pub fn new(mut freeze: ScheduleFreeze, credits: BTreeMap<Hash64, ExecPurpose>) -> Self {
        freeze.credit_set = credit_set_for(freeze.allocation_policy, &credits);
        Self { freeze, credits: credits.into_iter().collect() }
    }

    pub fn commitment(&self) -> io::Result<Hash64> {
        Ok(Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(if reserve_tag(self.freeze.allocation_policy) == RESERVE_V2 {
                    b"MISAKA/PALW/SCHEDULE/reserve-opening/v2"
                } else { b"MISAKA/PALW/SCHEDULE/reserve-opening/v1" })
                .chain_update(borsh::to_vec(self)?)
                .finalize()
                .into(),
        ))
    }

    pub fn payload(&self) -> io::Result<Vec<u8>> {
        let mut bytes = reserve_tag(self.freeze.allocation_policy).to_vec();
        self.serialize(&mut bytes)?;
        Ok(bytes)
    }

    // Static pricing walks the identical wire shape without allocating
    // from a packet count. The selected policy still bounds actual admission.
    fn scan(
        mut rest: &[u8], limit: u32, mut credits: Option<&mut Vec<(Hash64, ExecPurpose)>>,
    ) -> io::Result<ScheduleFreeze> {
        let freeze = ScheduleFreeze::deserialize(&mut rest)?;
        let count = u32::deserialize(&mut rest)?;
        if count == 0 || count > limit || u64::from(count) * 65 != rest.len() as u64 {
            return Err(invalid("invalid SCHEDULE reservation count"));
        }
        if let Some(rows) = &mut credits {
            rows.reserve_exact(count as usize);
        }
        let mut previous = None;
        for _ in 0..count {
            let pair = <(Hash64, ExecPurpose)>::deserialize(&mut rest)?;
            if previous.is_some_and(|prior| prior >= pair.0) {
                return Err(invalid("unordered SCHEDULE work set"));
            }
            previous = Some(pair.0);
            if let Some(rows) = &mut credits {
                rows.push(pair);
            }
        }
        Ok(freeze)
    }

    pub fn decode(payload: &[u8], policy: &SchedulePolicy) -> io::Result<Self> {
        let rest = payload.strip_prefix(reserve_tag(policy.allocation_policy)).ok_or_else(|| invalid("invalid reservation tag"))?;
        let mut credits = Vec::new();
        let freeze = Self::scan(rest, policy.max_reservation_changes, Some(&mut credits))?;
        if !matches_carrier_policy(&freeze, policy)
            || freeze.reservation == Hash64::default()
            || credit_set_for(freeze.allocation_policy, &credits.iter().copied().collect()) != freeze.credit_set
        {
            return Err(invalid("reservation differs from the configured or committed work set"));
        }
        Ok(Self { freeze, credits })
    }

    pub fn validate(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        blue: u64,
        state: &PalwChainStateV2,
        policy: &SchedulePolicy,
    ) -> io::Result<Hash64> {
        let f = &self.freeze;
        let plan = SchedulePlan::read(native, policy, parent, f.generation, f.round)?
            .ok_or_else(|| invalid("reservation lacks approved SCHEDULE round"))?;
        self.validate_plan(native, parent, blue, state, &plan)?;
        Ok(plan.assignment())
    }

    /// Local V1 fee selection. The committed control below always uses
    /// validate_plan directly, including for a historical opening.
    pub fn preview_reservation(
        &self, native: &dyn ConsensusApi, parent: Hash64, blue: u64, state: &PalwChainStateV2, policy: &SchedulePolicy,
    ) -> io::Result<Option<Hash64>> {
        let f = &self.freeze;
        let plan = SchedulePlan::read(native, policy, parent, f.generation, f.round)?
            .ok_or_else(|| invalid("reservation lacks approved SCHEDULE round"))?;
        self.preview_plan(native, parent, blue, state, &plan)
    }

    fn preview_plan(
        &self, native: &dyn ConsensusApi, parent: Hash64, blue: u64, state: &PalwChainStateV2, plan: &SchedulePlan,
    ) -> io::Result<Option<Hash64>> {
        let before = crate::pq_accounts::auth_limits::ReadMark::current();
        let keys = self.validate_plan(native, parent, blue, state, plan)?;
        if let Some(start) = before {
            let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
            // The payer and all enrollment attempts remain on the opening.
            // The child needs a new scan only without the pinned source.
            let read = start.since()?;
            let repeated = (!plan.has_selected_enrollment_source(state, parent)?).then_some(read);
            if !plan.first_child_may_fit(native, parent, point.blue_score, blue, repeated, &keys)? {
                return Ok(None);
            }
        }
        Ok(Some(plan.assignment()))
    }

    fn validate_plan(
        &self, native: &dyn ConsensusApi, parent: Hash64, blue: u64, state: &PalwChainStateV2, plan: &SchedulePlan,
    ) -> io::Result<[libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey; 4]> {
        let f = &self.freeze;
        let timing = plan.timing();
        if state.last_point().is_none_or(|p| p.block != parent)
            || plan.round().network != f.network
            || plan.round().roster != f.roster
            || self.commitment()? != plan.reservation_intent()
            || !freeze_window(blue, timing.ready_through, timing.release_from)
        {
            return Err(invalid("reservation differs from the approved plan or short-publication window"));
        }
        plan.check_anchor(native, state)?;
        plan.roster_keys(state)
    }

    /// Read-only quote for a funded TX reservation. An ordinary wait, a
    /// missed deadline or a retained lock skips this fee row only. The fold
    /// still validates the opening against the real accepting block.
    pub fn preview_tx(
        &self, native: &dyn ConsensusApi, parent: Hash64, blue: u64, state: &PalwChainStateV2,
        policy: &SchedulePolicy, elapsed_ms: u64,
    ) -> io::Result<Option<Hash64>> {
        let candidate = native.palw_tb1_candidate_clock(parent)?;
        if candidate.0 != blue {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.preview_tx_at(native, parent, candidate, state, policy, elapsed_ms)
    }

    /// Use the exact child scores from the same selected generation as
    /// the authorization meter. A merge can skip over the evidence fence.
    pub fn preview_tx_at(
        &self, native: &dyn ConsensusApi, parent: Hash64, (blue, daa): (u64, u64), state: &PalwChainStateV2,
        policy: &SchedulePolicy, elapsed_ms: u64,
    ) -> io::Result<Option<Hash64>> {
        if state.last_point().is_none_or(|p| p.block != parent || p.blue_score >= blue || p.daa_score > daa) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let f = &self.freeze;
        if reserve_tag(policy.allocation_policy) != RESERVE_V2 || !matches_carrier_policy(f, policy) {
            return Err(invalid("TX reservation differs from selected policy"));
        }
        if !state.has_schedule_anchor(policy.plan_anchor) || !self.available_on(state, policy, elapsed_ms) {
            return Ok(None);
        }
        let Some(plan) = SchedulePlan::read(native, policy, parent, f.generation, f.round)? else { return Ok(None) };
        let timing = plan.timing();
        if !freeze_window(blue, timing.ready_through, timing.release_from) {
            return Ok(None);
        }
        if policy.selected_market_calendar(state)? {
            // Never quote a paid freeze for an empty/overfull calendar or a
            // cancelled child under another reservation id. Recheck when mined.
            if self.credits.is_empty() || self.credits.len() > policy.max_reservation_changes as usize {
                return Ok(None);
            }
            Self::decode(&self.payload()?, policy)?;
            if !market_evidence_live(&plan, daa)
                || !self.market_children_unused(state)
                || !policy.market_inventory_fits(self.credits.len(), &eligible_slots(native, parent, state, f, policy)?)
            {
                return Ok(None);
            }
        }
        self.preview_plan(native, parent, blue, state, &plan)
    }

    fn market_children_unused(&self, state: &PalwChainStateV2) -> bool {
        self.credits.iter().all(|(work, _)| !state.exec_credit_terminal(*work) && state.exec_credit_hold(*work).is_none())
    }

    fn available_on(&self, state: &PalwChainStateV2, policy: &SchedulePolicy, elapsed_ms: u64) -> bool {
        let Ok(calendar) = state.tb1_effective_schedule(policy) else {return false};
        let Some(control) = calendar.control_slot(elapsed_ms) else { return false };
        state.exec_slot_cursor().is_some_and(|closed| control > closed)
            && calendar.reservation_lead_fits(control, elapsed_ms, self.freeze.first_slot)
            && self.reservation_unused_on(state)
    }

    /// The offline handoff can check permanent locks before a control
    /// slot opens. Releasing a hold does not erase its original use.
    pub fn reservation_unused_on(&self, state: &PalwChainStateV2) -> bool {
        let Some(route) = state.kernel_route.as_ref() else { return false };
        let f = &self.freeze;
        let seal = [super::ROUND_FREEZE, &f.generation.to_be_bytes(), &f.round.to_be_bytes()].concat();
        !route.aux.contains_key(&(TABLE, seal))
            && self.credits.iter().all(|(work, _)| {
                let lock = [super::LOCK, work.as_byte_slice(), f.reservation.as_byte_slice()].concat();
                !route.aux.contains_key(&(TABLE, lock))
            })
    }
}

fn market_evidence_live(plan: &SchedulePlan, accepting_daa: u64) -> bool {
    accepting_daa < plan.evidence_until_exclusive_daa()
}

fn freeze_window(blue: u64, ready_through: u64, release_from: u64) -> bool {
    blue >= ready_through && release_from.saturating_sub(blue) >= ScheduleTimingPlan::MIN_FREEZE_SPAN
}

/// The approved 64-slot mask withholds Court/control slots. Earlier freezes on
/// this branch keep their calendar even when one assigned permit is cancelled.
pub fn eligible_slots(
    native: &dyn ConsensusApi,
    parent: Hash64,
    state: &PalwChainStateV2,
    freeze: &ScheduleFreeze,
    policy: &SchedulePolicy,
) -> io::Result<Vec<u64>> {
    if !matches_carrier_policy(freeze, policy)
        || policy.exec_slot_mask == 0
        || policy.exec_slot_mask == u64::MAX
        || state.last_point().is_none_or(|point| point.block != parent)
        || freeze.end_slot_exclusive - freeze.first_slot > policy.schedule_partition.0[5] / 8
    {
        return Err(invalid("invalid protected SCHEDULE slot range"));
    }
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("missing selected SCHEDULE state"))?;
    let calendar=state.tb1_effective_schedule(policy)?;
    let mut occupied = BTreeSet::new();
    for plan in SchedulePlan::read_all(native, policy, parent)? {
        let round = plan.round();
        if let Some(raw) = route.aux.get(&(TABLE, inventory_key(round.generation, round.round))) {
            let prior: super::FrozenInventory = borsh::from_slice(raw)?;
            occupied.extend(prior.eligible_slots.into_iter().filter(|s| (freeze.first_slot..freeze.end_slot_exclusive).contains(s)));
        }
    }
    Ok((freeze.first_slot..freeze.end_slot_exclusive)
        .filter(|s| calendar.exec_slot(*s) && !occupied.contains(s))
        .collect())
}

pub fn terminal_payload(
    cancel: bool,
    network: Hash64,
    generation: u64,
    work: Hash64,
    reservation: Option<Hash64>,
) -> io::Result<Vec<u8>> {
    let mut bytes = if cancel { CANCEL } else { RELEASE }.to_vec();
    (network, generation, work, reservation).serialize(&mut bytes)?;
    Ok(bytes)
}

/// All four openings are unsigned. The fee inputs and the actual paid
/// reservation's retained enrollment reads are accounted for separately.
pub(crate) fn check_authorization_shape(payload: &[u8]) -> io::Result<()> {
    let (tag, rest) = payload.split_first_chunk::<8>().ok_or_else(|| invalid("missing SCHEDULE control"))?;
    match tag {
        RESERVE | RESERVE_V2 => {
            let freeze = ReserveOpening::scan(rest, u32::MAX, None)?;
            if tag != reserve_tag(freeze.allocation_policy) {
                return Err(invalid("wrong SCHEDULE reservation version"));
            }
        }
        RELEASE | CANCEL => {
            borsh::from_slice::<(Hash64, u64, Hash64, Option<Hash64>)>(rest)?;
        }
        _ => return Err(invalid("unknown SCHEDULE control")),
    }
    Ok(())
}

pub fn is_control(tx: &Transaction) -> bool {
    tx.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        && [RESERVE, RESERVE_V2, RELEASE, CANCEL].iter().any(|tag| tx.payload.starts_with(tag.as_slice()))
}

impl super::AcceptedCarrier {
    /// Apply only the accepting candidate's paid UTXO entries, in native order.
    /// A stale or overlapping instruction pays its native fee and changes no reservation.
    #[allow(clippy::too_many_arguments)]
    pub fn admit_paid_control(
        &mut self,
        native: &dyn ConsensusApi,
        point: &crate::palw_state_v2::PalwBlockContextV2,
        state: &PalwChainStateV2,
        policy: &SchedulePolicy,
        tx: &Transaction,
        available_fee: u64,
        cut: Option<u64>,
        mut unspent: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
    ) -> io::Result<()> {
        if !self.is_schedule_control(policy) || !is_control(tx) || available_fee == 0 || self.block != point.block {
            return Ok(());
        }
        // An anchor may be a future block or belong to another branch.
        // Its absence from the accepting state does not hold native progress.
        if tx.payload.starts_with(reserve_tag(policy.allocation_policy)) && !state.has_schedule_anchor(policy.plan_anchor) {
            return Ok(());
        }
        let market = policy.selected_market_calendar(state)?;
        if market && state.tb1_effective_schedule(policy)?.control_slot(self.carrier.rate_clock_ms) != Some(self.carrier.global_slot) {
            return Ok(());
        }
        let additions = match changes(native, self.parent, point, tx, state, policy, market.then_some(self.inclusion_window()), &mut unspent) {
            Ok(changes) => changes,
            Err(e) if matches!(e.kind(), io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidInput) => {
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        for change in &additions {
            if let super::ReservationChange::Freeze { work, hold } = change {
                let Some(route) = state.kernel_route.as_ref() else { return Ok(()) };
                let lock = [super::LOCK, work.as_byte_slice(), hold.freeze.reservation.as_byte_slice()].concat();
                if state.active_permit(*work, hold.purpose, policy, point.daa_score, cut).is_err()
                    || state.exec_credit_hold(*work).is_some()
                    || !super::future_schedule(hold.freeze.first_slot, &self.carrier, policy.publication_lead_slots)
                    || route.aux.contains_key(&(TABLE, hold.round_key()))
                    || route.aux.contains_key(&(TABLE, lock))
                {
                    return Ok(());
                }
            }
        }
        let work_of = |change: &ReservationChange| match change {
            ReservationChange::Freeze { work, .. }
            | ReservationChange::Release { work, .. }
            | ReservationChange::Cancel { work, .. }
            | ReservationChange::CancelIssued { work } => Some(*work),
            ReservationChange::EligibleSlots { .. } => None,
        };
        let seen: BTreeSet<_> = self.changes.iter().filter_map(work_of).collect();
        if additions.iter().filter_map(work_of).any(|work| seen.contains(&work)) {
            return Ok(());
        }
        let current = self.changes.len();
        self.changes.extend(additions);
        if !super::within_change_limit(&self.changes, policy)
            || super::verify_freeze_sets(&self.changes).is_err()
            || super::frozen_inventories(&self.changes, policy.max_schedule_slots).is_err()
        {
            self.changes.truncate(current);
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn changes(
    native: &dyn ConsensusApi,
    parent: Hash64,
    point: &crate::palw_state_v2::PalwBlockContextV2,
    tx: &Transaction,
    state: &PalwChainStateV2,
    policy: &SchedulePolicy,
    market: Option<super::InclusionWindow>,
    unspent: &mut impl FnMut(&crate::tx::TransactionOutpoint) -> Option<u64>,
) -> io::Result<Vec<ReservationChange>> {
    let mut out = Vec::new();
    let mut works = BTreeSet::new();
    {
        let packet = &tx.payload;
        let reserve = packet.starts_with(reserve_tag(policy.allocation_policy));
        let cancel = packet.starts_with(CANCEL);
        if !reserve && !cancel && !packet.starts_with(RELEASE) {
            return Ok(out);
        }
        if tx.inputs.is_empty() || state.last_point().is_none_or(|point| point.block != parent) {
            return Err(invalid("missing funded SCHEDULE control or parent state"));
        }
        if reserve {
            let opening = ReserveOpening::decode(packet, policy)?;
            if works.len().saturating_add(opening.credits.len()) > policy.max_reservation_changes as usize {
                return Err(invalid("duplicate or excessive SCHEDULE reservations"));
            }
            let plan = SchedulePlan::read(native, policy, parent, opening.freeze.generation, opening.freeze.round)?
                .ok_or_else(|| invalid("missing approved reservation plan"))?;
            if let Some(window) = market {
                if !market_evidence_live(&plan, point.daa_score)
                    || !state.tb1_effective_schedule(policy)?.market_freeze_fits(window.accepting_slot, window.rate_clock_ms, opening.freeze.first_slot)
                {
                    return Err(invalid("SCHEDULE cannot fit the next protected publication turn"));
                }
            }
            opening.validate_plan(native, parent, point.blue_score, state, &plan)?;
            if !plan.check_backing(state, unspent)? {
                return Err(invalid("unfunded SCHEDULE common duty"));
            }
            let f = opening.freeze;
            let slots = eligible_slots(native, parent, state, &f, policy)?;
            if slots.len() < opening.credits.len() || market.is_some() && !policy.market_inventory_fits(opening.credits.len(), &slots) {
                return Err(invalid("too few eligible SCHEDULE slots"));
            }
            out.push(ReservationChange::EligibleSlots { generation: f.generation, round: f.round, reservation: f.reservation, slots });
            for (work, purpose) in opening.credits {
                if !works.insert(work) {
                    return Err(invalid("duplicate SCHEDULE credit change"));
                }
                out.push(ReservationChange::Freeze {
                    work,
                    hold: CreditHold { freeze: f.clone(), freeze_block: point.block, purpose },
                });
            }
        } else {
            let (network, generation, work, reservation): (Hash64, u64, Hash64, Option<Hash64>) = borsh::from_slice(&packet[8..])?;
            let route = state.kernel_route.as_ref().ok_or_else(|| invalid("missing EXEC ledger"))?;
            if generation != policy.generation
                || route.header.policy.network_domain != network.as_bytes()
                || works.len() >= policy.max_reservation_changes as usize
                || !works.insert(work)
            {
                return Err(invalid("invalid EXEC terminal control coordinates"));
            }
            let hold = state.exec_credit_hold(work);
            if reservation != hold.as_ref().map(|h| h.freeze.reservation) {
                return Err(invalid("EXEC terminal reservation changed"));
            }
            if cancel {
                // Unreserved children are invalidated by the shared budget.
                // They have no retained hold to erase or individual stock to spend.
                if hold.is_none() && super::tx_budget::child(route,work).is_some() {
                    return Err(invalid("unreserved EXEC_TX child has no terminal row"));
                }
                if !matches!(
                    state.exec_credit_state(work, point.daa_score),
                    Some(ExecCreditLifecycleStateV1::Expired | ExecCreditLifecycleStateV1::Invalidated)
                ) || state.exec_credit_terminal(work)
                {
                    return Err(invalid("credit lacks a terminal cancellation cause"));
                }
                out.push(match hold {
                    Some(hold) => ReservationChange::Cancel { work, hold },
                    None => ReservationChange::CancelIssued { work },
                });
            } else {
                let hold = hold.ok_or_else(|| invalid("EXEC release has no reservation"))?;
                if state.exec_slot_cursor().is_none_or(|slot| slot < hold.freeze.end_slot_exclusive) {
                    return Err(invalid("reserved EXEC slots still pending"));
                }
                out.push(ReservationChange::Release { work, hold });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy_id;

    #[test]
    fn tx_preview_uses_the_projected_blue_including_skips_and_the_last_six_positions() {
        let parent = 90;
        assert!(!freeze_window(parent + 1, 93, 100));
        assert!(freeze_window(93, 93, 100));
        assert!(freeze_window(94, 93, 100));
        assert!(!freeze_window(95, 93, 100));
        assert!(!freeze_window(u64::MAX, 93, 100));
    }

    #[test]
    fn tx_preview_checks_the_accepting_evidence_fence_and_requires_a_matching_child_clock() {
        struct Clock(Option<(u64, u64)>);
        impl ConsensusApi for Clock {
            fn palw_tb1_candidate_clock(&self, _: Hash64) -> io::Result<(u64, u64)> {
                self.0.ok_or_else(|| io::ErrorKind::WouldBlock.into())
            }
        }
        let (policy, plans) = SchedulePlan::two_publication_plans_for_tests();
        let plan = &plans[0];
        let until = plan.evidence_until_exclusive_daa();
        assert!(market_evidence_live(plan, until - 1));
        assert!(!market_evidence_live(plan, until));
        assert!(!market_evidence_live(plan, until + 3));
        let freeze = ScheduleFreeze {
            network: Hash64::from_u64_word(1), carrier_network: policy.carrier_network, policy_generation: policy.generation,
            generation: 2, round: 3, roster: Hash64::from_u64_word(4), purpose_domain: policy.purpose_domain,
            credit_set: Hash64::default(), reservation: Hash64::from_u64_word(7), allocation_policy: policy.allocation_policy,
            first_slot: 14, end_slot_exclusive: 24,
        };
        let opening = ReserveOpening::new(freeze, BTreeMap::from([(Hash64::from_u64_word(8), ExecPurpose::Transactions)]));
        for clock in [Clock(None), Clock(Some((94, until)))] {
            let preview = opening.preview_tx(&clock, Hash64::from_u64_word(9), 93, &PalwChainStateV2::genesis(), &policy, 8000);
            assert_eq!(preview.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
    }

    #[test]
    fn tx_preview_preserves_protected_calendar_and_original_locks_across_branch_changes() {
        use super::super::{CURSOR, LOCK, ROUND_FREEZE};
        let h = Hash64::from_u64_word;
        let (_, activation) = crate::palw_gc2::minimal_activation_v1::fixture();
        let policy = SchedulePolicy {
            exec_slot_mask: (1 << 9) | (1 << 10) | (1 << 11) | (1 << 14) | (1 << 16),
            permit_lifetime_slots: 4,
            publication_lead_slots: 2,
            allocation_policy: tx_policy_id(100, true).unwrap(),
            ..activation.schedule
        };
        let freeze = ScheduleFreeze {
            network: h(1), carrier_network: policy.carrier_network, policy_generation: policy.generation,
            generation: 2, round: 3, roster: h(4), purpose_domain: policy.purpose_domain,
            credit_set: h(5), reservation: h(6), allocation_policy: policy.allocation_policy,
            first_slot: 14, end_slot_exclusive: 24,
        };
        let permit = h(20);
        let mut opening = ReserveOpening::new(freeze, BTreeMap::from([(permit, ExecPurpose::Transactions)]));
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        let put = |state: &mut PalwChainStateV2, key, value| {
            state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key), value);
        };
        put(&mut state, CURSOR.to_vec(), borsh::to_vec(&7u64).unwrap());
        assert_eq!(policy.control_slot(11_999), Some(8));
        // The historical freeze check is intentionally less restrictive.
        // Do not fund this request: the next publication clock is 14.
        assert!(super::super::future_slots(14, 8, 11, policy.publication_lead_slots));
        assert!(!opening.available_on(&state, &policy, 11_999));
        opening.freeze.first_slot = 16;
        assert!(opening.available_on(&state, &policy, 11_999));
        // Freeze at 12 also permits publication at 13. Freeze at
        // 13 instead needs control 15 and a publication clock of 16.
        assert!(opening.available_on(&state, &policy, 12_000));
        assert!(!opening.available_on(&state, &policy, 13_000));
        let other = state.clone();
        put(&mut state, CURSOR.to_vec(), borsh::to_vec(&8u64).unwrap());
        assert!(!opening.available_on(&state, &policy, 11_999));
        let mut sealed = other.clone();
        put(&mut sealed, [ROUND_FREEZE, &2u64.to_be_bytes(), &3u64.to_be_bytes()].concat(), vec![1]);
        assert!(!opening.reservation_unused_on(&sealed));
        assert!(!opening.available_on(&sealed, &policy, 11_999));
        let mut released = other.clone();
        let lock = (h(7), 2u64, 3u64, ExecPurpose::Transactions);
        put(&mut released, [LOCK, permit.as_byte_slice(), h(6).as_byte_slice()].concat(), borsh::to_vec(&lock).unwrap());
        assert!(released.exec_credit_hold(permit).is_none());
        assert!(!opening.reservation_unused_on(&released));
        assert!(opening.reservation_unused_on(&other));
        let mut fresh = opening.clone();
        fresh.freeze.reservation = h(61);
        assert!(fresh.reservation_unused_on(&released));
        // A different reservation id cannot reactivate an empty TX child.
        // Only a branch without the selected terminal transition can quote it.
        let mut terminal = released.clone();
        for prefix in [super::super::VOID, super::super::USED] {
            let key = super::super::key(prefix, permit);
            put(&mut terminal, key.clone(), vec![1]);
            assert!(fresh.reservation_unused_on(&terminal));
            assert!(!fresh.market_children_unused(&terminal));
            terminal.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, key));
        }
        assert!(fresh.market_children_unused(&other));
        assert!(!opening.available_on(&released, &policy, 11_999));
        assert!(opening.available_on(&other, &policy, 11_999));
    }
}
