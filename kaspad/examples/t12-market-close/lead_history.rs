//! Inspect retained, selected claim admissions and paid EXEC budget writes before a prospective first Lead.
//! The balance at the tip may omit both expired claims and bootstrap activity.
//! Never infer lifetime eligibility from a bounded historical observation.
#[path = "first_exec_evidence.rs"]
mod first_exec_evidence;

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
    // The single earliest witness cannot exclude later claims charged to
    // another model, or a Rider with no Attempt witness of its own.
    class_mismatches: u64,
    // The walker is newest-first. Keep the earliest entry in the interval.
    earliest_attempt: Option<serde_json::Value>,
}

// Budget rows can be created, consumed and removed in the same selected
// transition. Inspect the journal in order, never just its final state. Keep
// one witness per owner so the report stays bounded on long archives.
#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ExecCounts {
    reservations: u64,
    offers: u64,
    handoffs: u64,
    updates: u64,
    deletions: u64,
    // Subsets of updates or deletions. Closing returns no room. Deleting a Fast
    // offer may just move its key, and a reduction need not refund the model.
    reward_reductions: u64,
    window_releases: u64,
    closes: u64,
    consumptions: u64,
    earliest_write: Option<serde_json::Value>,
}

#[derive(Default)]
struct History {
    evidence: first_exec_evidence::Evidence,
    exec: BTreeMap<Option<Hash64>, ExecCounts>,
    exec_writes: u64,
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
        count.class_mismatches += u64::from(accepted.class != model);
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

    fn observe_exec(
        &mut self,
        point: &PalwBlockContextV2,
        key: &[u8],
        old: Option<PalwBudgetClaimRowV1>,
        new: Option<PalwBudgetClaimRowV1>,
    ) -> Result<()> {
        let row = old.or(new).ok_or("empty budget claim write")?;
        let classify = |origin: Origin| match origin {
            Origin::Moe2Exec { expires_at } => Some(("moe2Exec", expires_at)),
            Origin::Moe2ExecBound { expires_at, .. } => Some(("moe2ExecBound", expires_at)),
            Origin::FastJobOffer { expires_at, .. } => Some(("fastJobOffer", expires_at)),
            Origin::FastExecBound { expires_at, .. } => Some(("fastExecBound", expires_at)),
            _ => None,
        };
        let Some((origin, expiry)) = classify(row.origin) else {
            if new.is_some_and(|v| classify(v.origin).is_some()) {
                return Err("budget row changed into EXEC in place".into());
            }
            return Ok(());
        };
        let id: Hash64 = borsh::from_slice(key)?;
        if row.accepted_daa > point.daa_score
            || expiry <= row.accepted_daa
            || new.is_some_and(|v| (v.model, v.origin, v.bond, v.accepted_daa) != (row.model, row.origin, row.bond, row.accepted_daa))
        {
            return Err("inconsistent EXEC budget owner, origin or acceptance".into());
        }
        if old.is_none() {
            // A Fast handoff preserves the offer's original acceptance DAA.
            let matches_point = match row.origin {
                Origin::FastExecBound { close, offer_accepted_daa, .. } => {
                    close == point.block && offer_accepted_daa == row.accepted_daa
                }
                Origin::Moe2ExecBound { close, .. } => close == point.block && row.accepted_daa == point.daa_score,
                _ => row.accepted_daa == point.daa_score,
            };
            if !matches_point || expiry <= point.daa_score {
                return Err("EXEC reservation differs from accepting point".into());
            }
        }
        // The allocation may be absent at bootstrap. There is no inference
        // from a matching bond, slot or the current allocation in that case.
        let counts = self.exec.entry(row.model.map(|(id, _)| id)).or_default();
        self.exec_writes += 1;
        match (old, new) {
            (None, Some(_)) => match row.origin {
                Origin::FastJobOffer { .. } => counts.offers += 1,
                Origin::FastExecBound { .. } => counts.handoffs += 1,
                _ => counts.reservations += 1,
            },
            (Some(before), Some(after)) => {
                counts.updates += 1;
                counts.reward_reductions += u64::from(before.reserved.reward_sompi > after.reserved.reward_sompi);
                counts.window_releases += u64::from(before.in_window && !after.in_window);
                counts.closes += u64::from(before.open && !after.open);
                counts.consumptions += u64::from(before.consumed.claims < after.consumed.claims);
            }
            (Some(before), None) => {
                counts.deletions += 1;
                // The last window release directly drops an already retired
                // row. Deleting a live offer during rekey is not a release.
                counts.window_releases += u64::from(before.in_window && !before.live);
            }
            (None, None) => unreachable!(),
        }
        counts.earliest_write = Some(json!({
            "block":point.block, "daa":point.daa_score, "blue":point.blue_score,
            "reservation":id, "fundingTransaction":row.bond.0.transaction_id, "fundingIndex":row.bond.0.index,
            "origin":origin, "acceptedDaa":row.accepted_daa, "expiresAt":expiry,
            "oldRewardSompi":old.map(|v| v.reserved.reward_sompi),
            "newRewardSompi":new.map(|v| v.reserved.reward_sompi),
        }));
        Ok(())
    }

