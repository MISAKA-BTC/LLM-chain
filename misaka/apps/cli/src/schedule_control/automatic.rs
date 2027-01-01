//! One invocation covers the configured finite list of approved rounds.
//! Only unsigned payloads cross into the holder's existing approved directory.
//! The holder repeats its native preview with the live UTXOs immediately
//! before entering its own authorization, fee, and signing journal.
use super::*;
use crate::{node::Ctx, paid_submission, wallet};
use kaspa_consensus_core::{
    palw_state_v2::{PalwChainStateV2, exec_carrier::tx_budget::{ReservablePermits, permit_budget_id}},
    palw_unified_carrier_and_eligibility_v1::{
        UAI1_CARRIER_SLOT_MS_V1,
        schedule::{SchedulePlan, allocation::tx_policy},
    },
};
use kaspa_rpc_core::api::rpc::RpcApi;
use misaka_palw_sdk::state_carriage_rpc::read_with_transport_retry;
use misaka_palw_remote::tb1_exposure::resident_authority::legacy::CommonFeePlanV1;
use std::{collections::BTreeSet, fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt, time::Duration};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    assignment: Hash64,
    count: u16,
    approved_ranges: Option<Vec<TxRange>>,
    #[serde(default)]
    following: Vec<Window>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Window {
    freeze: serde_json::Map<String, serde_json::Value>,
    count: u16,
    approved_ranges: Option<Vec<TxRange>>,
}

struct Target {
    freeze: ScheduleFreeze,
    count: usize,
    asserted: Option<Hash64>,
    exact: Option<ReserveOpening>,
}

// Recreate a previously approved set without searching subsets of a live
// inventory. Bound expansion by this window's validated count before
// computing any child IDs. Final admission still belongs to the holder.
fn exact_opening(
    target: &Target,
    ranges: Vec<TxRange>,
    policy: &SchedulePolicy,
) -> Result<ReserveOpening, CliError> {
    if ranges.is_empty() || ranges.len() > target.count
        || ranges.iter().try_fold(0usize, |n, r| n.checked_add(usize::from(r.end_exclusive.checked_sub(r.first)?)))
            != Some(target.count)
    {
        return Err(error("approved EXEC_TX ranges differ from the requested count"));
    }
    let mut members = BTreeMap::new();
    extend_tx_ranges(&mut members, ranges, policy)?;
    let opening = ReserveOpening::new(target.freeze.clone(), members);
    if target.asserted.is_some_and(|root| root != opening.freeze.credit_set) {
        return Err(error("approved EXEC_TX ranges differ from the asserted credit set"));
    }
    ReserveOpening::decode(&opening.payload().map_err(error)?, policy).map_err(error)
}

fn targets(
    mut settings: Settings,
    first: serde_json::Map<String, serde_json::Value>,
    policy: &SchedulePolicy,
) -> Result<Vec<Target>, CliError> {
    let (permits, _) = tx_policy(policy.allocation_policy).ok_or_else(|| error("automatic selection requires EXEC_TX v2"))?;
    if settings.following.len() >= policy.max_plan_entries as usize || settings.assignment == Hash64::default() {
        return Err(error("missing authority or excessive SCHEDULE windows"));
    }
    settings.following.insert(0, Window { freeze: first, count: settings.count, approved_ranges: settings.approved_ranges });
    let mut seen = BTreeSet::new();
    let mut claimed = BTreeSet::new();
    let mut out = Vec::new();
    for mut window in settings.following {
        let asserted = window.freeze.remove("credit_set").map(serde_json::from_value::<Hash64>).transpose().map_err(error)?;
        window.freeze.insert("credit_set".into(), serde_json::to_value(Hash64::default()).map_err(error)?);
        let f: ScheduleFreeze = serde_json::from_value(serde_json::Value::Object(window.freeze)).map_err(error)?;
        if window.count == 0
            || window.count > permits
            || u32::from(window.count) > policy.max_reservation_changes
            || !seen.insert((f.generation, f.round))
            || f.allocation_policy != policy.allocation_policy
            || f.purpose_domain != policy.purpose_domain
            || f.policy_generation != policy.generation
            || f.carrier_network != policy.carrier_network
            || f.reservation == Hash64::default()
            || f.first_slot >= f.end_slot_exclusive
            || f.end_slot_exclusive - f.first_slot > policy.max_schedule_slots
            || f.end_slot_exclusive - f.first_slot > policy.schedule_partition.0[5] / 8
            || (f.first_slot..f.end_slot_exclusive).filter(|&s| policy.exec_slot(s)).take(window.count as usize).count()
                != window.count as usize
        {
            return Err(error("automatic SCHEDULE window exceeds the adopted plan or protected capacity"));
        }
        let mut target = Target { freeze: f, count: window.count as usize, asserted, exact: None };
        if let Some(ranges) = window.approved_ranges {
            let opening = exact_opening(&target, ranges, policy)?;
            if opening.credits.iter().any(|&(id, _)| !claimed.insert(id)) {
                return Err(error("EXEC_TX child requested in multiple approved windows"));
            }
            target.exact = Some(opening);
        }
        out.push(target);
    }
    out.sort_by_key(|t| (t.freeze.first_slot, t.freeze.generation, t.freeze.round));
    Ok(out)
}

