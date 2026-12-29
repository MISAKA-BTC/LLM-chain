//! Read-only RFC-0012 §§3.1–3.2 projection on one selected common-admission state.
//! Keep the real assignment and epoch writers. Only their scratch journal is discarded.
use super::*;
use crate::palw_state_v2::{PalwBondStatusV2, PalwChainStateV2, PalwStateParamsV2};
use serde::{Deserialize, Serialize};

// Local RPC work bounds. Refuse a partial simulation, never limit consensus.
pub const REQUEST_BYTES: usize = 16 * 1024;
const MAX_MODELS: usize = 64;
const MAX_ROLLS: u64 = 8;
const MAX_ROWS: usize = 16_384;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Target {
    pub model: Hash64,
    /// Amount the owner permits moving from the primary model to this model
    /// if the single-model allocation fails. Zero means no transfer.
    pub split_sompi: u64,
    pub reward_sompi: u64,
    pub block_units: u64,
    pub user_escrow: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub bond: PalwBondKeyV2,
    pub primary: Hash64,
    pub amount_sompi: u64,
    pub sequence: u64,
    pub continuity: Vec<Target>,
}

pub type Assignment = Vec<(Hash64, u64)>;

impl Request {
    /// Also used by the signer. An RPC must never choose recipients or amounts.
    pub fn vector(&self, split: bool) -> Result<Assignment, &'static str> {
        if self.amount_sompi == 0 || self.sequence == 0 || self.continuity.len() > MAX_MODELS {
            return Err("invalid capital, sequence or continuity count");
        }
        let mut models = BTreeSet::new();
        let mut rest = self.amount_sompi;
        let mut v = vec![];
        for target in &self.continuity {
            if !models.insert(target.model)
                || (target.model == self.primary && target.split_sompi != 0)
                || (target.reward_sompi == 0 && target.block_units == 0)
            {
                return Err("duplicate model, empty demand or transfer to primary");
            }
            if target.split_sompi > 0 {
                rest = rest.checked_sub(target.split_sompi).ok_or("split exceeds owner grant")?;
                if split {
                    v.push((target.model, target.split_sompi));
                }
            }
        }
        if rest == 0 {
            return Err("split would remove primary allocation");
        }
        v.push((self.primary, if split { rest } else { self.amount_sompi }));
        v.sort_unstable_by_key(|p| p.0);
        Ok(v)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Room {
    pub reserved: u64,
    pub available: u64,
    pub shortage: u64,
    pub required_accrual: Option<u64>,
    pub reason: Option<String>,
}

fn room(accrued: u64, weight: PalwAllocationWeightV1, sum: PalwAllocationWeightV1, reserved: u64, ask: u64) -> Room {
    let available = palw_model_available_v1(accrued, &weight, &sum, reserved);
    let required_accrual = (|| {
        if ask == 0 || weight.is_zero() {
            return None;
        }
        let (p, overflow) = sum.overflowing_mul_u64(reserved.checked_add(ask)?);
        if overflow {
            return None;
        }
        let (q, rem) = p.div_rem(weight);
        if q > PalwAllocationWeightV1::from_u64(u64::MAX) {
            return None;
        }
        q.as_u64().checked_add(u64::from(!rem.is_zero()))
    })();
    let shortage = ask.saturating_sub(available);
    let reason = (shortage != 0).then(|| {
        {
            if weight.is_zero() {
                "zeroWeight"
            } else if required_accrual.is_none() {
                "accrualOverflow"
            } else if palw_model_available_v1(accrued, &weight, &sum, 0) >= ask {
                "reserved"
            } else {
                "insufficientAccrual"
            }
        }
        .to_string()
    });
    Room { reserved, available, shortage, required_accrual, reason }
}

/// Both axes must be reached in the same epoch. Future carves are unknown:
/// never turn a reward threshold into a predicted DAA or a spend authorization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FirstLead {
    pub dedicated_decision: Option<String>,
    pub block_units: u64,
    pub reward_sompi: u64,
    pub blocks: Room,
    pub reward: Room,
    pub earliest_conditional_daa: Option<u64>,
    pub required_epoch_reward_sompi: Option<u64>,
    pub recheck: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub model: Hash64,
    pub mining_authorized: bool,
    pub capital_sompi: String,
    pub weight: String,
    pub user_escrow: bool,
    pub reward: Option<Room>,
    pub blocks: Option<Room>,
    pub holds_continuity: bool,
    #[serde(default)]
    pub first_lead: Option<FirstLead>,
    /// Same selected-state status as the model-allocation view. Even a
    /// funded reservation still requires the signed quote and service checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_exec: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub daa: u64,
    pub epoch: u64,
    pub accrued_sompi: u64,
    /// Aggregate current-epoch reward headroom, excluding user escrow.
    /// This is not a grant against a particular producer's bond window.
    pub epoch_room: Option<Room>,
    pub sum_weight: String,
    pub bootstrap: bool,
    pub models: Vec<Model>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scenario {
    pub assignments: Assignment,
    pub first_positive_daa: Option<u64>,
    pub promotion_daa: u64,
    pub observations: Vec<Snapshot>,
    /// Still in bootstrap after promotion. Even the first denominator
    /// cannot be predicted from these observations.
    pub unresolved_bootstrap: bool,
    /// This alternative is illustrative only. Signing it would replace an
    /// existing effective or pending allocation with a smaller amount.
    pub reduces_existing: bool,
    pub hold: bool,
}

/// Independent snapshot of the *named* bond. Only current, settled
/// capacity is included; another producer must supply its own bond facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeadCapacity {
    pub open_slots: u32,
    pub claims: u64,
    pub block_units: u64,
    pub reward_sompi: u64,
    pub uncommitted_liability_sompi: u64,
    /// An assignment contains neither a signed service reservation nor
    /// its deadlines. Unknown must never be interpreted as an available slot.
    pub service_slots: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub request: Request,
    pub tip_block: Hash64,
    pub candidate_daa: u64,
    pub policy_version: u16,
    pub policy_digest: Hash64,
    pub current: Snapshot,
    pub current_bond: LeadCapacity,
    pub original: Scenario,
    pub replanned: Option<Scenario>,
}