    fn observe(&mut self, delta: &PalwStateDeltaV2) -> Result<()> {
        let point = &delta.point;
        // Join only first writes for Attempt admissions. EXEC traces below
        // also include later consumption, release and deletion.
        let mut claims = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut budgets = BTreeMap::new();
        // Walk newest first within each block as well as across blocks.
        for (index, entry) in delta.entries.iter().enumerate().rev() {
            self.evidence.observe(point, index, entry)?;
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
                PalwDeltaEntryV2::BondBudgetRow { table: PALW_BUDGET_TABLE_CLAIMS_V1, key, old, new } => {
                    let old = old.as_deref().map(borsh::from_slice).transpose()?;
                    let new = new.as_deref().map(borsh::from_slice).transpose()?;
                    self.evidence.activity(point, index, key, old, new)?;
                    self.observe_exec(point, key, old, new)?;
                    if let (None, Some(row)) = (old, new)
                        && matches!(row.origin, Origin::Attempt | Origin::Rider)
                    {
                        let id: Hash64 = borsh::from_slice(key)?;
                        if budgets.insert(id, row).is_some() {
                            return Err("duplicate Attempt reservation in selected delta".into());
                        }
                    }
                }
                _ => {}
            }
        }
        for (id, accepted) in claims {
            self.record(point, id, accepted, budgets.remove(&id))?;
        }
        if !budgets.is_empty() {
            return Err("Attempt or Rider reservation has no matching new claim".into());
        }
        Ok(())
    }
}

// Keep the complete tip report even if the four archives stopped at different
// heights. Start a second digest at the exact selected block, including its
// delta. A same-DAA sibling or a missing ancestor cannot stand in for it.
struct Interval {
    pin: Pin,
    stream: blake2b_simd::State,
    history: History,
    blocks: u64,
}

impl Interval {
    fn new(pin: Pin, first: u64) -> Result<Self> {
        let mut stream = blake2b_simd::Params::new().hash_length(64).key(b"MISAKA/T12/lead-history/v1").to_state();
        borsh::to_writer(&mut stream, &(pin.genesis, &pin.params, &pin.schedule, first, pin.block, pin.vesting_state_root))?;
        Ok(Self { pin, stream, history: History::default(), blocks: 0 })
    }

    fn push(&mut self, delta: &PalwStateDeltaV2, parent: Hash64, root: Hash64) -> Result<()> {
        self.history.observe(delta).map_err(|e| format!("Lead history at {}: {e}", delta.point.block))?;
        borsh::to_writer(&mut self.stream, &(delta.point, parent, root))?;
        borsh::to_writer(&mut self.stream, &delta.entries)?;
        self.blocks += 1;
        Ok(())
    }