fn read_bounded(path: &Path, limit: usize) -> Result<Option<Vec<u8>>, CliError> {
    let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(error(e)),
    };
    if !file.metadata().map_err(error)?.is_file() {
        return Err(error("expected a regular holder file"));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes).map_err(error)?;
    if bytes.len() > limit {
        return Err(error("oversized holder file"));
    }
    Ok(Some(bytes))
}

// Use a single bounded fee snapshot per selected pass. Frozen or expired
// rounds do not need a new fee entry. A duplicate never becomes authority
// by overwriting the first row, even when both rows name the same input.
struct Fees(BTreeMap<String, Option<String>>);

impl Fees {
    fn check(&self, name: &str) -> CliResult {
        let row = self.0.get(name).ok_or_else(|| error("SCHEDULE packet has no configured fee authorization"))?;
        let outpoint = row.as_deref().ok_or_else(|| error("ambiguous SCHEDULE fee authority"))?;
        if outpoint != "service-income"
            && !outpoint.split_once(':').is_some_and(|(id, n)| id.parse::<Hash64>().is_ok() && n.parse::<u32>().is_ok())
        {
            return Err(error("invalid SCHEDULE fee authority"));
        }
        Ok(())
    }
}

fn read_fees(output: &Path, assignment: Hash64, genesis: Hash64) -> Result<Fees, CliError> {
    let base = output.parent().ok_or_else(|| error("missing holder directory"))?;
    let bytes = read_bounded(&base.join("common-fees.json"), 1 << 20)?.ok_or_else(|| error("missing configured common fee plan"))?;
    let mut plan: CommonFeePlanV1 = serde_json::from_slice(&bytes).map_err(error)?;
    if let Some(bytes) = read_bounded(&base.join("common-fees-next.json"), 1 << 20)? {
        let next: CommonFeePlanV1 = serde_json::from_slice(&bytes).map_err(error)?;
        if next.genesis != plan.genesis
            || next.maximum_fee_sompi != plan.maximum_fee_sompi
            || next.entries.len() <= plan.entries.len()
            || !next.entries.starts_with(&plan.entries)
        {
            return Err(error("SCHEDULE fee extension changes prior authority"));
        }
        plan = next;
    }
    if plan.genesis != genesis || plan.maximum_fee_sompi == 0 {
        return Err(error("invalid SCHEDULE fee plan"));
    }
    let mut rows = BTreeMap::new();
    for row in plan.entries.into_iter().filter(|e| e.assignment == assignment) {
        rows.entry(row.packet).and_modify(|authority| *authority = None).or_insert(Some(row.outpoint));
    }
    Ok(Fees(rows))
}

fn stage(path: &Path, packet: &[u8]) -> CliResult {
    if let Some(old) = read_bounded(path, packet.len())? {
        if old == packet {
            return Ok(());
        }
        return Err(error("existing reservation differs from the authorized opening"));
    }
    persist_new(path, |file| file.write_all(packet).map_err(error))
}

type Round = (u64, u64);

fn expired(plan: &SchedulePlan, daa: u64, blue: u64) -> bool {
    daa >= plan.evidence_until_exclusive_daa() || plan.timing().release_from.saturating_sub(blue) < 7
}

impl Target {
    // A recovered packet and a chain freeze must identify exactly the
    // same requested opening, even if the user omitted the credit root.
    fn check_opening(&self, opening: &ReserveOpening, intent: Hash64) -> CliResult {
        let mut expected = self.freeze.clone();
        expected.credit_set = opening.freeze.credit_set;
        if expected != opening.freeze
            || self.exact.as_ref().is_some_and(|exact| exact != opening)
            || self.asserted.is_some_and(|root| root != opening.freeze.credit_set)
            || opening.credits.len() != self.count
            || opening.credits.iter().any(|(_, p)| *p != ExecPurpose::Transactions)
            || opening.commitment().map_err(error)? != intent
        {
            return Err(error("reservation does not match this approved SCHEDULE round"));
        }
        Ok(())
    }
}

// Both paths share the same selected inventory and the same pending set.
// Keep expiry order for discovery and index approved children by source.
struct Inventory<'a> {
    ordered: &'a [(u64, Hash64, ReservablePermits)],
    by_budget: BTreeMap<Hash64, &'a ReservablePermits>,
}

impl<'a> Inventory<'a> {
    fn new(ordered: &'a [(u64, Hash64, ReservablePermits)]) -> Result<Self, CliError> {
        let by_budget: BTreeMap<_, _> = ordered.iter().map(|(_, id, free)| (*id, free)).collect();
        if by_budget.len() != ordered.len() {
            return Err(error("duplicate selected EXEC_TX source"));
        }
        Ok(Self { ordered, by_budget })
    }