impl Report {
    pub fn checked_vector(&self, request: &Request, tip: Hash64) -> Result<Assignment, &'static str> {
        if self.tip_block != tip || &self.request != request {
            return Err("capital projection differs from selected tip or owner intent");
        }
        let split = self.original.hold;
        let selected = if split { self.replanned.as_ref().ok_or("capital continuity hold")? } else { &self.original };
        let v = request.vector(split)?;
        let models: BTreeSet<_> = self.current.models.iter().map(|m| m.model).collect();
        if models.len() != self.current.models.len()
            || !models.contains(&request.primary)
            || request.continuity.iter().any(|t| !models.contains(&t.model))
            || selected.observations.first().is_none_or(|s| s.daa != self.candidate_daa)
            || selected.observations.windows(2).any(|w| w[0].daa >= w[1].daa || w[0].epoch > w[1].epoch)
            || selected.observations.iter().any(|s| !s.models.iter().map(|m| m.model).eq(models.iter().copied()))
        {
            return Err("incomplete capital projection or inconsistent selected model set");
        }
        if selected.hold
            || selected.reduces_existing
            || selected.unresolved_bootstrap
            || selected.assignments != v
            || !selected.observations.iter().any(|s| s.daa == selected.promotion_daa)
            || selected.observations.iter().any(|s| {
                s.epoch_room.as_ref().is_some_and(|r| r.shortage != 0) || s.models.iter().any(|r| r.holds_continuity)
            })
        {
            return Err("capital continuity hold: inspect capital-preflight and recheck selected state");
        }
        Ok(v)
    }
}

type Verifier = BTreeMap<PalwBondKeyV2, BTreeMap<Hash64, u64>>;

struct Projection<'a> {
    exec: Option<(&'a PalwChainStateV2, first_exec::Schedule, u64, Option<u64>)>,
    migration: &'a dyn Fn(&PalwBondBudgetStateV1, u64) -> Result<Option<BTreeMap<Hash64, u64>>, &'static str>,
    rule: &'a dyn Fn(&PalwBondBudgetStateV1, u64, Option<&BTreeMap<Hash64, u64>>) -> Result<Option<first_lead::Rule>, &'static str>,
    mirror: &'a PalwBondBudgetMirrorV1,
    policy: &'a PalwModelAllocationPolicyV1,
    models: BTreeSet<Hash64>,
    verifier: Verifier,
    capital: &'a dyn Fn(&PalwBondKeyV2) -> (u64, bool),
    authorized: &'a dyn Fn(Hash64, u64) -> bool,
    // New work must be compatible at the projected point. Keep the
    // established allocation rule independent of this intake check.
    input_ready: &'a dyn Fn(Hash64, u64) -> bool,
    request: &'a Request,
}