    fn finish(&self, first: u64, id: Hash64, prior_daa: u64) -> Result<serde_json::Value> {
        let (history, pin, n) = (&self.history, &self.pin, self.blocks);
        let models: Vec<_> = history.models.iter().map(|(id, counts)| json!({"model":id, "counts":counts})).collect();
        let exec: Vec<_> = history.exec.iter().map(|(model, counts)| json!({"model":model, "counts":counts})).collect();
        Ok(json!({
            "firstExecEvidence":history.evidence.report(n)?,
            "execBudget":{"checkedBlocks":n, "writes":history.exec_writes, "owners":exec},
            "scope":"selected_lead_history_only","activationAllowed":false,"ledgerWrites":false,
            "genesis":pin.genesis,"params":pin.params,"schedule":pin.schedule,"block":pin.block,"daa":pin.daa,"blue":pin.blue,
            "vestingStateRoot":pin.vesting_state_root,"utxoCommitment":pin.utxo_commitment,
            "firstDaa":first,"priorBlock":id,"priorDaa":prior_daa,"checkedBlocks":n,
            "historyDigest":self.stream.finalize().to_hex().as_str(),"models":models,"unattributedAttempts":history.unattributed(),
            "unattributed":{"missingBudget":history.missing_budget, "attempts":history.unassigned_attempts, "riders":history.unassigned_riders},
        }))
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
    through: Option<Hash64>,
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
    let mut full = Interval::new(pin.clone(), first)?;
    let mut common = None;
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
        if through == Some(id) {
            let at = Pin {
                block: id,
                parent,
                daa: header.daa_score,
                blue: header.blue_score,
                utxo_commitment: header.utxo_commitment,
                parent_state_root: parent_root,
                vesting_state_root: root,
                ..pin.clone()
            };
            common = Some(Interval::new(at, first)?);
        }
        full.push(&delta, parent, root)?;
        if let Some(part) = &mut common {
            part.push(&delta, parent, root)?;
        }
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
        let n = full.blocks;
        if n % 256 == 0 {
            audit_log(format_args!("Lead history checked {n} deltas, next {id} DAA {}", header.daa_score));
        }
    }
    // The loop validates each included header once. The boundary parent
    // has no in-range delta, so verify its identity separately.
    if hash(&header) != id {
        return Err("unverified Lead history predecessor".into());
    }
    let mut result = full.finish(first, id, header.daa_score)?;
    if through.is_some() {
        let part = common.ok_or("requested common block absent from verified selected history")?;
        result["commonPrefix"] = json!({
            "pin": &part.pin,
            "history": part.finish(first, id, header.daa_score)?,
        });
    }
    Ok(result)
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

    fn exec_row(origin: Origin) -> PalwBudgetClaimRowV1 {
        let sample = admission(81, 81, origin);
        let PalwDeltaEntryV2::BondBudgetRow { new: Some(raw), .. } = &sample.entries[1] else { unreachable!() };
        let mut row: PalwBudgetClaimRowV1 = borsh::from_slice(raw).unwrap();
        row.reserved.reward_sompi = 97;
        row
    }

    fn write(id: u64, old: Option<PalwBudgetClaimRowV1>, new: Option<PalwBudgetClaimRowV1>) -> PalwDeltaEntryV2 {
        PalwDeltaEntryV2::BondBudgetRow {
            table: PALW_BUDGET_TABLE_CLAIMS_V1,
            key: borsh::to_vec(&h(id)).unwrap(),
            old: old.map(|v| borsh::to_vec(&v).unwrap()),
            new: new.map(|v| borsh::to_vec(&v).unwrap()),
        }
    }

