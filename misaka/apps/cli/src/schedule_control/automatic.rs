//! One invocation covers the configured finite list of approved rounds.
//! Only unsigned payloads cross into the holder's existing approved directory.
//! The holder repeats its native preview with the live UTXOs immediately
//! before entering its own authorization, fee, and signing journal.
use super::*;
use crate::{node::Ctx, paid_submission, wallet};
use kaspa_consensus_core::{
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    palw_native_carriage_v22::NativeCarriageMassParamsV22,
    palw_state_v2::{PalwChainStateV2, exec_carrier::tx_budget::permit_id},
    palw_unified_carrier_and_eligibility_v1::{
        ExecCreditLifecycleStateV1 as Stage, UAI1_CARRIER_SLOT_MS_V1,
        schedule::{SchedulePlanBody, allocation::tx_policy},
    },
};
use kaspa_rpc_core::api::rpc::RpcApi;
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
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
fn approved(
    state: &PalwChainStateV2,
    policy: &SchedulePolicy,
    assignment: Hash64,
    targets: &[Target],
    mass: &NativeCarriageMassParamsV22,
) -> Result<BTreeMap<Round, SchedulePlanBody>, CliError> {
    let anchor = policy.plan_anchor;
    let selected = state.last_point().ok_or_else(|| error("missing selected point"))?;
    let blue = state
        .schedule_plan_blue_at(selected.block, anchor)
        .map_err(error)?
        .ok_or_else(|| error("missing selected SCHEDULE anchor"))?;
    let projection = state.retained_schedule_plans(anchor).map_err(error)?.ok_or_else(|| error("missing funded plan projection"))?;
    if projection.rows.len() > policy.max_plan_entries as usize {
        return Err(error("SCHEDULE plan count exceeds profile"));
    }
    let mut plans = BTreeMap::new();
    let mut approvals = BTreeMap::<Round, u8>::new();
    for (_, _, _, packet) in projection.rows {
        let mut raw = packet.strip_prefix(b"TB1SPL01").ok_or_else(|| error("invalid SCHEDULE plan tag"))?;
        let body = <SchedulePlanBody as borsh::BorshDeserialize>::deserialize(&mut raw).map_err(error)?;
        if raw.len() != 8 * MLDSA87_SIGNATURE_LEN {
            return Err(error("invalid SCHEDULE plan signature length"));
        }
        let round = (body.generation, body.round);
        if let Some(other) = plans.insert(round, body.clone())
            && other != body
        {
            return Err(error("conflicting SCHEDULE plan bodies"));
        }
        if !targets.iter().any(|t| (t.freeze.generation, t.freeze.round) == round) {
            continue;
        }
        if body.assignment != assignment || state.tb1_cohort_authority(assignment).map_err(error)? != Some(body.cohort_authority) {
            return Err(error("SCHEDULE plan has a different seat authority"));
        }
        body.check_candidate(policy, blue, mass).map_err(error)?;
        for (seat, pair) in raw.chunks_exact(2 * MLDSA87_SIGNATURE_LEN).enumerate() {
            let key =
                state.tb1_common_duty_keys(assignment, seat as u8).map_err(error)?.ok_or_else(|| error("missing SCHEDULE seat"))?;
            let (vote, channel) = pair.split_at(MLDSA87_SIGNATURE_LEN);
            if key.network == body.network
                && body.verify_enrollment(seat as u8, &MLDSA87VerificationKey::new(key.signing_key), vote, channel).is_ok()
            {
                *approvals.entry(round).or_default() |= 1 << seat;
            }
        }
    }
    for t in targets {
        let f = &t.freeze;
        let round = (f.generation, f.round);
        if approvals.get(&round) != Some(&15) || plans.get(&round).is_none_or(|b| b.network != f.network || b.roster != f.roster) {
            return Err(error("reservation lacks the four selected SCHEDULE enrollments"));
        }
    }
    Ok(plans)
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

fn prepare(
    state: &PalwChainStateV2,
    node: &wallet::NodeView,
    policy: &SchedulePolicy,
    assignment: Hash64,
    targets: &[Target],
    output: &Path,
) -> Result<(Vec<(String, Vec<u8>)>, usize), CliError> {
    let point = state.last_point().ok_or_else(|| error("missing selected SCHEDULE point"))?;
    let Some(contract) = state.gc2_minimal_contract().map_err(error)? else { return Ok((vec![], targets.len())) };
    if contract.schedule != *policy || node.params.palw_tx_profile_at(point.daa_score).is_none() {
        return Err(error("selected EXEC_TX profile differs from the reservation policy"));
    }
    let clock = state.selected_rate_clock_ms().map_err(error)?.ok_or_else(|| error("missing authenticated carrier clock"))?;
    let slot = clock / UAI1_CARRIER_SLOT_MS_V1;
    if !state.has_schedule_anchor(policy.plan_anchor) {
        if targets.iter().all(|t| slot >= t.freeze.first_slot) {
            return Err(error("SCHEDULE anchor absent through final window"));
        }
        return Ok((vec![], targets.len()));
    }
    let plans = approved(state, policy, assignment, targets, &NativeCarriageMassParamsV22::from_consensus_params(&node.params))?;
    let mut occupied = BTreeSet::new();
    let mut pending = BTreeSet::new();
    for &(generation, round) in plans.keys() {
        if let Some((at, freeze)) = state.schedule_evidence_freeze(generation, round).map_err(error)? {
            let inventory =
                state.frozen_exec_inventory(&freeze, at).map_err(error)?.ok_or_else(|| error("missing SCHEDULE inventory"))?;
            occupied.extend(inventory.eligible_slots);
        }
    }
    let mut budgets = Vec::new();
    for claim in state.exec_tx_budget_claims().map_err(error)? {
        let b = state.exec_tx_budget(claim, policy).map_err(error)?.ok_or_else(|| error("missing selected EXEC_TX budget"))?;
        if b.unreserved > 0 {
            budgets.push((b.expiry_daa, b.budget, b.issued));
        }
    }
    budgets.sort_unstable();
    let mut packets = Vec::new();
    let mut waiting = 0;
    for target in targets {
        let f = &target.freeze;
        let plan = &plans[&(f.generation, f.round)];
        if let Some((_, frozen)) = state.schedule_evidence_freeze(f.generation, f.round).map_err(error)? {
            let mut expected = f.clone();
            expected.credit_set = frozen.credit_set;
            if frozen != expected || target.asserted.is_some_and(|r| r != frozen.credit_set) {
                return Err(error("round already frozen with different terms"));
            }
            continue;
        }
        let name = format!("reservation-{}.packet", plan.reservation_intent);
        check_fees(output, assignment, node.params.genesis.hash, &name)?;
        let max = policy.flow_cap.wire_bytes.min(node.params.max_block_mass as u64);
        if let Some(raw) = read_bounded(&output.join(&name), usize::try_from(max).map_err(error)?)? {
            let old = ReserveOpening::decode(&raw, policy).map_err(error)?;
            let mut expected = f.clone();
            expected.credit_set = old.freeze.credit_set;
            if old.commitment().map_err(error)? != plan.reservation_intent
                || old.freeze != expected
                || target.asserted.is_some_and(|r| r != old.freeze.credit_set)
                || old.credits.len() != target.count
                || old.credits.iter().any(|(_, p)| *p != ExecPurpose::Transactions)
            {
                return Err(error("existing packet does not match this approved SCHEDULE round"));
            }
            pending.extend(old.credits.into_iter().map(|(id, _)| id));
            occupied.extend((f.first_slot..f.end_slot_exclusive).filter(|&s| policy.exec_slot(s)));
            continue;
        }
        if point.daa_score >= plan.evidence_until_exclusive_daa
            || plan.cuts[5].saturating_sub(point.blue_score) < 7
            || slot.saturating_add(policy.publication_lead_slots) >= f.first_slot
        {
            return Err(error(format!("SCHEDULE round {} missed its original publication window", f.round)));
        }
        let slots: Vec<_> = (f.first_slot..f.end_slot_exclusive).filter(|s| policy.exec_slot(*s) && !occupied.contains(s)).collect();
        if slots.len() < target.count {
            return Err(error("insufficient residual SCHEDULE slots"));
        }
        let Some(opening) = select(target, plan.reservation_intent, policy, &budgets, |id| {
            !pending.contains(&id) && state.exec_credit_state(id, point.daa_score) == Some(Stage::Active)
        })?
        else {
            waiting += 1;
            continue;
        };
        if !state.can_reserve_schedule(&opening, policy, point.daa_score, node.params.palw_current_protocol_cut()) {
            waiting += 1;
            continue;
        }
        let packet = opening.payload().map_err(error)?;
        if packet.len() as u64 > max {
            return Err(error("reservation exceeds the configured holder wire limit"));
        }
        pending.extend(opening.credits.into_iter().map(|(id, _)| id));
        occupied.extend(slots);
        packets.push((name, packet));
    }
    Ok((packets, waiting))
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
    if !node.params.is_paid_devnet() || node.params.palw_winner_schedule_policy() != Some(policy) {
        return Err(error("automatic EXEC_TX selection requires the matching isolated paid profile"));
    }
    paid_submission::check_paid_profile(&node).await?;
    let mut previous = None;
    loop {
        let tip = node.client.get_block_dag_info().await.map_err(error)?.sink;
        if previous != Some(tip) {
            let (view, _) = paid_submission::selected_carriage(&node, tip).await?;
            let (packets, waiting) = prepare(&view.state, &node, &policy, assignment, &targets, &output)?;
            if node.client.get_block_dag_info().await.map_err(error)?.sink == tip {
                for (name, packet) in packets {
                    stage(&output.join(&name), &packet)?;
                    println!(
                        "{}",
                        serde_json::json!({"status":"staged","selectedParent":view.parent,"packet":name,
                        "assignment":assignment,"payloadBytes":packet.len(),"signatures":0})
                    );
                }
                if waiting == 0 {
                    println!(
                        "{}",
                        serde_json::json!({"status":"handoffComplete","windows":targets.len(),"selectedParent":view.parent})
                    );
                    return Ok(());
                }
                previous = Some(tip);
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

    #[test]
    fn automatic_tx_selection_skips_spent_indices_and_cannot_replace_the_approved_set() {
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
        let target = Target { freeze, count: 3, asserted: None };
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