impl Projection<'_> {
    fn snapshot(&self, b: &PalwBondBudgetStateV1, daa: u64) -> Result<Snapshot, &'static str> {
        let e = b.header.allocation.ok_or("missing selected allocation")?;
        let bootstrap = e.sum_a.is_zero();
        let normal_reward = first_lead::ordinary(b, e.index, e.accrued_sompi, false);
        let rule = (self.rule)(b, daa, None)?;
        let plan = |model| rule.as_ref().and_then(|r| r.plans.iter().find(|p| p.model == model));
        let ready = self.exec.filter(|(_, schedule, _, _)| schedule.active_at(daa))
            .and_then(|(state, _, _, _)| first_exec::current_ready(state, daa).ok());
        let dedicated = |t: &Target| {
            if !t.user_escrow && t.block_units == 0 && self.exec.is_some() {
                return ready == Some(true) && first_exec::current_pool(b, self.mirror, daa)
                    && first_exec::matches(b, t.model, t.reward_sompi);
            }
            !t.user_escrow
                && t.block_units == PALW_BUDGET_BLOCK_UNIT_V1
                && plan(t.model).is_some_and(|p| p.reward_sompi == t.reward_sompi && p.usable(b, daa))
        };
        let mut models = Vec::new();
        for &model in &self.models {
            let row = b.model_row(&model).filter(|r| r.epoch == e.index && !PalwBondBudgetStateV1::is_allocation_aux_row_v1(r));
            let weight = row.map_or(PalwAllocationWeightV1::ZERO, |r| r.weight);
            let target = self.request.continuity.iter().find(|t| t.model == model);
            let user_escrow = target.is_some_and(|t| t.user_escrow);
            let mining_authorized = (self.authorized)(model, daa) && (self.input_ready)(model, daa);
            let reward = (!bootstrap).then(|| {
                room(
                    normal_reward,
                    weight,
                    e.sum_a,
                    row.map_or(0, |r| r.reserved_sompi),
                    target.filter(|t| !t.user_escrow).map_or(0, |t| t.reward_sompi),
                )
            });
            let blocks = if b.model_block_room_v1(self.policy, &model, daa).is_some() {
                let reserved = b
                    .models
                    .get(&palw_allocation_blocks_key_v1(&model, e.index))
                    .map_or(0, |r| u64::try_from(r.capital).unwrap_or(u64::MAX));
                let accrued = daa.saturating_sub(e.start_daa).saturating_add(1).saturating_mul(PALW_BUDGET_BLOCK_UNIT_V1);
                Some(room(
                    first_lead::ordinary(b, e.index, accrued, true),
                    weight,
                    e.sum_a,
                    reserved,
                    target.filter(|t| !t.user_escrow).map_or(0, |t| t.block_units),
                ))
            } else {
                None
            };
            // Show every model but apply continuity holds only to the owner's
            // primary and explicit targets. Existing allocations on this bond
            // are protected independently by the replacement check in simulate.
            let holds_continuity = (!mining_authorized && (model == self.request.primary || target.is_some()))
                || (!target.is_some_and(dedicated)
                    && (reward.as_ref().is_some_and(|r| r.shortage > 0) || blocks.as_ref().is_some_and(|r| r.shortage > 0)));
            let first_lead = match (target, &blocks, &reward) {
                (Some(t), _, _) if t.block_units == 0 && self.exec.is_some() => None,
                (Some(t), Some(units), Some(funds)) if !t.user_escrow => {
                    let block_units = PALW_BUDGET_BLOCK_UNIT_V1;
                    let accrued = first_lead::ordinary(
                        b,
                        e.index,
                        daa.saturating_sub(e.start_daa).saturating_add(1).saturating_mul(block_units),
                        true,
                    );
                    let blocks = room(accrued, weight, e.sum_a, units.reserved, block_units);
                    let boundary = self.mirror.next_allocation_boundary(daa).ok_or("allocation boundary overflow")?;
                    let required = funds.required_accrual.and_then(|n| first_lead::required_gross(b, e.index, n, false));
                    let first = blocks
                        .required_accrual
                        .and_then(|n| first_lead::required_gross(b, e.index, n, true))
                        .and_then(|n| e.start_daa.checked_add(n.div_ceil(block_units).checked_sub(1)?))
                        .map(|d| d.max(daa))
                        .filter(|&d| d < boundary);
                    let recheck = if dedicated(t) && mining_authorized {
                        "verifyIndependentBondAndService"
                    } else if !mining_authorized {
                        "miningAuthorization"
                    } else if t.reward_sompi == 0 {
                        "missingLeadPrice"
                    } else if weight.is_zero() {
                        "allocationRoll"
                    } else if first.is_none() || required.is_none() {
                        "newAllocationOrRelease"
                    } else if blocks.shortage != 0 || funds.shortage != 0 {
                        "accrualOrRelease"
                    } else {
                        "verifyIndependentBondAndService"
                    };
                    Some(FirstLead {
                        dedicated_decision: plan(model).and_then(|p| p.decision(b)).map(String::from),
                        block_units,
                        reward_sompi: t.reward_sompi,
                        blocks,
                        reward: funds.clone(),
                        earliest_conditional_daa: if dedicated(t) && mining_authorized {
                            Some(daa)
                        } else {
                            first.filter(|_| mining_authorized && t.reward_sompi != 0 && required.is_some())
                        },
                        required_epoch_reward_sompi: if dedicated(t) { Some(0) } else { required },
                        recheck: recheck.to_string(),
                    })
                }
                _ => None,
            };
            models.push(Model {
                first_exec: self.exec.and_then(|_| first_exec::intake_view(b, model, false, mining_authorized, ready)),
                first_lead,
                model,
                mining_authorized,
                capital_sompi: row.map_or(0, |r| r.capital).to_string(),
                weight: weight.to_string(),
                user_escrow,
                reward,
                blocks,
                holds_continuity,
            });
        }
        let epoch_room = if bootstrap {
            None
        } else {
            let reserved = b
                .models
                .values()
                .filter(|r| r.epoch == e.index && !PalwBondBudgetStateV1::is_allocation_aux_row_v1(r))
                .try_fold(0u64, |n, r| n.checked_add(r.reserved_sompi))
                .ok_or("epoch reservation overflow")?;
            let ask = self
                .request
                .continuity
                .iter()
                .filter(|t| !t.user_escrow && !dedicated(t))
                .try_fold(0u64, |n, t| n.checked_add(t.reward_sompi))
                .ok_or("total demand overflow")?;
            let one = PalwAllocationWeightV1::from_u64(1);
            Some(room(normal_reward, one, one, reserved, ask))
        };
        Ok(Snapshot {
            daa,
            epoch_room,
            epoch: e.index,
            accrued_sompi: e.accrued_sompi,
            sum_weight: e.sum_a.to_string(),
            bootstrap,
            models,
        })
    }

    // Replay selected holds at each observation, including the last DAA
    // before a roll. Expiry and eligibility can change within one epoch.
    // No future worker income, additional votes or service receipts.
    fn project_tick(
        &self,
        b: &mut PalwBondBudgetStateV1,
        daa: u64,
        pending: Option<&BTreeMap<Hash64, u64>>,
        journal: &mut Vec<PalwBudgetWriteV1>,
    ) -> Result<(), &'static str> {
        if let Some((state, fence, price, cut)) = self.exec {
            first_exec::tick(b, state, self.mirror, fence, price, daa, cut, 0, journal)?;
        }
        if let Some(rule) = (self.rule)(b, daa, pending)? {
            rule.apply(b, self.mirror, daa, |m| (self.authorized)(m, daa), journal)?;
        }
        journal.clear();
        Ok(())
    }

    fn simulate(&self, base: &PalwBondBudgetStateV1, now: u64, assignments: Assignment) -> Result<Scenario, &'static str> {
        let req = self.request;
        let (capital, active) = (self.capital)(&req.bond);
        if !active {
            return Err("inactive bond");
        }
        let at = self.mirror.allocation_epoch_at(now).ok_or("inactive allocation")?;
        let due = self.policy.assignment_promotion_epoch(at);
        let mut b = PalwBondBudgetStateV1::from_header(base.header.clone());
        b.models.clone_from(&base.models);
        b.assignments.clone_from(&base.assignments);
        if self.exec.is_some() && first_exec::needs_census(base) {
            // The activation census must also see earlier ordinary attempts,
            // cancellations and transferred offers with zero current balance.
            b.claims.clone_from(&base.claims);
        }
        let epoch = b.header.allocation.ok_or("missing allocation epoch")?;
        if at < epoch.index || due.checked_sub(epoch.index).is_none_or(|n| n > MAX_ROLLS) {
            return Err("allocation horizon outside projection bounds");
        }
        let mut reduces_existing = false;
        let mut first_positive_daa = None;
        let mut observations = vec![];
        let mut journal = vec![];
        let mut daa = now;
        for index in at..=due {
            let mut pending = None;
            if index != epoch.index {
                pending = (self.migration)(&b, index)?;
                b.roll_common_epoch(
                    self.policy,
                    index,
                    daa,
                    self.capital,
                    &self.verifier,
                    |m, c| if (self.authorized)(*m, daa) { c } else { 0 },
                    &mut journal,
                );
                journal.clear();
            }
            self.project_tick(&mut b, daa, pending.as_ref(), &mut journal)?;
            if index == at {
                // Tag 140 is applied AFTER this candidate's tick.
                if let Some(prior) = b.assignment_row(&req.bond) {
                    for (id, amount) in prior.pending.iter().flatten().chain(&prior.effective) {
                        if !assignments.iter().any(|(m, a)| m == id && a >= amount) {
                            // Still calculate the denied single-model counterfactual
                            // if the owner supplied an alternative preserving the row.
                            if assignments == req.vector(true)? {
                                return Err("would reduce existing or pending allocation");
                            }
                            reduces_existing = true;
                        }
                    }
                }
                b.assign(self.policy, req.bond, &assignments, req.sequence, capital, at, |m| self.models.contains(m), &mut journal)
                    .map_err(|_| "invalid capital vector, amount or sequence")?;
            }
            if !b.allocation_bootstrapping_v1() && first_positive_daa.is_none() && epoch.sum_a.is_zero() {
                first_positive_daa = Some(daa);
            }
            observations.push(self.snapshot(&b, daa)?);
            let next = self.mirror.next_allocation_boundary(daa).ok_or("allocation boundary overflow")?;
            if index == due {
                if daa + 1 < next {
                    self.project_tick(&mut b, daa + 1, None, &mut journal)?;
                    observations.push(self.snapshot(&b, daa + 1)?);
                }
                break;
            }
            if daa < next - 1 {
                self.project_tick(&mut b, next - 1, None, &mut journal)?;
                observations.push(self.snapshot(&b, next - 1)?);
            }
            daa = next;
        }
        // A primary-only assignment can itself remedy a missing share. Its
        // positive weight is required at promotion, not before the seasoning
        // interval. A missing share for an unrelated class is diagnostic only.
        if req.continuity.is_empty() && b.model_row(&req.primary).is_none_or(|r|
            r.epoch != due || PalwBondBudgetStateV1::is_allocation_aux_row_v1(r) || r.weight.is_zero())
        {
            for snapshot in observations.iter_mut().filter(|s| s.epoch == due) {
                let primary = snapshot.models.iter_mut().find(|m| m.model == req.primary).ok_or("missing primary model")?;
                primary.holds_continuity = true;
            }
        }
        let unresolved_bootstrap = b.allocation_bootstrapping_v1();
        let hold = reduces_existing
            || unresolved_bootstrap
            || observations
                .iter()
                .any(|s| s.epoch_room.as_ref().is_some_and(|r| r.shortage != 0) || s.models.iter().any(|m| m.holds_continuity));
        Ok(Scenario {
            assignments,
            first_positive_daa,
            promotion_daa: daa,
            observations,
            unresolved_bootstrap,
            reduces_existing,
            hold,
        })
    }
}

