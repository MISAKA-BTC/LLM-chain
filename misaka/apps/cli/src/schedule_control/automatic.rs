//! One invocation covers the configured finite list of approved rounds.
//! Only unsigned payloads cross into the holder's existing approved directory.
//! The holder repeats its native preview with the live UTXOs immediately
//! before entering its own authorization, fee, and signing journal.
use super::*;
use crate::{node::Ctx, paid_submission, wallet};
use kaspa_consensus_core::{
    palw_native_carriage_v22::NativeCarriageMassParamsV22,
    palw_state_v2::{PalwChainStateV2, exec_carrier::tx_budget::permit_id},
    palw_unified_carrier_and_eligibility_v1::{
        ExecCreditLifecycleStateV1 as Stage, UAI1_CARRIER_SLOT_MS_V1,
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
    #[serde(default)]
    following: Vec<Window>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Window {
    freeze: serde_json::Map<String, serde_json::Value>,
    count: u16,
}

struct Target {
    freeze: ScheduleFreeze,
    count: usize,
    asserted: Option<Hash64>,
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
    settings.following.insert(0, Window { freeze: first, count: settings.count });
    let mut seen = BTreeSet::new();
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
        out.push(Target { freeze: f, count: window.count as usize, asserted });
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

fn check_fees(output: &Path, assignment: Hash64, genesis: Hash64, name: &str) -> CliResult {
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
    let mut rows = plan.entries.iter().filter(|e| e.assignment == assignment && e.packet == name);
    let row = rows.next().ok_or_else(|| error("SCHEDULE packet has no configured fee authorization"))?;
    if plan.genesis != genesis
        || plan.maximum_fee_sompi == 0
        || rows.next().is_some()
        || !(row.outpoint == "service-income"
            || row.outpoint.split_once(':').is_some_and(|(id, n)| id.parse::<Hash64>().is_ok() && n.parse::<u32>().is_ok()))
    {
        return Err(error("ambiguous or invalid SCHEDULE fee authority"));
    }
    Ok(())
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

/// One budget per window. Iterate earliest expiry first. Only the exact
/// pre-randomness intent may leave this process, even when another child fits.
fn select(
    target: &Target,
    intent: Hash64,
    policy: &SchedulePolicy,
    budgets: &[(u64, Hash64, u16)],
    mut available: impl FnMut(Hash64) -> bool,
) -> Result<Option<ReserveOpening>, CliError> {
    for &(_, budget, count) in budgets {
        let mut members = BTreeMap::new();
        for index in 0..count {
            let id = permit_id(budget, index, policy.allocation_policy).ok_or_else(|| error("invalid selected EXEC_TX budget"))?;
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
    waiting: usize,
    expired: Vec<Round>,
    frozen: usize,
    recovered: usize,
    rechecking: Vec<Round>,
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

fn prepare(
    state: &PalwChainStateV2,
    node: &wallet::NodeView,
    policy: &SchedulePolicy,
    assignment: Hash64,
    targets: &[Target],
    output: &Path,
) -> Result<Prepared, CliError> {
    let point = state.last_point().ok_or_else(|| error("missing selected SCHEDULE point"))?;
    let Some(contract) = state.gc2_minimal_contract().map_err(error)? else { return Ok(Prepared { waiting: targets.len(), ..Default::default() }) };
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
        return Ok(Prepared { waiting: targets.len(), ..Default::default() });
    }
    let earliest = slot.saturating_add(policy.publication_lead_slots);
    let plans = SchedulePlan::read_retained(
        state, policy, NativeCarriageMassParamsV22::from_consensus_params(&node.params),
    ).map_err(error)?;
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
        if f.first_slot <= earliest {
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
        let name = format!("reservation-{intent}.packet");
        check_fees(output, assignment, node.params.genesis.hash, &name)?;
        if let Some(raw) = read_bounded(&output.join(&name), usize::try_from(max).map_err(error)?)? {
            let old = ReserveOpening::decode(&raw, policy).map_err(error)?;
            target.check_opening(&old, intent)?;
            if recover(&old, policy, &mut occupied, &mut pending, || reservable(&old)) {
                result.recovered += 1;
            } else {
                result.waiting += 1;
                result.rechecking.push(round);
            }
            continue;
        }
        candidates.push((target, intent, name));
    }
    if candidates.is_empty() {
        return Ok(result);
    }
    let mut budgets = Vec::new();
    for claim in state.exec_tx_budget_claims().map_err(error)? {
        let b = state.exec_tx_budget(claim, policy).map_err(error)?.ok_or_else(|| error("missing selected EXEC_TX budget"))?;
        if b.unreserved > 0 {
            budgets.push((b.expiry_daa, b.budget, b.issued));
        }
    }
    budgets.sort_unstable();
    for (target, intent, name) in candidates {
        let f = &target.freeze;
        let slots: Vec<_> = (f.first_slot..f.end_slot_exclusive).filter(|s| policy.exec_slot(*s) && !occupied.contains(s)).collect();
        if slots.len() < target.count {
            // A preceding pending packet may expire, or a reorg may
            // change this branch's frozen inventory. Keep this target
            // pending only until its own original publication cut.
            result.waiting += 1;
            continue;
        }
        let Some(opening) = select(target, intent, policy, &budgets, |id| {
            !pending.contains(&id) && state.exec_credit_state(id, point.daa_score) == Some(Stage::Active)
        })?
        else {
            result.waiting += 1;
            continue;
        };
        if !reservable(&opening) {
            result.waiting += 1;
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
            let observed = paid_submission::selected_carriage(&node, tip).await.and_then(|(view, _)| {
                let prepared = prepare(&view.state, &node, &policy, assignment, &targets, &output)?;
                Ok((view.parent, prepared))
            });
            // If the pinned view disappeared during acquisition, discard
            // its result entirely. A failure on a stable view is fatal.
            if selected_tip(&node).await? == tip {
                let (parent, Prepared { packets, waiting, expired, frozen, recovered, rechecking }) = observed?;
                let staged = packets.len();
                for (name, packet) in packets {
                    stage(&output.join(&name), &packet)?;
                    println!(
                        "{}",
                        serde_json::json!({"status":"staged","selectedParent":parent,"packet":name,
                        "assignment":assignment,"payloadBytes":packet.len(),"signatures":0})
                    );
                }
                if !rechecking.is_empty() {
                    println!("{}", serde_json::json!({"status":"handoffWaiting","selectedParent":parent,
                        "waiting":waiting,"recheckingRounds":rechecking,"frozen":frozen,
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
        (policy, Target { freeze, count: 3, asserted: None }, expected)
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
        let sources = [(10, budget, 100)];
        assert_eq!(select(&target, intent, &policy, &sources, |p| p != id(1)).unwrap(), Some(expected));
        assert!(select(&target, intent, &policy, &sources, |_| true).unwrap().is_none());
        assert!(select(&target, intent, &policy, &sources, |_| false).unwrap().is_none());
        assert!(select(&target, h(77), &policy, &sources, |p| p != id(1)).unwrap().is_none());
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
        check_fees(&approved, assignment, genesis, name).unwrap();
        assert!(check_fees(&approved, assignment, genesis, "reservation-other.packet").is_err());
        assert!(check_fees(&approved, genesis, genesis, name).is_err());
        stage(&path, b"first").unwrap();
        stage(&path, b"first").unwrap();
        assert!(stage(&path, b"other").is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"first");
        assert_eq!(std::fs::read(fees).unwrap(), raw);
    }
}