    #[test]
    fn exec_expiry_and_final_removal_are_evidence_even_without_an_attempt() {
        let held = exec_row(Origin::Moe2ExecBound { expires_at: 32560, close: h(81), slot: 1 });
        let mut released = held;
        released.reserved.reward_sompi = 0;
        let closed = PalwBudgetClaimRowV1 { open: false, ..released };
        let retired = PalwBudgetClaimRowV1 { live: false, ..closed };
        let mut delta = admission(84, 84, Origin::Attempt);
        let mut history = History::default();
        delta.point.daa_score = held.reuse_not_before;
        delta.entries = vec![write(5, Some(retired), None)];
        history.observe(&delta).unwrap();
        assert_eq!(history.exec[&Some(h(33))].window_releases, 1);
        delta.point = PalwBlockContextV2 { block: h(82), blue_score: 82, daa_score: 32560, subsidy: 0 };
        delta.entries =
            vec![write(5, Some(held), Some(released)), write(5, Some(released), Some(closed)), write(5, Some(closed), Some(retired))];
        history.observe(&delta).unwrap();
        let counts = &history.exec[&Some(h(33))];
        assert_eq!((counts.reservations, counts.reward_reductions, counts.closes, counts.deletions), (0, 1, 1, 1));
        assert_eq!(counts.earliest_write.as_ref().unwrap()["newRewardSompi"], 0);
        delta.point = admission(81, 81, Origin::Attempt).point;
        delta.entries = vec![write(5, None, Some(held))];
        history.observe(&delta).unwrap();
        let counts = &history.exec[&Some(h(33))];
        assert_eq!((history.exec_writes, counts.reservations, counts.updates), (5, 1, 3));
        assert_eq!(counts.earliest_write.as_ref().unwrap()["reservation"], json!(h(5)));
        assert!(history.models.is_empty());
    }

    #[test]
    fn fast_rekey_is_not_a_second_reservation_or_a_release() {
        let offer = exec_row(Origin::FastJobOffer { expires_at: 32560, offer: h(1), source_anchor: h(2) });
        let bound = exec_row(Origin::FastExecBound {
            expires_at: 32560,
            close: h(82),
            slot: 1,
            offer: h(1),
            offer_accepted_daa: offer.accepted_daa,
            source_anchor: h(2),
        });
        let mut spent = bound;
        spent.consumed.claims = 1;
        let mut delta = admission(82, 82, Origin::Attempt);
        delta.entries = vec![write(4, Some(offer), None), write(5, None, Some(bound)), write(5, Some(bound), Some(spent))];
        let mut history = History::default();
        history.observe(&delta).unwrap();
        let mut earlier = admission(81, 81, Origin::Attempt);
        earlier.entries = vec![write(4, None, Some(offer))];
        history.observe(&earlier).unwrap();
        let counts = &history.exec[&Some(h(33))];
        assert_eq!((counts.offers, counts.handoffs, counts.consumptions), (1, 1, 1));
        assert_eq!((counts.reservations, counts.reward_reductions, counts.window_releases), (0, 0, 0));
        assert_eq!(counts.earliest_write.as_ref().unwrap()["origin"], "fastJobOffer");
    }

    #[test]
    fn model_less_bootstrap_exec_stays_unattributed_and_mixed_owners_stop() {
        let mut delta = admission(81, 81, Origin::Attempt);
        let known = exec_row(Origin::Moe2Exec { expires_at: 32560 });
        let unknown = PalwBudgetClaimRowV1 { model: None, ..known };
        delta.entries.push(write(5, None, Some(unknown)));
        let mut history = History::default();
        history.observe(&delta).unwrap();
        assert_eq!(history.exec[&None].reservations, 1);
        let audit = history.evidence.report(1).unwrap();
        assert_eq!(audit["unattributedActivityWrites"], 1);
        assert_eq!(audit["models"][0]["activity"]["writes"], 1);
        assert_eq!(history.exec.len(), 1);
        assert_eq!(history.models[&h(33)].attempts, 1);
        delta.entries = vec![write(5, Some(unknown), Some(known))];
        assert!(history.observe(&delta).is_err());
    }

