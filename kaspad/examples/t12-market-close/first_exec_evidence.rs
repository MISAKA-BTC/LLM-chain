//! Read-only RFC-0012 §3.5 observations. Keep the v1 interval digest over
//! the original deltas and leave the legacy Attempt and EXEC counts intact.
//! A single archive cannot certify non-use, even if it has no missing rows.
use super::{
    Hash64, Origin, PalwBlockContextV2 as Point, PalwBondKeyV2, PalwBudgetClaimRowV1 as Claim, PalwDeltaEntryV2 as Entry, Result,
};
use kaspa_consensus_core::{
    palw_bond_budget_v1::{
        PALW_ALLOCATION_BLOCKS_MARKER_V1, PALW_ALLOCATION_HISTORY_MARKER_V1, PALW_BUDGET_TABLE_ASSIGNMENTS_V1,
        PALW_BUDGET_TABLE_MODELS_V1, PalwBondBudgetStateV1, PalwCapitalAssignmentRowV1 as Assignment,
        PalwModelBudgetRowV1 as Budget, palw_allocation_blocks_key_v1, palw_allocation_history_key_v1,
    },
    palw_model_market_v1::moe3::MarketAmounts,
    palw_tb1::mad2_admission::{AdmissionDecision, AdmissionProposal},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

// qf1_terminal_court::TABLE and common_admission::{key, OPENING_PREFIX}
// are internal. Only the exact native key shapes below identify these rows.
const COMMON: u8 = 212;
const RANK: &[u8] = b"FIRSTL01/market/";

#[derive(Default, serde::Serialize)]
struct Trace {
    writes: u64,
    earliest: Option<Value>,
}

impl Trace {
    // Both the selected chain and the journal within a block are traversed
    // in reverse. Index is the original, zero-based transition order.
    fn add(&mut self, point: &Point, index: usize, details: Value) {
        self.writes += 1;
        self.earliest = Some(json!({
            "block":point.block, "blue":point.blue_score, "daa":point.daa_score,
            "index":index, "details":details,
        }));
    }
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Model {
    repeated_artifact: bool,
    reserved_writes: u64,
    registration: Trace,
    proposal: Trace,
    decision_yes: Trace,
    decision_no: Trace,
    approval: Trace,
    market_opening: Trace,
    market_removal: Trace,
    opening_rank: Trace,
    capital_assignment: Trace,
    allocation: Trace,
    allocation_snapshot: Trace,
    block_reservation: Trace,
    activity: Trace,
    first_exec: Trace,
}

#[derive(Default)]
pub(super) struct Evidence {
    models: BTreeMap<Hash64, Model>,
    artifacts: BTreeMap<Hash64, Hash64>,
    // The v3 row embeds the terms digest, not the model. Resolve it only
    // after the backwards scan has seen each model's own native identity.
    lead_by_key: BTreeMap<Hash64, Trace>,
    unattributed_activity: u64,
    auxiliary: u64,
}

fn proposal(p: &AdmissionProposal) -> Value {
    json!({"artifact":p.artifact_root, "generation":p.generation, "proposalId":p.proposal_id,
           "registrationRef":p.registration_ref, "deadlineExclusive":p.deadline_exclusive})
}

fn assignment(a: &Assignment, model: Hash64) -> Value {
    let amount = |rows: &[(Hash64, u64)]| rows.binary_search_by_key(&model, |v| v.0).map_or(0, |i| rows[i].1);
    json!({"sequence":a.sequence, "effectiveSompi":amount(&a.effective),
        "pendingSompi":a.pending.as_deref().map(amount), "pendingSinceEpoch":a.pending_since_epoch})
}

fn raw_budget(row: Budget) -> Value {
    // Auxiliary rows overload capital, weight and epoch with status words,
    // model IDs or commitments. Never reinterpret them as available funds.
    json!({"epoch":row.epoch, "capital":row.capital.to_string(), "reservedSompi":row.reserved_sompi,
           "weightLe":Hash64::from_bytes(row.weight.to_le_bytes())})
}

// Same length-framed lookup as palw_bond_budget_v1::keyed64. These two
// model keys and the shared pool/split keys have no public lookup helper.
fn budget_key(domain: &[u8], model: Option<Hash64>) -> Hash64 {
    let mut state = blake2b_simd::Params::new().hash_length(64).key(domain).to_state();
    if let Some(id) = model {
        state.update(&64u64.to_le_bytes());
        state.update(id.as_byte_slice());
    }
    Hash64::from_bytes(state.finalize().as_bytes().try_into().expect("64-byte lookup key"))
}

const LEAD: &[u8] = b"misaka-palw/bond-budget/first-lead/v1";
const EXEC: &[u8] = b"MISAKA/first-exec/model/v1";

#[derive(PartialEq, Eq, Clone, Copy)]
enum Kind {
    Allocation,
    Snapshot(Hash64),
    Blocks(Hash64),
    Lead,
    Exec(Hash64),
    Auxiliary,
}

fn classify(key: Hash64, row: Budget) -> Result<Kind> {
    if !PalwBondBudgetStateV1::is_allocation_aux_row_v1(&row) {
        return Ok(Kind::Allocation);
    }
    let model = Hash64::from_bytes(row.weight.to_le_bytes());
    match row.reserved_sompi {
        PALW_ALLOCATION_HISTORY_MARKER_V1 if palw_allocation_history_key_v1(&model, row.epoch) == key => Ok(Kind::Snapshot(model)),
        PALW_ALLOCATION_BLOCKS_MARKER_V1 if palw_allocation_blocks_key_v1(&model, row.epoch) == key => Ok(Kind::Blocks(model)),
        // first_lead::MARKER distinguishes legacy held/expired/ordinary rows.
        n if n == u64::MAX - 2 => {
            if key == budget_key(b"misaka-palw/bond-budget/first-lead-split/v1", None) {
                Ok(Kind::Auxiliary)
            } else {
                Ok(Kind::Lead)
            }
        }
        // first_exec::MARKER, NEW_LISTING and TRANSFERRED_PARTIAL.
        n if matches!(u64::MAX - n, 3 | 4 | 8) => {
            if key == budget_key(EXEC, Some(model)) {
                Ok(Kind::Exec(model))
            } else if n == u64::MAX - 3 && key == budget_key(b"MISAKA/first-exec/pool/v1", None) {
                Ok(Kind::Auxiliary)
            } else {
                Err("first EXEC key differs from its model".into())
            }
        }
        // Proposal hold, proposal source and shared returns are not usage.
        n if matches!(u64::MAX - n, 5..=7) => Ok(Kind::Auxiliary),
        _ => Err("invalid or unsupported allocation auxiliary key".into()),
    }
}

impl Evidence {
    pub(super) fn observe(&mut self, point: &Point, index: usize, entry: &Entry) -> Result<()> {
        match entry {
            Entry::Class {
                key,
                old: None,
                new: Some(row),
            } => {
                self.register(point, index, *key, row.artifact_root, row.registered_daa);
            }
            Entry::KernelRouteRow {
                table: COMMON,
                key,
                old,
                new,
            } => {
                self.common(point, index, key, old.as_deref(), new.as_deref())?;
            }
            Entry::BondBudgetRow {
                table: PALW_BUDGET_TABLE_ASSIGNMENTS_V1,
                key,
                old,
                new,
            } => {
                let bond: PalwBondKeyV2 = borsh::from_slice(key)?;
                let old: Option<Assignment> = old.as_deref().map(borsh::from_slice).transpose()?;
                let new: Option<Assignment> = new.as_deref().map(borsh::from_slice).transpose()?;
                if old.is_none() && new.is_none() {
                    return Err("empty capital assignment write".into());
                }
                // Count the union once per model per write, including removals
                // and superseded pending amounts. Empty pending differs from None.
                let mut ids = BTreeSet::new();
                for row in old.iter().chain(new.iter()) {
                    for amounts in std::iter::once(&row.effective).chain(row.pending.iter()) {
                        if amounts.windows(2).any(|w| w[0].0 >= w[1].0) || amounts.iter().any(|(_, amount)| *amount == 0) {
                            return Err("invalid capital assignment vector".into());
                        }
                        ids.extend(amounts.iter().map(|v| v.0));
                    }
                }
                for id in ids {
                    self.models.entry(id).or_default().capital_assignment.add(
                        point,
                        index,
                        json!({
                            "fundingTransaction":bond.0.transaction_id,"fundingIndex":bond.0.index,
                            "old":old.as_ref().map(|a| assignment(a, id)), "new":new.as_ref().map(|a| assignment(a, id)),
                        }),
                    );
                }
            }
            Entry::BondBudgetRow {
                table: PALW_BUDGET_TABLE_MODELS_V1,
                key,
                old,
                new,
            } => {
                let key = borsh::from_slice(key)?;
                let old = old.as_deref().map(borsh::from_slice).transpose()?;
                let new = new.as_deref().map(borsh::from_slice).transpose()?;
                self.budget(point, index, key, old, new)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn register(&mut self, point: &Point, index: usize, id: Hash64, artifact: Hash64, daa: u64) {
        let previous = self.artifacts.insert(artifact, id);
        if let Some(other) = previous {
            self.models.entry(other).or_default().repeated_artifact = true;
        }
        let model = self.models.entry(id).or_default();
        model.repeated_artifact |= previous.is_some() || model.registration.writes != 0;
        model
            .registration
            .add(point, index, json!({"artifact":artifact, "registeredDaa":daa}));
    }

    fn common(&mut self, point: &Point, index: usize, key: &[u8], old: Option<&[u8]>, new: Option<&[u8]>) -> Result<()> {
        if let Some(id) = key.strip_prefix(RANK) {
            let model: Hash64 = borsh::from_slice(id)?;
            let position: u64 = borsh::from_slice(new.ok_or("missing market opening rank")?)?;
            if old.is_some() {
                return Err("replaced market opening rank".into());
            }
            self.models
                .entry(model)
                .or_default()
                .opening_rank
                .add(point, index, json!({"position":position}));
            return Ok(());
        }
        if key.len() != 65 || !matches!(key[0], b'j' | b'k' | b'v' | b'n') {
            return Ok(());
        }
        let id: Hash64 = borsh::from_slice(&key[1..])?;
        match key[0] {
            b'j' => {
                // A decision removes its pending proposal. The removed value
                // alone cannot prove the opening occurred in this interval.
                if let Some(raw) = new {
                    let p: AdmissionProposal = borsh::from_slice(raw)?;
                    if id != point.block || old.is_some() {
                        return Err("inconsistent MAD2 opening key".into());
                    }
                    self.models
                        .entry(p.model)
                        .or_default()
                        .proposal
                        .add(point, index, proposal(&p));
                }
            }
            b'k' => {
                let vote: AdmissionDecision = borsh::from_slice(new.ok_or("removed MAD2 decision")?)?;
                if id != point.block || old.is_some() {
                    return Err("inconsistent MAD2 decision key".into());
                }
                let model = self.models.entry(vote.proposal.model).or_default();
                let mut details = proposal(&vote.proposal);
                details["anchor"] = json!(vote.anchor);
                let trace = if vote.yes {
                    &mut model.decision_yes
                } else {
                    &mut model.decision_no
                };
                trace.add(point, index, details);
            }
            b'v' => {
                let block: Hash64 = borsh::from_slice(new.ok_or("removed MAD2 registration pointer")?)?;
                self.models
                    .entry(id)
                    .or_default()
                    .approval
                    .add(point, index, json!({"decisionBlock":block}));
            }
            b'n' => {
                let old: Option<MarketAmounts> = old.map(borsh::from_slice).transpose()?;
                let new: Option<MarketAmounts> = new.map(borsh::from_slice).transpose()?;
                let model = self.models.entry(id).or_default();
                match (old, new) {
                    (None, Some(m)) => {
                        model
                            .market_opening
                            .add(point, index, json!({"atRegistration":m == MarketAmounts::at_registration()}))
                    }
                    (Some(_), None) => model.market_removal.add(point, index, json!({})),
                    (Some(_), Some(_)) => {}
                    (None, None) => return Err("empty MOE3 market write".into()),
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn budget(&mut self, point: &Point, index: usize, key: Hash64, old: Option<Budget>, new: Option<Budget>) -> Result<()> {
        let kind = classify(key, old.or(new).ok_or("empty allocation write")?)?;
        if let Some(after) = new
            && classify(key, after)? != kind
        {
            return Err("changed allocation key or row type".into());
        }
        let trace = match kind {
            Kind::Allocation => {
                let model = self.models.entry(key).or_default();
                model.reserved_writes += u64::from(old.iter().chain(new.iter()).any(|row| row.reserved_sompi != 0));
                &mut model.allocation
            }
            Kind::Snapshot(id) => &mut self.models.entry(id).or_default().allocation_snapshot,
            Kind::Blocks(id) => &mut self.models.entry(id).or_default().block_reservation,
            Kind::Exec(id) => &mut self.models.entry(id).or_default().first_exec,
            Kind::Lead => self.lead_by_key.entry(key).or_default(),
            Kind::Auxiliary => {
                self.auxiliary += 1;
                return Ok(());
            }
        };
        trace.add(
            point,
            index,
            json!({"key":key, "old":old.map(raw_budget), "new":new.map(raw_budget)}),
        );
        Ok(())
    }

    pub(super) fn activity(
        &mut self,
        point: &Point,
        index: usize,
        key: &[u8],
        old: Option<Claim>,
        new: Option<Claim>,
    ) -> Result<()> {
        let row = old.or(new).ok_or("empty claim write")?;
        let origin = match row.origin {
            Origin::Attempt => "attempt",
            Origin::Rider => "rider",
            Origin::Moe2Exec { .. } => "moe2Exec",
            Origin::Moe2ExecBound { .. } => "moe2ExecBound",
            Origin::FastJobOffer { .. } => "fastJobOffer",
            Origin::FastExecBound { .. } => "fastExecBound",
            _ => return Ok(()),
        };
        if new.is_some_and(|v| (v.model, v.bond, v.origin, v.accepted_daa) != (row.model, row.bond, row.origin, row.accepted_daa))
            || row.accepted_daa > point.daa_score
        {
            return Err("inconsistent activity owner or acceptance".into());
        }
        let claim: Hash64 = borsh::from_slice(key)?;
        let Some((id, epoch)) = row.model else {
            self.unattributed_activity += 1;
            return Ok(());
        };
        let dedicated = epoch == u64::MAX;
        self.models.entry(id).or_default().activity.add(
            point,
            index,
            json!({
                "claim":claim, "origin":origin, "acceptedDaa":row.accepted_daa,
                "epoch":(!dedicated).then_some(epoch), "dedicatedDebit":dedicated,
                "created":old.is_none(), "deleted":new.is_none(),
            }),
        );
        Ok(())
    }

    pub(super) fn report(&self, blocks: u64) -> Result<Value> {
        let mut unmatched: u64 = self.lead_by_key.values().map(|t| t.writes).sum();
        let empty = Trace::default();
        let mut rows = Vec::with_capacity(self.models.len());
        for (&id, evidence) in &self.models {
            let lead = self.lead_by_key.get(&budget_key(LEAD, Some(id))).unwrap_or(&empty);
            unmatched = unmatched.checked_sub(lead.writes).ok_or("ambiguous first Lead model")?;
            let mut row = serde_json::to_value(evidence)?;
            row["model"] = json!(id);
            row["firstLead"] = json!(lead);
            // A deleted or expired reservation is still evidence of use.
            // Absence of an observation is never an affirmative unused bit.
            row["unused"] = json!((evidence.activity.writes > 0).then_some(false));
            rows.push(row);
        }
        Ok(json!({
            "version":1, "checkedBlocks":blocks,
            "unattributedActivityWrites":self.unattributed_activity,
            "unattributedFirstLeadWrites":unmatched,
            "auxiliaryWrites":self.auxiliary,
            "models":rows,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        palw_bond_budget_v1::PalwAllocationWeightV1,
        palw_qf1::{ROLES, ReadoutMetadata},
        palw_state_v2::{PalwClassStateV2, PalwClassStatusV2, PalwPwuRuleV2},
        tx::TransactionOutpoint,
    };

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn point(blue: u64) -> Point {
        Point {
            block: h(blue),
            daa_score: 32506,
            blue_score: blue,
            subsidy: 0,
        }
    }

    fn kernel<T: borsh::BorshSerialize>(tag: u8, id: Hash64, value: &T) -> Entry {
        Entry::KernelRouteRow {
            table: COMMON,
            key: [&[tag][..], id.as_byte_slice()].concat(),
            old: None,
            new: Some(borsh::to_vec(value).unwrap()),
        }
    }

    fn registration(model: Hash64) -> Entry {
        Entry::Class {
            key: model,
            old: None,
            new: Some(PalwClassStateV2 {
                artifact_root: h(220),
                slash_value_per_pwu: 1,
                pwu_rule: PalwPwuRuleV2::MaxPerAttempt(1),
                status: PalwClassStatusV2::Active,
                registered_daa: 32506,
                registrant_bond: Some(PalwBondKeyV2(TransactionOutpoint::new(h(110), 1))),
                fused_attention: false,
            }),
        }
    }

    #[test]
    fn equal_daa_opening_vote_and_later_market_keep_distinct_blocks() {
        let mut e = Evidence::default();
        let p = AdmissionProposal {
            proposal_id: h(1),
            model: h(33),
            artifact_root: h(220),
            registration_ref: h(2),
            readout: ReadoutMetadata {
                manifest: h(3),
                final_norm: 1,
                scales: [h(4); ROLES],
            },
            descriptor: h(5),
            kernel_contract: h(6),
            measurement_ref: None,
            policy: h(7),
            policy_version: 1,
            generation: 1,
            deadline_exclusive: 32550,
        };
        let vote = AdmissionDecision {
            anchor: h(80),
            proposal: p,
            yes: true,
            marker: [9; 64],
        };
        let market = MarketAmounts::at_registration();
        e.observe(&point(82), 2, &kernel(b'v', p.model, &h(81))).unwrap();
        e.observe(&point(82), 1, &kernel(b'n', p.model, &market)).unwrap();
        e.observe(&point(82), 0, &registration(p.model)).unwrap();
        e.observe(&point(81), 1, &kernel(b'k', h(81), &vote)).unwrap();
        let mut removed = kernel(b'j', h(80), &p);
        let Entry::KernelRouteRow { old, new, .. } = &mut removed else {
            unreachable!()
        };
        *old = new.take();
        e.observe(&point(81), 0, &removed).unwrap();
        let partial = e.report(2).unwrap();
        assert_eq!(partial["models"][0]["proposal"]["writes"], 0);
        assert!(partial["models"][0]["unused"].is_null());
        e.observe(&point(80), 0, &kernel(b'j', h(80), &p)).unwrap();
        let report = e.report(3).unwrap();
        let m = &report["models"][0];
        assert_eq!(m["proposal"]["earliest"]["block"], json!(vote.anchor));
        assert_eq!(m["decisionYes"]["earliest"]["details"]["anchor"], json!(vote.anchor));
        assert_eq!(
            m["decisionYes"]["earliest"]["block"],
            m["approval"]["earliest"]["details"]["decisionBlock"]
        );
        assert_eq!(m["registration"]["earliest"]["details"]["artifact"], json!(p.artifact_root));
        assert_eq!(m["marketOpening"]["earliest"]["blue"], 82);
        assert_eq!(m["marketOpening"]["earliest"]["details"]["atRegistration"], true);
        assert!(m["unused"].is_null());
        assert!(e.observe(&point(80), 1, &kernel(b'k', h(81), &vote)).is_err());
    }

    #[test]
    fn same_artifact_and_market_removal_survive_reverse_walk() {
        let mut e = Evidence::default();
        let mut removed = kernel(b'n', h(34), &MarketAmounts::at_registration());
        let Entry::KernelRouteRow { old, new, .. } = &mut removed else {
            unreachable!()
        };
        *old = new.take();
        e.observe(&point(84), 0, &removed).unwrap();
        e.observe(&point(83), 0, &registration(h(34))).unwrap();
        e.observe(&point(82), 0, &registration(h(33))).unwrap();
        let report = e.report(3).unwrap();
        assert!(
            report["models"]
                .as_array()
                .unwrap()
                .iter()
                .all(|v| v["repeatedArtifact"] == true && v["unused"].is_null())
        );
        assert_eq!(e.models[&h(34)].market_removal.writes, 1);
        assert_eq!(e.models[&h(34)].market_opening.writes, 0);
    }

    #[test]
    fn pending_promotion_and_removal_are_distinct_even_when_tip_is_empty() {
        let bond = PalwBondKeyV2(TransactionOutpoint::new(h(44), 2));
        let amounts = vec![(h(33), 51)];
        let pending = Assignment {
            sequence: 1,
            effective: vec![],
            pending: Some(amounts.clone()),
            pending_since_epoch: 19,
        };
        let promoted = Assignment {
            effective: amounts,
            pending: None,
            ..pending.clone()
        };
        let write = |old: Option<&Assignment>, new: Option<&Assignment>| Entry::BondBudgetRow {
            table: PALW_BUDGET_TABLE_ASSIGNMENTS_V1,
            key: borsh::to_vec(&bond).unwrap(),
            old: old.map(|v| borsh::to_vec(v).unwrap()),
            new: new.map(|v| borsh::to_vec(v).unwrap()),
        };
        let mut e = Evidence::default();
        e.observe(&point(84), 0, &write(Some(&promoted), None)).unwrap();
        e.observe(&point(83), 1, &write(Some(&pending), Some(&promoted))).unwrap();
        e.observe(&point(83), 0, &write(None, Some(&pending))).unwrap();
        let report = e.report(2).unwrap();
        let trace = &report["models"][0]["capitalAssignment"];
        assert_eq!(trace["writes"], 3);
        assert_eq!(trace["earliest"]["index"], 0);
        assert_eq!(trace["earliest"]["details"]["new"]["effectiveSompi"], 0);
        assert_eq!(trace["earliest"]["details"]["new"]["pendingSompi"], 51);
        assert!(report["models"][0]["unused"].is_null());
        let bad = Assignment {
            pending: Some(vec![(h(33), 1), (h(33), 1)]),
            ..pending
        };
        assert!(e.observe(&point(82), 0, &write(None, Some(&bad))).is_err());
    }

    #[test]
    fn allocation_auxiliary_keys_never_create_fictitious_models_or_refunds() {
        let mut e = Evidence::default();
        let id = h(33);
        let point = point(83);
        let aux = |n: u64| Budget {
            epoch: 20,
            capital: u128::MAX,
            weight: PalwAllocationWeightV1::from_le_bytes(id.as_bytes()),
            reserved_sompi: u64::MAX - n,
        };
        e.budget(&point, 7, budget_key(LEAD, Some(id)), None, Some(aux(2))).unwrap();
        let unknown = e.report(1).unwrap();
        assert_eq!(unknown["unattributedFirstLeadWrites"], 1);
        assert_eq!(unknown["models"], json!([]));
        e.budget(&point, 6, budget_key(b"MISAKA/first-exec/pool/v1", None), None, Some(aux(3)))
            .unwrap();
        e.budget(&point, 5, budget_key(EXEC, Some(id)), Some(aux(4)), Some(aux(3)))
            .unwrap();
        e.budget(&point, 4, palw_allocation_blocks_key_v1(&id, 20), Some(aux(1)), None)
            .unwrap();
        e.budget(&point, 3, palw_allocation_history_key_v1(&id, 20), None, Some(aux(0)))
            .unwrap();
        let allocated = Budget {
            epoch: 20,
            capital: 99,
            ..Budget::default()
        };
        let charged = Budget {
            reserved_sompi: 23,
            ..allocated
        };
        e.budget(&point, 2, id, Some(charged), Some(allocated)).unwrap();
        e.budget(&point, 1, id, Some(allocated), Some(charged)).unwrap();
        e.budget(&point, 0, id, None, Some(allocated)).unwrap();
        let report = e.report(1).unwrap();
        assert_eq!(report["models"].as_array().unwrap().len(), 1);
        assert_eq!(report["auxiliaryWrites"], 1);
        assert_eq!(report["unattributedFirstLeadWrites"], 0);
        let m = &report["models"][0];
        assert_eq!(m["model"], json!(id));
        assert_eq!(m["allocation"]["writes"], 3);
        assert_eq!(m["reservedWrites"], 2);
        for name in ["blockReservation", "allocationSnapshot", "firstLead", "firstExec"] {
            assert_eq!(m[name]["writes"], 1);
        }
        assert_eq!(
            m["firstExec"]["earliest"]["details"]["new"]["capital"],
            json!(u128::MAX.to_string())
        );
        assert!(m["unused"].is_null());
        assert!(e.budget(&point, 0, h(12), None, Some(aux(3))).is_err());
        assert!(e.budget(&point, 0, h(12), None, Some(aux(0))).is_err());
    }
}
