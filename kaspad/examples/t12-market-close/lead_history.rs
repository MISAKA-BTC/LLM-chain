//! Inspect retained, selected claim admissions before a prospective first Lead.
//! The balance at the tip may omit both expired claims and bootstrap activity.
//! Never infer lifetime eligibility from a bounded historical observation.
use super::*;
use kaspa_consensus_core::{
    hashing::header::hash,
    palw_bond_budget_v1::{PALW_BUDGET_TABLE_CLAIMS_V1, PalwBudgetClaimRowV1, PalwBudgetOriginV1 as Origin},
    palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2,
    palw_mode_v2::PalwConsensusMode,
    palw_native_resource_v1::NativeChainStateV1,
    palw_state_v2::{PalwBlockContextV2, PalwBondKeyV2, PalwClaimSourceV2, PalwDeltaEntryV2, PalwStateDeltaV2},
};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
struct Accepted {
    class: Hash64,
    carrying: Hash64,
    bond: PalwBondKeyV2,
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Counts {
    attempts: u64,
    merged_attempts: u64,
    riders: u64,
    // The walker is newest-first. Keep the earliest entry in the interval.
    earliest_attempt: Option<serde_json::Value>,
}

#[derive(Default)]
struct History {
    models: BTreeMap<Hash64, Counts>,
    missing_budget: u64,
    unassigned_attempts: u64,
    unassigned_riders: u64,
}

impl History {
    fn unattributed(&self) -> u64 {
        self.missing_budget + self.unassigned_attempts + self.unassigned_riders
    }

    fn record(
        &mut self,
        point: &PalwBlockContextV2,
        id: Hash64,
        accepted: Accepted,
        budget: Option<PalwBudgetClaimRowV1>,
    ) -> Result<()> {
        let Some(row) = budget else {
            self.missing_budget += 1;
            return Ok(());
        };
        if row.accepted_daa != point.daa_score || row.bond != accepted.bond {
            return Err("inconsistent Attempt budget owner or acceptance time".into());
        }
        let Some((model, epoch)) = row.model else {
            match row.origin {
                Origin::Attempt => self.unassigned_attempts += 1,
                Origin::Rider => self.unassigned_riders += 1,
                _ => return Err("unexpected budget origin for Attempt".into()),
            }
            return Ok(());
        };
        // First Lead v3 stores DEDICATED_DEBIT in the allocation field.
        // It identifies a debit that cannot be refunded to the ordinary pool.
        let dedicated = epoch == u64::MAX && epoch > point.daa_score;
        if epoch > point.daa_score && !dedicated {
            return Err("impossible allocation epoch".into());
        }
        let count = self.models.entry(model).or_default();
        match row.origin {
            Origin::Rider => count.riders += 1,
            Origin::Attempt => {
                count.attempts += 1;
                count.merged_attempts += u64::from(accepted.carrying != point.block);
                count.earliest_attempt = Some(json!({
                    "claim":id, "class":accepted.class, "acceptedBlock":point.block,
                    "carryingBlock":accepted.carrying, "daa":point.daa_score, "blue":point.blue_score,
                    "epoch":(!dedicated).then_some(epoch), "dedicatedDebit":dedicated,
                    "reservedBlockUnits":row.reserved.block_units,
                    "reservedRewardSompi":row.reserved.reward_sompi,
                }));
            }
            _ => return Err("unexpected budget origin for Attempt".into()),
        }
        Ok(())
    }