    #[test]
    fn archive_stopped_later_preserves_common_digest_and_counts_equal_daa_children_separately() {
        let pin = Pin {
            genesis: h(1),
            params: "profile".into(),
            schedule: "schedule".into(),
            block: h(81),
            parent: h(80),
            daa: 32506,
            blue: 81,
            utxo_commitment: h(4),
            parent_state_root: h(5),
            vesting_state_root: h(6),
        };
        let mut earlier = Interval::new(pin.clone(), 32506).unwrap();
        let mut later =
            Interval::new(Pin { block: h(82), parent: h(81), blue: 82, vesting_state_root: h(7), ..pin.clone() }, 32506).unwrap();
        let a = admission(81, 81, Origin::Attempt);
        let b = admission(82, 82, Origin::Rider);
        earlier.push(&a, h(80), h(6)).unwrap();
        later.push(&b, h(81), h(7)).unwrap();
        let mut prefix = Interval::new(pin, 32506).unwrap();
        for interval in [&mut later, &mut prefix] {
            interval.push(&a, h(80), h(6)).unwrap();
        }
        let prefix = prefix.finish(32506, h(80), 32505).unwrap();
        let full = later.finish(32506, h(80), 32505).unwrap();
        assert_eq!(prefix, earlier.finish(32506, h(80), 32505).unwrap());
        assert_ne!(prefix["historyDigest"], full["historyDigest"]);
        assert_eq!(prefix["checkedBlocks"], 1);
        assert_eq!(full["checkedBlocks"], 2);
        assert_eq!(prefix["models"][0]["counts"]["riders"], 0);
        assert_eq!(full["models"][0]["counts"]["riders"], 1);
        assert_eq!(prefix["firstExecEvidence"]["checkedBlocks"], 1);
        assert_eq!(prefix["firstExecEvidence"]["models"][0]["activity"]["writes"], 1);
        assert_eq!(full["firstExecEvidence"]["models"][0]["activity"]["writes"], 2);
        assert_eq!(full["firstExecEvidence"]["models"][0]["activity"]["earliest"]["blue"], 81);
        assert_eq!(full["firstExecEvidence"]["models"][0]["unused"], false);
        // Adding the observation does not change a saved v1 interval digest.
        let mut original = blake2b_simd::Params::new().hash_length(64).key(b"MISAKA/T12/lead-history/v1").to_state();
        borsh::to_writer(&mut original, &(h(1), "profile", "schedule", 32506u64, h(81), h(6))).unwrap();
        borsh::to_writer(&mut original, &(a.point, h(80), h(6))).unwrap();
        borsh::to_writer(&mut original, &a.entries).unwrap();
        assert_eq!(prefix["historyDigest"], original.finalize().to_hex().as_str());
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
        assert_eq!(count.class_mismatches, 3);
    }

    #[test]
    fn earliest_matching_class_does_not_hide_another_owners_later_work() {
        let mut history = History::default();
        history.observe(&admission(83, 83, Origin::Rider)).unwrap();
        history.observe(&admission(82, 82, Origin::Attempt)).unwrap();
        let mut earlier = admission(81, 72, Origin::Attempt);
        let PalwDeltaEntryV2::Claim { new: Some(c), .. } = &mut earlier.entries[0] else { unreachable!() };
        c.class_id = h(33);
        history.observe(&earlier).unwrap();
        let count = &history.models[&h(33)];
        assert_eq!(count.earliest_attempt.as_ref().unwrap()["class"], json!(h(33)));
        assert_eq!(json!(count)["classMismatches"], 2);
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
    fn deletion_without_an_in_range_reservation_still_excludes_nonuse() {
        let mut delta = admission(81, 81, Origin::Attempt);
        let mut held = exec_row(Origin::FastJobOffer { expires_at: 32560, offer: h(1), source_anchor: h(2) });
        held.model = Some((h(33), u64::MAX));
        delta.point.daa_score = held.reuse_not_before;
        delta.entries = vec![write(5, Some(held), None)];
        let mut history = History::default();
        history.observe(&delta).unwrap();
        let report = history.evidence.report(1).unwrap();
        let model = &report["models"][0];
        let details = &model["activity"]["earliest"]["details"];
        assert_eq!(details["deleted"], true);
        assert_eq!(details["created"], false);
        assert_eq!(details["origin"], "fastJobOffer");
        assert_eq!(details["dedicatedDebit"], true);
        assert!(details["epoch"].is_null());
        assert_eq!(model["unused"], false);
        assert!(history.models.is_empty());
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