    fn contains(&self, id: Hash64) -> bool {
        self.by_budget.get(&permit_budget_id(id)).is_some_and(|free| free.contains(id))
    }
}

/// With no ranges, discover one budget per window, earliest expiry first.
/// Never substitute a different child for a specified one.
fn select(
    target: &Target,
    intent: Hash64,
    policy: &SchedulePolicy,
    inventory: &Inventory<'_>,
    mut available: impl FnMut(Hash64) -> bool,
) -> Result<Option<ReserveOpening>, CliError> {
    if let Some(exact) = &target.exact {
        target.check_opening(exact, intent)?;
        let ready = exact.credits.iter().all(|&(id, _)| inventory.contains(id) && available(id));
        return Ok(ready.then(|| exact.clone()));
    }
    for (_, _, permits) in inventory.ordered {
        if permits.len() < target.count {
            continue;
        }
        let mut members = BTreeMap::new();
        for id in permits.iter() {
            if !available(id) {
                continue;
            }
            members.insert(id, ExecPurpose::Transactions);
            if members.len() == target.count {
                break;
            }
        }
        if members.len() != target.count {
            continue;
        }
        let opening = ReserveOpening::new(target.freeze.clone(), members);
        if target.asserted.is_some_and(|r| r != opening.freeze.credit_set) || opening.commitment().map_err(error)? != intent {
            continue;
        }
        return ReserveOpening::decode(&opening.payload().map_err(error)?, policy).map(Some).map_err(error);
    }
    Ok(None)
}

#[derive(Default)]
struct Prepared {
    packets: Vec<(String, Vec<u8>)>,
    awaiting_schedule: usize,
    expired: Vec<Round>,
    frozen: usize,
    recovered: usize,
    rechecking: Vec<Round>,
    awaiting_slots: Vec<Round>,
    awaiting_permits: Vec<Round>,
    awaiting_reservation: Vec<Round>,
}

// A previously staged file is immutable. Keep its slots and credits
// fenced even while the selected prefix temporarily cannot honor it.
fn recover(
    opening: &ReserveOpening,
    policy: &SchedulePolicy,
    occupied: &mut BTreeSet<u64>,
    pending: &mut BTreeSet<Hash64>,
    eligible: impl FnOnce() -> bool,
) -> bool {
    let f = &opening.freeze;
    let slots = (f.first_slot..f.end_slot_exclusive).filter(|&s| policy.exec_slot(s));
    let required = opening.credits.len();
    let ready = slots.clone().filter(|s| !occupied.contains(s)).take(required).count() == required
        && opening.credits.iter().all(|(id, _)| !pending.contains(id))
        && eligible();
    pending.extend(opening.credits.iter().map(|(id, _)| *id));
    occupied.extend(slots);
    ready
}

// A draft can wait for the next control if the retained cursor already
// closed this one. Use the earliest possible unclosed control as a lower
// bound only. The holder needs an actually open turn before funding it.
fn handoff_open(policy: &SchedulePolicy, clock_ms: u64, closed: Option<u64>, first: u64) -> bool {
    let Some(last) = closed else { return false };
    let control = policy.control_slot(clock_ms).filter(|&slot| slot > last).or_else(|| {
        let after = last.max(clock_ms / UAI1_CARRIER_SLOT_MS_V1);
        (1..=64).filter_map(|step| after.checked_add(step)).find(|&slot| !policy.exec_slot(slot))
    });
    control.is_some_and(|slot| policy.reservation_lead_fits(slot, clock_ms, first))
}