pub fn policy_digest(policy: &PalwModelAllocationPolicyV1) -> Result<Hash64, &'static str> {
    Ok(keyed64(b"MISAKA/capital-preview/v1", &[&borsh::to_vec(policy).map_err(|_| "allocation encoding")?]))
}

pub fn inspect(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    network: &Params,
    now: u64,
    req: &Request,
) -> Result<Report, &'static str> {
    inspect_at(state, params, network, now, req, None)
}

/// The pinned header authenticates the parent. A post-tip RPC report may
/// confirm an independently safe assignment, never grant additional capacity.
pub fn checked_first_assignment(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    network: &Params,
    req: &Request,
    selected: &Report,
    header: &crate::header::Header,
    subsidy: u64,
) -> Result<Assignment, &'static str> {
    let parent = state.last_point().ok_or("missing authenticated parent")?;
    if req.sequence != 1 || state.bond_budget().and_then(|b| b.assignment_row(&req.bond)).is_some() {
        return Err("first assignment requires an unassigned parent bond");
    }
    let sink = crate::hashing::header::hash(header);
    let now = selected.candidate_daa;
    let assignment = selected.checked_vector(req, sink)?;
    let prior = inspect(state, params, network, now, req)?;
    if prior.checked_vector(req, parent.block)? != assignment {
        return Err("assignment differs between authenticated parent and selected tip");
    }
    // Mirror palw_escrow_for_carrier_at. This is the already selected
    // carrier's carve, never a projection of the next block subsidy.
    let daa = header.daa_score;
    let base = crate::palw_attempt_material_v3::native_attempt_base_v3(&header.palw_commitment)
        .is_ok_and(|e| e.attempt.class_id == params.base_class_id());
    let escrow = if network.palw_dns_retired_at(daa) && !base {
        Some(crate::palw_reward_v2::PalwRewardParamsV2::new(920).expect("fixed schedule"))
    } else {
        crate::config::params::palw_overlay_escrow_carve_at_v1(network.palw_overlay_carve_fence(), daa, daa)
    };
    let carve = params.worker_carve_at(subsidy, escrow);
    let expected = inspect_at(state, params, network, now, req, Some((sink, daa, carve)))?;
    if &expected != selected {
        return Err("capital state changed at selected tip; retry with the next authenticated parent");
    }
    Ok(assignment)
}

fn inspect_at(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    network: &Params,
    now: u64,
    req: &Request,
    child: Option<(Hash64, u64, u64)>,
) -> Result<Report, &'static str> {
    let tip = state.last_point().ok_or("no selected PALW tip")?;
    let mirror = params.bond_budget().ok_or("missing bond policy")?;
    let policy = mirror.allocation_at(now).ok_or("inactive allocation")?;
    let budget = state.bond_budget().ok_or("missing selected budget")?;
    if !network.palw_common_admission_active_at(now)
        || !mirror.active_at(now)
        || (!policy.equal_weights() && policy.average.is_none())
        || now < tip.daa_score
        || budget.header.policy_digest != mirror.policy.digest()
    {
        return Err("requires selected common-admission V3 policy");
    }
    policy.validate()?;
    if budget.models.len() > MAX_ROWS || budget.assignments.len() > MAX_ROWS || budget.claims.len() > MAX_ROWS {
        return Err("projection input exceeds local capacity");
    }
    if let Some(fence) = params.first_exec_schedule()
        && (params.first_lead_policy.is_none() || !fence.exec_state_matches(tip.daa_score, state))
    {
        return Err("missing or stale selected first EXEC allocation");
    }
    let models: BTreeSet<_> = state.class_ids().into_iter().collect();
    if models.len() > MAX_MODELS || !models.contains(&req.primary) || req.continuity.iter().any(|t| !models.contains(&t.model)) {
        return Err("unknown or excessive projection models");
    }
    let capital =
        |bond: &PalwBondKeyV2| state.bond(bond).map_or((0, false), |b| (b.collateral, matches!(b.status, PalwBondStatusV2::Active)));
    let authorized = |model, daa| state.model_mining_authorized_at_cut(model, daa, network.palw_current_protocol_cut());
    let projection = Projection {
        exec: params.first_exec_schedule().zip(params.first_lead_policy)
            .map(|(f, card)| (state, f, f.quote(card), network.palw_current_protocol_cut())),
        migration: &|book, index| if let Some(fence) = params.first_lead_testnet12 {
            first_lead::t12::migration(state, book, mirror, index, fence).map(Some)
        } else {
            Ok(None)
        },
        rule: &|book, daa, pending| first_lead::approved_rule(params, state, book, daa, pending),
        mirror,
        policy,
        models,
        verifier: if policy.includes_verifier() {
            state.bond_budget_verifier_capital_v1()
        } else {
            BTreeMap::new()
        },
        capital: &capital,
        authorized: &authorized,
        input_ready: &|model, daa| {
            if network.palw_fast_final600_at(daa).is_some_and(|p| p.meter.is_some()) {
                return state.paid_model_input_at(network, model, daa).is_ok_and(|input| input.is_some());
            }
            // Earlier common-admission contracts can also name a registered
            // TIR decision. Other allocation profiles retain their own rules.
            if network.palw_current_protocol_active_at(daa)
                && let Some((block, vote)) = state.effective_admission_receipt_at_cut(model, daa, network.palw_current_protocol_cut())
            {
                return state.paid_decision_matches(network, model, daa, block, &vote);
            }
            true
        },
        request: req,
    };
    if let Some((block, daa, carve)) = child {
        if block == tip.block || daa < tip.daa_score || daa > now || !network.palw_common_admission_active_at(daa) {
            return Err("invalid selected capital successor");
        }
        projection.after_tick(budget, block, daa, carve, now)
    } else {
        projection.report(budget, tip.block, tip.daa_score, now)
    }
}