    fn observe(&mut self, delta: &PalwStateDeltaV2) -> Result<()> {
        let point = &delta.point;
        // Join only first writes. A later consumption, close or deletion can
        // neither create another acceptance nor hide the original one.
        let mut claims = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut budgets = BTreeMap::new();
        for entry in &delta.entries {
            match entry {
                PalwDeltaEntryV2::Claim { key, old: None, new: Some(c) } if matches!(c.source, PalwClaimSourceV2::Attempt) => {
                    if (c.accepted_daa, c.accepted_blue_score) != (point.daa_score, point.blue_score) {
                        return Err("Attempt differs from accepting point".into());
                    }
                    if !seen.insert(*key) {
                        return Err("duplicate Attempt claim in selected delta".into());
                    }
                    claims.push((*key, Accepted { class: c.class_id, carrying: c.accepted_block, bond: c.bond }));
                }
                PalwDeltaEntryV2::BondBudgetRow { table: PALW_BUDGET_TABLE_CLAIMS_V1, key, old: None, new: Some(raw) } => {
                    let row: PalwBudgetClaimRowV1 = borsh::from_slice(raw)?;
                    if matches!(row.origin, Origin::Attempt | Origin::Rider) {
                        let id: Hash64 = borsh::from_slice(key)?;
                        if budgets.insert(id, row).is_some() {
                            return Err("duplicate Attempt reservation in selected delta".into());
                        }
                    }
                }
                _ => {}
            }
        }
        for (id, accepted) in claims.into_iter().rev() {
            self.record(point, id, accepted, budgets.remove(&id))?;
        }
        if !budgets.is_empty() {
            return Err("Attempt or Rider reservation has no matching new claim".into());
        }
        Ok(())
    }
}

pub(super) fn scan(
    api: &dyn ConsensusApi,
    store: &DbPalwStateV2Store,
    statuses: &DbStatusesStore,
    params: &Params,
    pin: &Pin,
    mut state: NativeChainStateV1,
    first: u64,
) -> Result<serde_json::Value> {
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err("missing T12 rules".into()) };
    if first == 0 || first > pin.daa || !api.is_chain_block(pin.block)? {
        return Err("expected a positive historical DAA at or below the selected tip".into());
    }
    let mut id = pin.block;
    let mut header = api.get_header(id)?;
    if (header.daa_score, header.blue_score) != (pin.daa, pin.blue) {
        return Err("mixed tip scores".into());
    }
    let mut stream = blake2b_simd::Params::new().hash_length(64).key(b"MISAKA/T12/lead-history/v1").to_state();
    borsh::to_writer(&mut stream, &(pin.genesis, &pin.params, &pin.schedule, first, pin.block, pin.vesting_state_root))?;
    let mut history = History::default();
    let mut n = 0u64;
    // The first DAA may have many selected children. Require an actual
    // predecessor below it, including when an increase skipped that DAA.
    while header.daa_score >= first {
        if id == pin.genesis || statuses.get(id)? != BlockStatus::StatusUTXOValid {
            return Err(format!("unverified selected header at {id}").into());
        }
        let parent_root = kaspa_consensus_core::palw_state_proof_v1::state_root_of_pinned_header_v1(&header, id)
            .map_err(|e| format!("unverified selected header commitment at {id}: {e:?}"))?;
        let parent = api.get_selected_parent_hash(id)?;
        if !header.direct_parents().contains(&parent) {
            return Err(format!("selected parent absent from header at {id}").into());
        }
        let previous = api.get_header(parent)?;
        let (root, delta) = store.delta_of_retained_v1(id).map_err(|e| format!("missing or unreadable delta at {id}: {e}"))?;
        if previous.blue_score >= header.blue_score
            || previous.daa_score > header.daa_score
            || root != state.state_root()
            || state.last_point() != Some(&delta.point)
            || (delta.point.block, delta.point.daa_score, delta.point.blue_score) != (id, header.daa_score, header.blue_score)
        {
            return Err(format!("inconsistent selected delta at {id}").into());
        }
        history.observe(&delta).map_err(|e| format!("Lead history at {id}: {e}"))?;
        borsh::to_writer(&mut stream, &(delta.point, parent, root))?;
        borsh::to_writer(&mut stream, &delta.entries)?;
        state = state.into_delta_v1(&delta, &bundle.state, true).map_err(|e| format!("undo at {id}: {e:?}"))?;
        let matches_parent = match state.last_point() {
            Some(p) => (p.block, p.daa_score, p.blue_score) == (parent, previous.daa_score, previous.blue_score),
            None => parent == pin.genesis,
        };
        if !matches_parent || parent_root != palw_committed_state_root_v2(&state, params) {
            return Err(format!("unverified selected predecessor of {id}").into());
        }
        id = parent;
        header = previous;
        n += 1;
        if n % 256 == 0 {
            audit_log(format_args!("Lead history checked {n} deltas, next {id} DAA {}", header.daa_score));
        }
    }
    // The loop validates each included header once. The boundary parent
    // has no in-range delta, so verify its identity separately.
    if hash(&header) != id {
        return Err("unverified Lead history predecessor".into());
    }
    let models: Vec<_> = history.models.iter().map(|(id, counts)| json!({"model":id, "counts":counts})).collect();
    Ok(json!({
        "scope":"selected_lead_history_only","activationAllowed":false,"ledgerWrites":false,
        "genesis":pin.genesis,"params":pin.params,"schedule":pin.schedule,"block":pin.block,"daa":pin.daa,"blue":pin.blue,
        "vestingStateRoot":pin.vesting_state_root,"utxoCommitment":pin.utxo_commitment,
        "firstDaa":first,"priorBlock":id,"priorDaa":header.daa_score,"checkedBlocks":n,
        "historyDigest":stream.finalize().to_hex().as_str(),"models":models,"unattributedAttempts":history.unattributed(),
        "unattributed":{"missingBudget":history.missing_budget, "attempts":history.unassigned_attempts, "riders":history.unassigned_riders},
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        palw_bond_budget_v1::PalwBudgetVectorV1 as Vector,
        palw_state_v2::{PalwClaimPhaseV2, PalwClaimStateV2},
        tx::TransactionOutpoint,
    };

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn admission(blue: u64, carrying: u64, origin: Origin) -> PalwStateDeltaV2 {
        let point = PalwBlockContextV2 { block: h(blue), daa_score: 32506, blue_score: blue, subsidy: 0 };
        let bond = PalwBondKeyV2(TransactionOutpoint::new(h(99), 0));
        let id = h(1000 + carrying);
        let claim = PalwClaimStateV2 {
            source: PalwClaimSourceV2::Attempt,
            class_id: h(32),
            bond,
            pwu: 1,
            accepted_daa: point.daa_score,
            rebound_daa: None,
            accepted_blue_score: blue,
            accepted_block: h(carrying),
            trace_root: h(4),
            output_root: h(5),
            execution_root: h(6),
            trace_chunk_count: 1,
            trace_retention_daa: 10,
            reserved: 0,
            immature_contribution: 0,
            escrowed_reward: 0,
            work_leaves: 0,
            work_id: None,
            phase: PalwClaimPhaseV2::Provisional,
            rights_reserved: 0,
            job_identity: h(7),
            rcore: Default::default(),
        };
        let budget = PalwBudgetClaimRowV1 {
            bond,
            model: Some((h(33), 19)),
            accepted_daa: point.daa_score,
            reuse_not_before: 34000,
            reserved: Vector { claims: 1, block_units: if matches!(origin, Origin::Rider) { 0 } else { 1_000_000 }, ..Vector::ZERO },
            consumed: Vector::ZERO,
            open: true,
            in_window: true,
            live: true,
            origin,
            liability_sompi: 0,
        };
        PalwStateDeltaV2 {
            point,
            entries: vec![
                PalwDeltaEntryV2::Claim { key: id, old: None, new: Some(claim) },
                PalwDeltaEntryV2::BondBudgetRow {
                    table: PALW_BUDGET_TABLE_CLAIMS_V1,
                    key: borsh::to_vec(&id).unwrap(),
                    old: None,
                    new: Some(borsh::to_vec(&budget).unwrap()),
                },
            ],
        }
    }

    #[test]
    fn bootstrap_counts_by_budget_model_across_equal_daa_and_carriers() {
        let mut history = History::default();
        history.observe(&admission(83, 83, Origin::Rider)).unwrap();
        assert!(history.models[&h(33)].earliest_attempt.is_none());
        history.observe(&admission(82, 82, Origin::Attempt)).unwrap();
        let mut earlier = admission(81, 72, Origin::Attempt);
        earlier.entries.reverse();
        history.observe(&earlier).unwrap();
        assert_eq!(history.models.len(), 1);
        let count = &history.models[&h(33)];
        assert_eq!((count.attempts, count.merged_attempts, count.riders, history.unattributed()), (2, 1, 1, 0));
        let first = count.earliest_attempt.as_ref().unwrap();
        assert_eq!(first["blue"], 81);
        assert_eq!(first["carryingBlock"], json!(h(72)));
        assert_eq!(first["class"], json!(h(32)));
    }

    #[test]
    fn same_delta_consumption_and_split_do_not_duplicate_the_first_lead() {
        let mut delta = admission(81, 81, Origin::Attempt);
        let PalwDeltaEntryV2::BondBudgetRow { table, key, new: Some(raw), .. } = delta.entries[1].clone() else { unreachable!() };
        let mut budget: PalwBudgetClaimRowV1 = borsh::from_slice(&raw).unwrap();
        budget.consumed = budget.reserved;
        let spent = borsh::to_vec(&budget).unwrap();
        delta.entries.push(PalwDeltaEntryV2::BondBudgetRow { table, key: key.clone(), old: Some(raw), new: Some(spent.clone()) });
        budget.reserved.block_units -= 1;
        budget.consumed.block_units -= 1;
        delta.entries.push(PalwDeltaEntryV2::BondBudgetRow {
            table,
            key,
            old: Some(spent),
            new: Some(borsh::to_vec(&budget).unwrap()),
        });
        let mut rider = admission(81, 70, Origin::Rider);
        let PalwDeltaEntryV2::BondBudgetRow { new: Some(raw), .. } = &mut rider.entries[1] else { unreachable!() };
        let mut row: PalwBudgetClaimRowV1 = borsh::from_slice(raw).unwrap();
        row.reserved.block_units = 1;
        *raw = borsh::to_vec(&row).unwrap();
        delta.entries.extend(rider.entries);
        delta.entries.extend(admission(81, 71, Origin::Attempt).entries);
        let mut history = History::default();
        history.observe(&delta).unwrap();
        let count = &history.models[&h(33)];
        assert_eq!((count.attempts, count.merged_attempts, count.riders), (2, 1, 1));
        let first = count.earliest_attempt.as_ref().unwrap();
        assert_eq!(first["carryingBlock"], json!(h(81)));
        assert_eq!(first["reservedBlockUnits"], 1_000_000);
    }

    #[test]
    fn dedicated_debit_is_not_an_allocation_epoch() {
        let mut delta = admission(81, 81, Origin::Attempt);
        let PalwDeltaEntryV2::BondBudgetRow { new: Some(raw), .. } = &mut delta.entries[1] else { unreachable!() };
        let mut budget: PalwBudgetClaimRowV1 = borsh::from_slice(raw).unwrap();
        budget.model = Some((h(33), u64::MAX));
        *raw = borsh::to_vec(&budget).unwrap();
        let mut history = History::default();
        history.observe(&delta).unwrap();
        let first = history.models[&h(33)].earliest_attempt.as_ref().unwrap();
        assert!(first["epoch"].is_null());
        assert_eq!(first["dedicatedDebit"], true);
    }

    #[test]
    fn later_changes_do_not_repeat_or_erase_acceptance() {
        let mut history = History::default();
        let mut delta = admission(81, 81, Origin::Attempt);
        history.observe(&delta).unwrap();
        for entry in &mut delta.entries {
            match entry {
                PalwDeltaEntryV2::Claim { old, new, .. } => *old = new.take(),
                PalwDeltaEntryV2::BondBudgetRow { old, new, .. } => *old = new.clone(),
                _ => unreachable!(),
            }
        }
        history.observe(&delta).unwrap();
        assert_eq!(history.models[&h(33)].attempts, 1);
        assert_eq!(history.unattributed(), 0);
    }

    #[test]
    fn missing_attribution_is_not_a_negative_and_inconsistent_rows_stop() {
        let mut history = History::default();
        let mut delta = admission(81, 81, Origin::Attempt);
        let row = delta.entries.remove(1);
        history.observe(&delta).unwrap();
        assert_eq!(history.unattributed(), 1);
        delta.entries.push(delta.entries[0].clone());
        assert!(history.observe(&delta).is_err());
        delta.entries = vec![row];
        assert!(history.observe(&delta).is_err());
        let mut delta = admission(81, 81, Origin::Attempt);
        if let PalwDeltaEntryV2::BondBudgetRow { new: Some(raw), .. } = &mut delta.entries[1] {
            let mut budget: PalwBudgetClaimRowV1 = borsh::from_slice(raw).unwrap();
            budget.accepted_daa += 1;
            *raw = borsh::to_vec(&budget).unwrap();
        }
        assert!(history.observe(&delta).is_err());
        delta.point.blue_score += 1;
        delta.entries.remove(1);
        assert!(history.observe(&delta).is_err());
    }
}