fn prepare(
    state: &PalwChainStateV2,
    observed_daa: u64,
    node: &wallet::NodeView,
    policy: &SchedulePolicy,
    assignment: Hash64,
    targets: &[Target],
    output: &Path,
) -> Result<Prepared, CliError> {
    let point = state.last_point().ok_or_else(|| error("missing selected SCHEDULE point"))?;
    let Some(contract) = state.gc2_minimal_contract().map_err(error)? else { return Ok(Prepared { awaiting_schedule: targets.len(), ..Default::default() }) };
    let profile = node.params.isolated_gc2_profile_at(point.daa_score).ok_or_else(|| error("missing selected GC2 profile"))?;
    state.check_gc2_protocol_profile(Some(profile)).map_err(error)?;
    if state.gc2_consensus_fault_receipt(profile.id()).map_err(error)?.is_some() {
        return Err(error("GC2 SafetyFault prevents automatic EXEC_TX reservations"));
    }
    if contract.schedule != *policy
        || node.params.palw_active_exec_schedule_at(point.daa_score).as_ref() != Some(policy)
        || node.params.palw_tx_profile_at(point.daa_score).is_none_or(|tx| !tx.matches_schedule(policy))
    {
        return Err(error("selected EXEC_TX profile differs from the reservation policy"));
    }
    let clock = state.selected_rate_clock_ms().map_err(error)?.ok_or_else(|| error("missing authenticated carrier clock"))?;
    let slot = clock / UAI1_CARRIER_SLOT_MS_V1;
    if !state.has_schedule_anchor(policy.plan_anchor) {
        if targets.iter().all(|t| slot >= t.freeze.first_slot) {
            return Err(error("SCHEDULE anchor absent through final window"));
        }
        return Ok(Prepared { awaiting_schedule: targets.len(), ..Default::default() });
    }
    let plans = SchedulePlan::read_retained(state, policy, &node.params).map_err(error)?;
    let plans: BTreeMap<Round, _> = plans.into_iter().map(|plan| {
        let r = plan.round();
        ((r.generation, r.round), plan)
    }).collect();
    let mut occupied = BTreeSet::new();
    let mut pending = BTreeSet::new();
    let mut frozen = BTreeSet::new();
    let requested: BTreeMap<Round, _> = targets.iter().map(|t| ((t.freeze.generation, t.freeze.round), t)).collect();
    for (&round, plan) in &plans {
        if let Some((at, freeze)) = state.schedule_evidence_freeze(round.0, round.1).map_err(error)? {
            let inventory =
                state.frozen_exec_inventory(&freeze, at).map_err(error)?.ok_or_else(|| error("missing SCHEDULE inventory"))?;
            if let Some(target) = requested.get(&round) {
                if plan.assignment() != assignment {
                    return Err(error("frozen SCHEDULE round belongs to another assignment"));
                }
                let old = ReserveOpening { freeze, credits: inventory.credits.into_iter().collect() };
                target.check_opening(&old, plan.reservation_intent())?;
                frozen.insert(round);
            }
            occupied.extend(inventory.eligible_slots);
        }
    }
    let reservable = |opening: &ReserveOpening| {
        opening.reservation_unused_on(state)
            && state.can_reserve_schedule(opening, policy, point.daa_score, node.params.palw_current_protocol_cut())
    };
    let mut result = Prepared { frozen: frozen.len(), ..Default::default() };
    let mut candidates = Vec::new();
    let mut fees = None;
    let max = policy.flow_cap.wire_bytes.min(node.params.max_block_mass as u64);
    // Recover every still-live handoff before allocating a single new slot.
    // On restart an earlier window may no longer see the same free permits
    // that were visible when a later packet was placed in the holder inbox.
    for target in targets {
        let f = &target.freeze;
        let round = (f.generation, f.round);
        if frozen.contains(&round) {
            // Frozen inventory was checked above. Do not require retired
            // seats or new fee authority for a historical reservation.
            continue;
        }
        // Never infer that a fee input was released or rewrite an old
        // packet. This only excludes a missed *local* handoff from the
        // prospective calendar. Native freezes above remain authoritative.
        if !handoff_open(policy, clock, state.exec_slot_cursor(), f.first_slot) {
            result.expired.push(round);
            continue;
        }
        let plan = plans.get(&round).ok_or_else(|| error("missing selected SCHEDULE plan"))?;
        if expired(plan, point.daa_score, point.blue_score) {
            result.expired.push(round);
            continue;
        }
        if plan.assignment() != assignment || plan.round().network != f.network || plan.round().roster != f.roster {
            return Err(error("SCHEDULE plan has a different seat authority"));
        }
        // Same four-seat enrollment, channel independence, duty term
        // and partition checks as the native reader. Live anchor and UTXO
        // checks remain with the holder before it can authorize a fee.
        plan.roster_keys(state).map_err(error)?;
        let intent = plan.reservation_intent();
        if let Some(exact) = &target.exact {
            target.check_opening(exact, intent)?;
        }
        let name = format!("reservation-{intent}.packet");
        if fees.is_none() {
            fees = Some(read_fees(output, assignment, node.params.genesis.hash)?);
        }
        fees.as_ref().ok_or_else(|| error("missing fee snapshot"))?.check(&name)?;
        if let Some(raw) = read_bounded(&output.join(&name), usize::try_from(max).map_err(error)?)? {
            let old = ReserveOpening::decode(&raw, policy).map_err(error)?;
            target.check_opening(&old, intent)?;
            if recover(&old, policy, &mut occupied, &mut pending, || reservable(&old)) {
                result.recovered += 1;
            } else {
                result.rechecking.push(round);
            }
            continue;
        }
        candidates.push((target, intent, name));
    }
    if candidates.is_empty() {
        return Ok(result);
    }
    // Frozen windows and existing packets above retain the original
    // checks. Only prospective handoffs need capacity for a new cut.
    kaspa_consensus_core::pq_accounts::auth_limits::check_schedule_creation(&node.params, observed_daa).map_err(error)?;
    let budgets = state.reservable_exec_tx_permits(policy, node.params.palw_current_protocol_cut()).map_err(error)?;
    let inventory = Inventory::new(&budgets)?;
    // Exact commitments for a later live round constrain discovery in
    // earlier rounds too. Do not allocate its still-free siblings while
    // one child is temporarily unavailable. This hint expires with the
    // local request and never constitutes a ledger lock.
    let named: BTreeSet<_> = candidates.iter()
        .filter_map(|(target, _, _)| target.exact.as_ref())
        .flat_map(|opening| opening.credits.iter().map(|&(id, _)| id))
        .collect();
    for (target, intent, name) in candidates {
        let f = &target.freeze;
        let slots = (f.first_slot..f.end_slot_exclusive).filter(|&s| policy.exec_slot(s));
        if slots.clone().filter(|s| !occupied.contains(s)).take(target.count).count() != target.count {
            // A preceding pending packet may expire, or a reorg may
            // change this branch's frozen inventory. Keep this target
            // pending only until its own original publication cut.
            result.awaiting_slots.push((f.generation, f.round));
            continue;
        }
        let available = |id| !pending.contains(&id) && (target.exact.is_some() || !named.contains(&id));
        let Some(opening) = select(target, intent, policy, &inventory, available)? else {
            result.awaiting_permits.push((f.generation, f.round));
            continue;
        };
        if !reservable(&opening) {
            result.awaiting_reservation.push((f.generation, f.round));
            continue;
        }
        let packet = opening.payload().map_err(error)?;
        if packet.len() as u64 > max {
            return Err(error("reservation exceeds the configured holder wire limit"));
        }
        pending.extend(opening.credits.into_iter().map(|(id, _)| id));
        occupied.extend(slots);
        result.packets.push((name, packet));
    }
    Ok(result)
}