impl Projection<'_> {
    fn after_tick(
        &self,
        budget: &PalwBondBudgetStateV1,
        block: Hash64,
        daa: u64,
        carve: u64,
        now: u64,
    ) -> Result<Report, &'static str> {
        let epoch = budget.header.allocation.ok_or("missing allocation epoch")?;
        if self.mirror.allocation_epoch_at(daa) != Some(epoch.index) {
            return Err("allocation epoch changed; retry with the next authenticated parent");
        }
        let mut next = PalwBondBudgetStateV1::from_header(budget.header.clone());
        next.models.clone_from(&budget.models);
        if let Some(row) = budget.bonds.get(&self.request.bond) {
            next.bonds.insert(self.request.bond, *row);
        }
        next.assignments.clone_from(&budget.assignments);
        let carve = next.accrue_realized(carve, &mut vec![]);
        if let Some((state, fence, price, cut)) = self.exec {
            // Only the concrete selected edge may earn another carve. Never
            // manufacture future income in the hypothetical capital rolls.
            if first_exec::needs_census(budget) {
                next.claims.clone_from(&budget.claims);
            }
            first_exec::tick(&mut next, state, self.mirror, fence, price, daa, cut, carve, &mut vec![])?;
        }
        if let Some(rule) = (self.rule)(&next, daa, None)? {
            rule.apply(&mut next, self.mirror, daa, |m| (self.authorized)(m, daa), &mut vec![])?;
        }
        self.report(&next, block, daa, now)
    }

    fn capacity(&self, budget: &PalwBondBudgetStateV1) -> LeadCapacity {
        let (capital, active) = (self.capital)(&self.request.bond);
        let capital = if active { capital } else { 0 };
        let caps = palw_bond_budget_caps_v1(&self.mirror.policy, capital);
        let row = budget.bonds.get(&self.request.bond).copied().unwrap_or_default();
        LeadCapacity {
            open_slots: if active { self.mirror.policy.max_open_claims_per_bond.saturating_sub(row.open_claims) } else { 0 },
            claims: caps.claims.saturating_sub(row.window.claims),
            block_units: caps.block_units.saturating_sub(row.window.block_units),
            reward_sompi: caps.reward_sompi.saturating_sub(row.window.reward_sompi),
            uncommitted_liability_sompi: (capital as u128).saturating_sub(row.open_liability_sompi) as u64,
            service_slots: None,
        }
    }

    fn report(&self, budget: &PalwBondBudgetStateV1, block: Hash64, daa: u64, now: u64) -> Result<Report, &'static str> {
        let req = self.request;
        let original = self.simulate(budget, now, req.vector(false)?)?;
        let split = req.vector(true)?;
        let replanned = if original.hold && split != original.assignments { Some(self.simulate(budget, now, split)?) } else { None };
        Ok(Report {
            request: req.clone(),
            tip_block: block,
            candidate_daa: now,
            policy_version: self.policy.version,
            policy_digest: policy_digest(self.policy)?,
            current: self.snapshot(budget, daa)?,
            current_bond: self.capacity(budget),
            original,
            replanned,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::TransactionOutpoint;
    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }
    fn bond(i: u32) -> PalwBondKeyV2 {
        PalwBondKeyV2(TransactionOutpoint::new(h(50), i))
    }
    fn mirror() -> PalwBondBudgetMirrorV1 {
        PalwBondBudgetMirrorV1 {
            from_daa: 0,
            policy: PalwBondBudgetPolicyV1::unapproved_probe_v1(),
            allocation: Some((0, palw_model_bond_allocation_estimate_v1())),
        }
    }
    fn owner() -> Request {
        Request {
            bond: bond(1),
            primary: h(1),
            amount_sompi: 7000,
            sequence: 1,
            continuity: (1..=7)
                .map(|n| Target {
                    model: h(n),
                    split_sompi: if n == 1 { 0 } else { 1000 },
                    reward_sompi: 0,
                    block_units: 100_000,
                    user_escrow: false,
                })
                .collect(),
        }
    }
    fn setup(m: &PalwBondBudgetMirrorV1) -> PalwBondBudgetStateV1 {
        let mut b = PalwBondBudgetStateV1::new(0, &m.policy);
        b.roll_common_epoch(m.allocation_at(0).unwrap(), 0, 0, |_| (7000, true), &BTreeMap::new(), |_, a| a, &mut vec![]);
        b
    }
    fn project<'a>(m: &'a PalwBondBudgetMirrorV1, req: &'a Request) -> Projection<'a> {
        Projection {
            exec: None,
            migration: &|_, _| Ok(None),
            rule: &|_, _, _| Ok(None),
            mirror: m,
            policy: m.allocation_at(m.from_daa).unwrap(),
            models: (1..=7).map(h).collect(),
            verifier: BTreeMap::new(),
            capital: &|_| (7000, true),
            authorized: &|_, _| true,
            input_ready: &|_, _| true,
            request: req,
        }
    }
    #[test]
    fn first_exec_only_uses_the_realized_increment_on_a_saturated_plateau() {
        let m = mirror();
        let mut b = setup(&m);
        let mut j = vec![];
        let before = b.header.allocation.unwrap().accrued_sompi;
        assert_eq!(b.accrue_realized(u64::MAX - before - 2, &mut j), u64::MAX - before - 2);
        let original = b.header.clone();
        j.clear();
        assert_eq!(b.accrue_realized(5, &mut j), 2);
        assert_eq!(b.accrue_realized(5, &mut j), 0);
        assert_eq!(b.header.allocation.unwrap().accrued_sompi, u64::MAX);
        assert_eq!(j.len(), 1);
        assert!(matches!(&j[0], PalwBudgetWriteV1::Header { old: Some(old), new: Some(new) }
            if old == &original && new == &b.header));
        let mut empty = PalwBondBudgetStateV1::new(0, &m.policy);
        assert_eq!(empty.accrue_realized(5, &mut j), 0);
        assert_eq!(j.len(), 1);
    }

    #[test]
    fn exact_room_and_required_accrual() {
        let w = PalwAllocationWeightV1::from_u64;
        assert_eq!(room(0, w(3), w(4), 1, 2).shortage, 2);
        assert_eq!(room(11, w(3), w(4), 1, 2).available, 7);
        let row = room(11, w(1), w(4), 1, 2);
        assert_eq!((row.available, row.shortage, row.required_accrual), (1, 1, Some(12)));
        assert_eq!(row.reason.as_deref(), Some("reserved"));
        assert_eq!(room(12, w(1), w(4), 1, 2).shortage, 0);
        assert_eq!(room(u64::MAX, w(0), w(4), 0, 2).required_accrual, None);
        assert_eq!(room(u64::MAX, w(1), w(4), u64::MAX, 1).required_accrual, None);
    }
    #[test]
    fn v4_projection_uses_the_same_weights_as_the_selected_fold() {
        let mut m = mirror();
        m.allocation = Some((0, PalwModelAllocationPolicyV1::equal_weight_v4()));
        let req = owner();
        let input = setup(&m);
        let view = project(&m, &req).simulate(&input, 719, req.vector(true).unwrap()).unwrap();
        let due = view.observations.iter().find(|s| s.epoch == 2).unwrap();
        assert_eq!(due.sum_weight, PalwAllocationWeightV1::from_u64(7).to_string());
        assert!(due.models.iter().all(|m| m.weight == PalwAllocationWeightV1::from_u64(1).to_string()));
        assert!(input.models.is_empty());
    }

    #[test]
    fn incompatible_new_input_holds_only_its_model_without_reallocating_capital() {
        let m = mirror();
        let req = owner();
        let mut projection = project(&m, &req);
        let budget = setup(&m);
        let baseline = projection.simulate(&budget, 719, req.vector(true).unwrap()).unwrap();
        assert!(!baseline.hold);
        projection.input_ready = &|model, daa| model != h(2) || daa < 1440;
        let held = projection.simulate(&budget, 719, req.vector(true).unwrap()).unwrap();
        assert!(held.hold);
        for (before, after) in baseline.observations.iter().zip(&held.observations) {
            assert_eq!(before.sum_weight, after.sum_weight);
            assert_eq!(before.epoch_room, after.epoch_room);
            for (old, row) in before.models.iter().zip(&after.models) {
                if row.model == h(2) && after.daa >= 1440 {
                    assert!(!row.mining_authorized && row.holds_continuity);
                    assert_eq!(row.capital_sompi, old.capital_sompi);
                    assert_eq!(row.weight, old.weight);
                } else {
                    assert_eq!(old, row);
                }
            }
        }
    }

    #[test]
    fn one_bond_seven_models_replan_without_future_income() {
        let m = mirror();
        let req = owner();
        let p = project(&m, &req);
        let b = setup(&m);
        let before = b.root_parts();
        let original = p.simulate(&b, 719, req.vector(false).unwrap()).unwrap();
        let split = p.simulate(&b, 719, req.vector(true).unwrap()).unwrap();
        assert_eq!(original.first_positive_daa, Some(1440));
        assert!(original.hold);
        assert!(!split.hold);
        let points = &split.observations;
        assert_eq!(points.iter().map(|s| s.daa).collect::<Vec<_>>(), [719, 720, 1439, 1440, 1441]);
        assert!(points[2].bootstrap);
        assert!(!points[3].bootstrap);
        for r in &points[3].models {
            assert_eq!(r.capital_sompi, "142");
            assert_eq!(r.blocks.as_ref().unwrap().available, 142857);
            assert_eq!(r.reward.as_ref().unwrap().available, 0);
        }
        assert_eq!(b.root_parts(), before);
        let report = Report {
            request: req.clone(),
            tip_block: h(99),
            candidate_daa: 719,
            policy_version: 3,
            policy_digest: h(55),
            current: p.snapshot(&b, 718).unwrap(),
            current_bond: p.capacity(&b),
            original,
            replanned: Some(split),
        };
        let wire = serde_json::to_vec(&report).unwrap();
        let mut decoded: Report = serde_json::from_slice(&wire).unwrap();
        assert_eq!(decoded.checked_vector(&req, h(99)).unwrap(), req.vector(true).unwrap());
        assert!(decoded.checked_vector(&req, h(100)).is_err());
        let mut missing = decoded.clone();
        missing.replanned.as_mut().unwrap().observations[3].models.pop();
        assert!(missing.checked_vector(&req, h(99)).is_err());
        let mut reversed = decoded.clone();
        reversed.replanned.as_mut().unwrap().observations.swap(1, 2);
        assert!(reversed.checked_vector(&req, h(99)).is_err());
        decoded.replanned.as_mut().unwrap().assignments[0].1 += 1;
        assert!(decoded.checked_vector(&req, h(99)).is_err());
        // At the boundary the tag follows, never precedes, the tick.
        assert_eq!(p.simulate(&b, 720, req.vector(true).unwrap()).unwrap().promotion_daa, 2160);
    }
    #[test]
    fn simultaneous_first_pool_projection_reports_partial_activation() {
        let m = mirror();
        let mut req = owner();
        for t in &mut req.continuity {
            t.block_units = PALW_BUDGET_BLOCK_UNIT_V1;
            t.reward_sompi = 23;
        }
        let plans: Vec<_> = (1..=7)
            .map(|i| first_lead::Plan {
                model: h(i),
                first_id: h(100 + i),
                market_position: 8 - i,
                owner_epoch: 2,
                expires_exclusive: 1500,
                reward_sompi: 23,
            })
            .collect();
        let rule = |_: &PalwBondBudgetStateV1, daa, _: Option<&BTreeMap<Hash64, u64>>| {
            Ok((1440..2160).contains(&daa).then_some(first_lead::Rule {
                epoch: 2,
                plans: plans.clone(),
                first_blocks: 2 * PALW_BUDGET_BLOCK_UNIT_V1,
                first_reward: 23,
                total_reward: 230,
                actual_carve: false,
            }))
        };
        let mut p = project(&m, &req);
        p.rule = &rule;
        let split = p.simulate(&setup(&m), 719, req.vector(true).unwrap()).unwrap();
        let due = &split.observations[3];
        assert_eq!(due.accrued_sompi, 0);
        for model in &due.models {
            let lead = model.first_lead.as_ref().unwrap();
            if model.model == h(7) {
                assert_eq!(lead.dedicated_decision.as_deref(), Some("reserved"));
                assert_eq!(lead.earliest_conditional_daa, Some(1440));
                assert!(!model.holds_continuity);
            } else {
                assert_eq!(lead.dedicated_decision.as_deref(), Some("reward"));
                assert_eq!(lead.required_epoch_reward_sompi, Some(179));
                assert_eq!(lead.earliest_conditional_daa, Some(1447));
                assert!(model.holds_continuity);
            }
        }
    }
    #[test]
    fn preflight_replays_first_exec_eligibility_on_roll_without_minting_income() {
        let mut m = mirror();
        let origin = 18_400;
        let now = first_lead::t12::FROM;
        m.from_daa = origin;
        m.allocation.as_mut().unwrap().0 = origin;
        let f = first_lead::Testnet12Fence {
            prior_params: crate::Hash::from_u64_word(1),
            prior_schedule: crate::Hash::from_u64_word(2),
            genesis: h(3),
            activation_daa: now,
            openings: [None; 7],
            exec_history: Some(first_lead::ExecHistory {
                through_daa: now - 1, selected_block: h(4), census: h(5), unused_mask: 0,
            }),
        };
        let mut req = owner();
        req.continuity.truncate(1);
        req.continuity[0].block_units = 0;
        req.continuity[0].reward_sompi = 5;
        let state = PalwChainStateV2::genesis();
        let mut b = PalwBondBudgetStateV1::new(origin, &m.policy);
        let policy = m.allocation_at(now).unwrap();
        let epoch = m.allocation_epoch_at(now).unwrap();
        b.roll_epoch_v3(policy, epoch, now, |_| (7000, true), &BTreeMap::new(), |_, a| a, &mut vec![]);
        first_exec::prefunded_listing_for_test(&mut b, req.primary, 5);
        let before = b.clone();
        let mut p = project(&m, &req);
        p.exec = Some((&state, f.into(), 5, Some(0)));
        let next = m.next_allocation_boundary(now).unwrap();
        let report = p.report(&b, h(8), next - 1, next).unwrap();
        let status = |s: &Snapshot| {
            let model = s.models.iter().find(|r| r.model == req.primary).unwrap();
            model.first_exec.as_ref().unwrap()["status"].as_str().unwrap().to_owned()
        };
        assert_eq!(status(&report.current), "reserved");
        assert_eq!(report.original.observations[0].epoch, epoch + 1);
        // The selected service no longer authorizes the model. A stale
        // two-epoch grant must disappear at the first simulated tick.
        for observation in &report.original.observations {
            assert_eq!(status(observation), "expired");
            assert_eq!(observation.accrued_sompi, 0);
        }
        assert!(report.checked_vector(&req, h(8)).is_err());
        assert_eq!(b, before);
    }

    #[test]
    fn first_lead_requires_both_axes_in_one_epoch() {
        let m = mirror();
        let mut req = owner();
        for t in &mut req.continuity {
            t.block_units = PALW_BUDGET_BLOCK_UNIT_V1;
            t.reward_sompi = 23;
        }
        let p = project(&m, &req);
        let mut budget = setup(&m);
        let mut used = PalwBudgetBondRowV1::default();
        used.window.block_units = 99;
        used.open_liability_sompi = 300;
        budget.bonds.insert(req.bond, used);
        let report = p.report(&budget, h(8), 718, 719).unwrap();
        assert_eq!(report.current_bond.block_units, 6901);
        assert_eq!(report.current_bond.uncommitted_liability_sompi, 6700);
        assert!(report.current_bond.service_slots.is_none());
        assert_eq!(p.after_tick(&budget, h(9), 719, 0, 720).unwrap().current_bond, report.current_bond);
        let split = report.replanned.as_ref().unwrap();
        let due = &split.observations[3];
        assert!(split.hold && report.checked_vector(&req, h(8)).is_err());
        for model in &due.models {
            let lead = model.first_lead.as_ref().unwrap();
            assert_eq!(lead.earliest_conditional_daa, Some(1446));
            assert_eq!(lead.required_epoch_reward_sompi, Some(161));
            assert_eq!(lead.blocks.shortage, 857143);
            assert_eq!(lead.reward.shortage, 23);
            assert_eq!(lead.recheck, "accrualOrRelease");
        }
        assert_eq!(
            report.original.observations[3]
                .models
                .iter()
                .filter(|m| m.first_lead.as_ref().unwrap().earliest_conditional_daa.is_none())
                .count(),
            6
        );
    }
    #[test]
    fn authenticated_parent_and_post_tip_are_distinct_generations() {
        let m = mirror();
        let req = owner();
        let p = project(&m, &req);
        let mut b = setup(&m);
        let parent = p.report(&b, h(98), 717, 719).unwrap();
        let projected = p.after_tick(&b, h(99), 718, 123, 719).unwrap();
        assert_ne!(parent, projected);
        assert_eq!(parent.checked_vector(&req, h(98)), projected.checked_vector(&req, h(99)));
        assert_eq!(projected.checked_vector(&req, h(99)).unwrap(), req.vector(true).unwrap());
        assert_eq!(parent, p.report(&b, h(98), 717, 719).unwrap());
        assert!(p.after_tick(&b, h(100), 720, 123, 721).is_err());
        b.accrue(123, &mut vec![]);
        assert_eq!(projected, p.report(&b, h(99), 718, 719).unwrap());
        assert_ne!(projected, p.report(&b, h(101), 718, 719).unwrap());
        b.assign(p.policy, bond(2), &[(h(1), 7000)], 1, 7000, 0, |_| true, &mut vec![]).unwrap();
        assert_ne!(projected, p.report(&b, h(99), 718, 719).unwrap());
    }

    #[test]
    fn earlier_third_party_partial_success_and_reorg() {
        let m = mirror();
        let req = owner();
        let p = project(&m, &req);
        let mut b = setup(&m);
        let before = borsh::to_vec(&b).unwrap();
        let mut j = vec![];
        b.assign(p.policy, bond(2), &[(h(1), 7000)], 1, 7000, 0, |_| true, &mut j).unwrap();
        let accepted = borsh::to_vec(&b).unwrap();
        let project = |b: &PalwBondBudgetStateV1| p.simulate(b, 720, req.vector(true).unwrap()).unwrap();
        let pending = project(&b);
        assert_eq!(pending.first_positive_daa, Some(1440));
        assert_eq!(pending.promotion_daa, 2160);
        assert!(pending.hold);
        assert_eq!(pending, project(&borsh::from_slice(&accepted).unwrap()));
        for reverse in [true, false] {
            for w in &j {
                let PalwBudgetWriteV1::Row { table, key, old, new } = w else { panic!("assignment only") };
                b.apply_row(*table, key, old, new, reverse).unwrap();
            }
            assert_eq!(borsh::to_vec(&b).unwrap(), if reverse { before.clone() } else { accepted.clone() });
            assert_eq!(project(&b).hold, !reverse);
        }
    }
    #[test]
    fn no_replacement_loss_or_unauthorized_split() {
        let m = mirror();
        let mut req = owner();
        let mut b = setup(&m);
        b.assign(m.allocation_at(0).unwrap(), bond(1), &[(h(2), 2000)], 1, 7000, 0, |_| true, &mut vec![]).unwrap();
        let run = |r: &Request| project(&m, r).simulate(&b, 1, r.vector(true).unwrap());
        assert!(run(&req).is_err());
        req.sequence = 2;
        assert!(run(&req).is_err());
        req.continuity[1].split_sompi = 2000;
        assert!(req.vector(true).is_err());
        req.continuity.pop();
        assert!(run(&req).is_ok());
        let denied = project(&m, &req).simulate(&b, 1, req.vector(false).unwrap()).unwrap();
        assert!(denied.reduces_existing && denied.hold);
        assert!(!run(&req).unwrap().reduces_existing);
        req.continuity.push(req.continuity[0].clone());
        assert!(req.vector(true).is_err());
    }
    #[test]
    fn primary_only_allocation_survives_an_unfunded_or_resuming_unrelated_model() {
        let m = mirror();
        let mut req = owner();
        req.continuity.clear();
        let b = setup(&m);
        let evaluate = |r: &Request, suspended: Hash64| {
            let authorized = |model: Hash64, daa: u64| model != suspended || !(720..1441).contains(&daa);
            let mut p = project(&m, r);
            p.authorized = &authorized;
            p.report(&b, h(9), 718, 719).unwrap()
        };
        let ready = evaluate(&req, h(2));
        assert_eq!(ready.checked_vector(&req, h(9)).unwrap(), vec![(h(1), 7000)]);
        let last = ready.original.observations.last().unwrap();
        let other = last.models.iter().find(|row| row.model == h(2)).unwrap();
        assert!(other.mining_authorized && !other.holds_continuity);
        assert_eq!(other.weight, PalwAllocationWeightV1::ZERO.to_string());
        assert!(evaluate(&req, h(1)).checked_vector(&req, h(9)).is_err());
        req.continuity.push(Target {
            model: h(2), split_sompi: 0, block_units: 1, reward_sompi: 0, user_escrow: false,
        });
        assert!(evaluate(&req, h(2)).checked_vector(&req, h(9)).is_err());
    }

    #[test]
    fn tiny_allocations_are_conditional_and_never_auto_signed() {
        let m = mirror();
        let mut req = owner();
        req.continuity.clear();
        req.amount_sompi = 1;
        let case = project(&m, &req).simulate(&setup(&m), 719, req.vector(false).unwrap()).unwrap();
        assert!(case.unresolved_bootstrap && case.hold);
        assert_eq!(case.first_positive_daa, None);
    }
    #[test]
    fn reservations_do_not_move_to_new_epoch_or_charge_escrow() {
        let m = mirror();
        let mut req = owner();
        req.continuity.truncate(1);
        req.continuity[0].reward_sompi = 6;
        let mut b = setup(&m);
        let policy = m.allocation_at(0).unwrap();
        let mut j = vec![];
        b.assign(policy, bond(2), &[(h(1), 7000)], 1, 7000, 0, |_| true, &mut j).unwrap();
        b.roll_epoch_v3(policy, 2, 1440, |_| (7000, true), &BTreeMap::new(), |_, a| a, &mut j);
        b.accrue(11, &mut j);
        b.reserve_model_reward(&h(1), 7, &mut j);
        b.reserve_model_blocks_v1(&h(1), 123, &mut j);
        let before = borsh::to_vec(&b).unwrap();
        let run = |r: &Request| project(&m, r).simulate(&b, 1441, r.vector(false).unwrap()).unwrap();
        let case = run(&req);
        let row = case.observations[0].models.iter().find(|r| r.model == h(1)).unwrap();
        assert_eq!(row.reward.as_ref().unwrap().shortage, 2);
        assert_eq!(case.observations[0].epoch_room.as_ref().unwrap().shortage, 2);
        assert_eq!(row.blocks.as_ref().unwrap().reserved, 123);
        assert!(case.hold);
        assert!(case.observations.last().unwrap().models.iter().all(|r| r.reward.as_ref().unwrap().reserved == 0));
        req.continuity[0].user_escrow = true;
        assert!(!run(&req).hold);
        assert_eq!(borsh::to_vec(&b).unwrap(), before);
    }
}