async fn selected_tip(node: &wallet::NodeView) -> Result<Hash64, CliError> {
    Ok(read_with_transport_retry(|| node.client.get_block_dag_info()).await.map_err(error)?.sink)
}

pub(super) async fn run(
    ctx: &Ctx,
    settings: Settings,
    first: serde_json::Map<String, serde_json::Value>,
    policy: SchedulePolicy,
    output: &Path,
) -> CliResult {
    let assignment = settings.assignment;
    let targets = targets(settings, first, &policy)?;
    let output = output.canonicalize().map_err(error)?;
    if output.file_name().and_then(|n| n.to_str()) != Some(format!("approved-{assignment}").as_str()) || !output.is_dir() {
        return Err(error("automatic output must be the holder's existing approved-ASSIGNMENT directory"));
    }
    let node = wallet::connect(ctx).await?;
    if ctx.palw_drill_genesis_salt.is_some()
        || node.params.palw_winner_schedule_policy() != Some(policy)
        || node.params.palw_tx_profile_at(policy.activation_daa).is_none_or(|tx| !tx.matches_schedule(&policy))
    {
        return Err(error("automatic EXEC_TX selection requires the adopted schedule and matching transaction profile"));
    }
    paid_submission::check_paid_profile(&node).await?;
    let mut previous = None;
    loop {
        let tip = selected_tip(&node).await?;
        if previous != Some(tip) {
            let observed = paid_submission::selected_carriage(&node, tip).await.and_then(|(view, head)| {
                let prepared = prepare(&view.state, head.daa_score, &node, &policy, assignment, &targets, &output)?;
                Ok((view.parent, prepared))
            });
            // If the pinned view disappeared during acquisition, discard
            // its result entirely. A failure on a stable view is fatal.
            if selected_tip(&node).await? == tip {
                let (parent, Prepared {
                    packets, awaiting_schedule, expired, frozen, recovered, rechecking,
                    awaiting_slots, awaiting_permits, awaiting_reservation,
                }) = observed?;
                let waiting = awaiting_schedule + rechecking.len() + awaiting_slots.len() + awaiting_permits.len() + awaiting_reservation.len();
                let staged = packets.len();
                if waiting + expired.len() + frozen + recovered + staged != targets.len() {
                    return Err(error("incomplete SCHEDULE window accounting"));
                }
                for (name, packet) in packets {
                    stage(&output.join(&name), &packet)?;
                    println!(
                        "{}",
                        serde_json::json!({"status":"staged","selectedParent":parent,"packet":name,
                        "assignment":assignment,"payloadBytes":packet.len(),"signatures":0})
                    );
                }
                if waiting != 0 {
                    println!("{}", serde_json::json!({"status":"handoffWaiting","selectedParent":parent,
                        "waiting":waiting,"recheckingRounds":rechecking,"frozen":frozen,
                        "awaitingSchedule":awaiting_schedule,"awaitingSlots":awaiting_slots,
                        "awaitingPermits":awaiting_permits,"awaitingReservation":awaiting_reservation,
                        "staged":staged,"recovered":recovered,"signatures":0}));
                }
                if waiting == 0 {
                    let status = if expired.is_empty() { "handoffComplete" }
                        else if expired.len() == targets.len() { "handoffExpired" } else { "handoffPartial" };
                    println!(
                        "{}",
                        serde_json::json!({"status":status,"windows":targets.len(),"selectedParent":parent,
                            "expiredRounds":expired,"handedOffOrFrozen":staged+recovered+frozen,
                            "staged":staged,"recovered":recovered,"frozen":frozen,"signatures":0})
                    );
                    return Ok(());
                }
                previous = Some(tip);
            } else {
                previous = None;
            }
        }
        tokio::time::sleep(Duration::from_millis(UAI1_CARRIER_SLOT_MS_V1)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_state_v2::exec_carrier::tx_budget::permit_id;
    use kaspa_consensus_core::{
        palw_claim_admission_difficulty_v1::Cad1FlowVectorV1,
        palw_tb1::stage_capacity::Resources,
        palw_unified_carrier_and_eligibility_v1::schedule::{NativeRateClockPolicy, allocation::tx_policy_id, meter::CarrierMeter},
    };

    fn window() -> (SchedulePolicy, Target, ReserveOpening) {
        let h = Hash64::from_u64_word;
        let row = Cad1FlowVectorV1::from_array([1; 10]);
        let allocation = tx_policy_id(100, true).unwrap();
        let policy = SchedulePolicy {
            carrier_meter: CarrierMeter { block: row, byte: row, compute_mass: row, transient_mass: row, lifecycle: row },
            rate_clock: NativeRateClockPolicy::SelectedPrefixMonotonicV2 { origin_ms: 0 },
            history_blocks: 2,
            history_bytes_per_block: 8192,
            activation_daa: 1,
            generation: 2,
            purpose_domain: h(1),
            allocation_policy: allocation,
            plan_anchor: h(2),
            max_plan_entries: 4,
            schedule_partition: Resources([1, 1, 1, 1, 1, 1_048_576]),
            credit_lifetime_daa: 100,
            permit_lifetime_slots: 2,
            publication_lead_slots: 1,
            exec_slot_mask: 0x5555_5555_5555_5555,
            max_schedule_slots: 32,
            max_reservation_changes: 8,
            carrier_network: [1; 32],
            flow_cap: Cad1FlowVectorV1::from_array([100000; 10]),
        };
        let freeze = ScheduleFreeze {
            network: h(3),
            carrier_network: [1; 32],
            policy_generation: 2,
            generation: 1,
            round: 3,
            roster: h(4),
            purpose_domain: h(1),
            credit_set: Hash64::default(),
            reservation: h(5),
            allocation_policy: allocation,
            first_slot: 200,
            end_slot_exclusive: 212,
        };
        let budget = Hash64::from_bytes([0xff; 64]);
        let id = |index| permit_id(budget, index, allocation).unwrap();
        let expected =
            ReserveOpening::new(freeze.clone(), [0, 2, 3].map(|i| (id(i), ExecPurpose::Transactions)).into_iter().collect());
        (policy, Target { freeze, count: 3, asserted: None, exact: None }, expected)
    }

    #[test]
    fn handoff_waits_only_if_freeze_and_publication_can_both_fit() {
        let (mut policy, _, _) = window();
        let width = UAI1_CARRIER_SLOT_MS_V1;
        policy.publication_lead_slots = 3;
        assert_eq!(policy.control_slot(12 * width), Some(11));
        // Freeze at 11, publish at 13 on a clock of at least 14.
        assert!(!handoff_open(&policy, 12 * width, Some(10), 15));
        assert!(!handoff_open(&policy, 12 * width, Some(10), 16));
        assert!(handoff_open(&policy, 12 * width, Some(10), 17));
        // A closed 11 delays the earliest freeze to 13 and clock to 16.
        assert!(!handoff_open(&policy, 12 * width, Some(11), 18));
        assert!(handoff_open(&policy, 12 * width, Some(11), 19));
        assert!(!handoff_open(&policy, 12 * width, None, 19));
        assert!(!handoff_open(&policy, 13 * width, Some(13), 20));
        assert!(handoff_open(&policy, 13 * width, Some(13), 21));
        policy.publication_lead_slots = 0;
        assert!(!handoff_open(&policy, 12 * width, Some(10), 13));
        assert!(handoff_open(&policy, 12 * width, Some(10), 14));
        policy.publication_lead_slots = u64::MAX;
        assert!(!handoff_open(&policy, 12 * width, Some(10), u64::MAX));
        assert!(!handoff_open(&policy, 12 * width, Some(u64::MAX), u64::MAX));
    }

    #[test]
    fn recovery_checks_frozen_count_intent_purpose_and_optional_root() {
        let (_, mut target, expected) = window();
        let intent = expected.commitment().unwrap();
        target.check_opening(&expected, intent).unwrap();
        assert!(target.check_opening(&expected, Hash64::default()).is_err());
        target.count += 1;
        assert!(target.check_opening(&expected, intent).is_err());
        target.count -= 1;
        target.asserted = Some(Hash64::default());
        assert!(target.check_opening(&expected, intent).is_err());
        target.asserted = None;
        let slice = ReserveOpening::new(target.freeze.clone(), expected.credits.iter()
            .map(|&(id, _)| (id, ExecPurpose::Slice)).collect());
        assert!(target.check_opening(&slice, slice.commitment().unwrap()).is_err());
    }

    #[test]
    fn stale_file_fences_its_original_children_without_blocking_unrelated_windows() {
        let (policy, _, opening) = window();
        let mut occupied = BTreeSet::new();
        let mut pending = BTreeSet::new();
        assert!(!recover(&opening, &policy, &mut occupied, &mut pending, || false));
        assert_eq!(occupied, BTreeSet::from([200, 202, 204, 206, 208, 210]));
        assert_eq!(pending.len(), 3);

        let mut next = opening.freeze.clone();
        next.round += 1;
        next.first_slot += 12;
        next.end_slot_exclusive += 12;
        let conflict = ReserveOpening::new(next.clone(), opening.credits.iter().copied().collect());
        let mut independent = occupied.clone();
        let mut credits = pending.clone();
        assert!(!recover(&conflict, &policy, &mut independent, &mut credits, || panic!("duplicate credit")));
        let budget = Hash64::from_bytes([0xff; 64]);
        let fresh = ReserveOpening::new(next, [4, 5, 6].map(|index|
            (permit_id(budget, index, policy.allocation_policy).unwrap(), ExecPurpose::Transactions)).into_iter().collect());
        assert!(recover(&fresh, &policy, &mut occupied, &mut pending, || true));
        assert_eq!(pending.len(), 6);
        // A different selected view can either remove four of six slots
        // or restore the entire original range without changing the file.
        let mut partial = BTreeSet::from([200, 202, 204, 206]);
        assert!(!recover(&opening, &policy, &mut partial, &mut BTreeSet::new(), || panic!("insufficient slots")));
        assert!(recover(&opening, &policy, &mut BTreeSet::new(), &mut BTreeSet::new(), || true));
    }

    #[test]
    fn automatic_tx_selection_skips_spent_indices_and_cannot_replace_the_approved_set() {
        let (policy, target, expected) = window();
        let h = Hash64::from_u64_word;
        let budget = Hash64::from_bytes([0xff; 64]);
        let id = |index| permit_id(budget, index, policy.allocation_policy).unwrap();
        let intent = expected.commitment().unwrap();
        let rows = [(10, budget, ReservablePermits::from_ids(budget, (0..100).map(id)).unwrap())];
        let sources = Inventory::new(&rows).unwrap();
        assert_eq!(select(&target, intent, &policy, &sources, |p| p != id(1)).unwrap(), Some(expected));
        assert!(select(&target, intent, &policy, &sources, |_| true).unwrap().is_none());
        assert!(select(&target, intent, &policy, &sources, |_| false).unwrap().is_none());
        assert!(select(&target, h(77), &policy, &sources, |p| p != id(1)).unwrap().is_none());
    }

    fn range(budget: Hash64, first: u16, end_exclusive: u16) -> TxRange {
        TxRange { budget, first, end_exclusive }
    }

    fn freeze_fields(freeze: &ScheduleFreeze) -> serde_json::Map<String, serde_json::Value> {
        let mut fields = serde_json::to_value(freeze).unwrap().as_object().unwrap().clone();
        fields.remove("credit_set");
        fields
    }

    #[test]
    fn restored_lower_index_does_not_change_the_approved_set() {
        let (policy, mut target, expected) = window();
        let budget = Hash64::from_bytes([0xff; 64]);
        let id = |n| permit_id(budget, n, policy.allocation_policy).unwrap();
        let intent = expected.commitment().unwrap();
        let rows = [(30, budget, ReservablePermits::from_ids(budget, (0..5).map(id)).unwrap())];
        let inventory = Inventory::new(&rows).unwrap();
        target.exact = Some(exact_opening(&target, vec![range(budget, 2, 4), range(budget, 0, 1)], &policy).unwrap());
        assert_eq!(select(&target, intent, &policy, &inventory, |_| true).unwrap(), Some(expected.clone()));
        assert!(select(&target, intent, &policy, &inventory, |p| p != id(2)).unwrap().is_none());
        assert!(select(&target, Hash64::default(), &policy, &inventory, |_| true).is_err());
        let other = exact_opening(&target, vec![range(budget, 0, 3)], &policy).unwrap();
        assert!(target.check_opening(&other, other.commitment().unwrap()).is_err());
        target.check_opening(&expected, intent).unwrap();
    }

    #[test]
    fn multi_source_replay_matches_the_offline_packet_and_waits_for_every_child() {
        let (policy, target, _) = window();
        let a = Hash64::from_bytes([0xff; 64]);
        let mut other = a.as_bytes();
        other[0] = 0;
        let b = Hash64::from_bytes(other);
        let fields = freeze_fields(&target.freeze);
        let approved = opening(Request {
            freeze: fields.clone(),
            credits: vec![],
            tx_budgets: vec![range(a, 7, 9), range(b, 99, 100)],
            automatic: None,
        }, &policy).unwrap();
        let settings: Settings = serde_json::from_value(serde_json::json!({
            "assignment":a, "count":3, "approved_ranges":[
                {"budget":b,"first":99,"end_exclusive":100},
                {"budget":a,"first":7,"end_exclusive":9}
            ]
        })).unwrap();
        let targets = targets(settings, fields, &policy).unwrap();
        let rows = [
            (10, a, ReservablePermits::from_ids(a, (0..9).map(|n| permit_id(a, n, policy.allocation_policy).unwrap())).unwrap()),
            (20, b, ReservablePermits::from_ids(b, [permit_id(b, 99, policy.allocation_policy).unwrap()]).unwrap()),
        ];
        let intent = approved.commitment().unwrap();
        let chosen = |items: &[(u64, Hash64, ReservablePermits)]| {
            select(&targets[0], intent, &policy, &Inventory::new(items).unwrap(), |_| true).unwrap()
        };
        assert!(chosen(&rows[..1]).is_none());
        assert!(chosen(&rows[1..]).is_none());
        assert_eq!(chosen(&rows).unwrap().payload().unwrap(), approved.payload().unwrap());
        assert!(Inventory::new(&[rows[0].clone(), rows[0].clone()]).is_err());
    }

    #[test]
    fn ranges_reject_overlap_invalid_count_source_and_fanout_before_handoff() {
        let (policy, mut target, _) = window();
        let b = Hash64::from_bytes([0xff; 64]);
        for ranges in [
            vec![],
            vec![range(b, 0, 2), range(b, 1, 2)],
            vec![range(b, 0, 2)],
            vec![range(b, 0, 3), range(b, 9, 9)],
            vec![range(b, 2, 1)],
            vec![range(b, 98, 101)],
            vec![range(Hash64::default(), 0, 3)],
        ] {
            assert!(exact_opening(&target, ranges, &policy).is_err());
        }
        target.asserted = Some(Hash64::default());
        assert!(exact_opening(&target, vec![range(b, 0, 3)], &policy).is_err());
    }

    #[test]
    fn following_windows_cannot_commit_the_same_child_twice() {
        let (policy, target, _) = window();
        let b = Hash64::from_bytes([0xff; 64]);
        let mut second = target.freeze.clone();
        second.round += 1;
        second.first_slot += 12;
        second.end_slot_exclusive += 12;
        let settings = |first| Settings {
            assignment: b,
            count: 3,
            approved_ranges: Some(vec![range(b, 0, 3)]),
            following: vec![Window {
                freeze: freeze_fields(&second), count: 1, approved_ranges: Some(vec![range(b, first, first + 1)]),
            }],
        };
        assert!(targets(settings(2), freeze_fields(&target.freeze), &policy).is_err());
        assert_eq!(targets(settings(3), freeze_fields(&target.freeze), &policy).unwrap().len(), 2);
    }

    #[test]
    fn fee_snapshot_preserves_the_original_authority_and_rejects_duplicate_extensions() {
        let dir = tempfile::tempdir().unwrap();
        let approved = dir.path().join("approved");
        let a = Hash64::from_u64_word(1);
        let row = serde_json::json!({"assignment":a,"packet":"one","outpoint":"service-income"});
        let plan = |entries: Vec<serde_json::Value>| serde_json::to_vec(&serde_json::json!({
            "genesis":a,"maximum_fee_sompi":1,"entries":entries
        })).unwrap();
        std::fs::write(dir.path().join("common-fees.json"), plan(vec![row.clone()])).unwrap();
        let initial = read_fees(&approved, a, a).unwrap();
        let mut other = row.clone();
        other["packet"] = serde_json::json!("two");
        let next = dir.path().join("common-fees-next.json");
        std::fs::write(&next, plan(vec![row.clone(), other.clone()])).unwrap();
        let extended = read_fees(&approved, a, a).unwrap();
        initial.check("one").unwrap();
        assert!(initial.check("two").is_err());
        extended.check("two").unwrap();
        std::fs::write(&next, plan(vec![row.clone(), row.clone()])).unwrap();
        assert!(read_fees(&approved, a, a).unwrap().check("one").is_err());
        std::fs::write(&next, plan(vec![other, row])).unwrap();
        assert!(read_fees(&approved, a, a).is_err());
    }

    #[test]
    fn automatic_tx_handoff_restarts_without_replacing_an_approved_packet_or_authority() {
        let dir = tempfile::tempdir().unwrap();
        let assignment = Hash64::from_u64_word(1);
        let genesis = Hash64::from_u64_word(2);
        let approved = dir.path().join(format!("approved-{assignment}"));
        std::fs::create_dir(&approved).unwrap();
        let name = "reservation-abc.packet";
        let path = approved.join(name);
        let fees = dir.path().join("common-fees.json");
        let raw = serde_json::to_vec(&serde_json::json!({"genesis":genesis,"maximum_fee_sompi":100,
            "entries":[{"assignment":assignment,"packet":name,"outpoint":"service-income"}]}))
        .unwrap();
        std::fs::write(&fees, &raw).unwrap();
        let snapshot = read_fees(&approved, assignment, genesis).unwrap();
        snapshot.check(name).unwrap();
        assert!(snapshot.check("reservation-other.packet").is_err());
        assert!(read_fees(&approved, genesis, genesis).unwrap().check(name).is_err());
        stage(&path, b"first").unwrap();
        stage(&path, b"first").unwrap();
        assert!(stage(&path, b"other").is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"first");
        assert_eq!(std::fs::read(fees).unwrap(), raw);
    }
}
