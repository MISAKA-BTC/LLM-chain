//! RFC-0014. One immutable source per accepted work. Child identities occupy
//! SCHEDULE credit positions only. No additional award or Work rows are created.
use super::*;
use crate::{
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_minimal_review_v1::digest,
    palw_unified_carrier_and_eligibility_v1::{ExecCreditLifecycleStateV1 as Stage, schedule::allocation::tx_policy},
};
use std::io;

mod disposition;
mod origin;
mod selection;
pub(in crate::palw_state_v2) use origin::Boundary;
pub use selection::ReservablePermits;

pub(in crate::palw_state_v2) const PREFIX: &[u8] = b"EXEC/tx-budget/v2/";

pub(in crate::palw_state_v2) const COUNT: &[u8] = b"EXEC/tx-budget-count/v2";

/// At most one distinct source per reservable position in the fixed plan.
/// Charge its fixed row even if all its children ultimately miss publication.
fn limit(policy: &SchedulePolicy) -> u64 {
    u64::from(policy.max_plan_entries) * u64::from(policy.max_reservation_changes)
}

pub(super) fn stock(policy: &SchedulePolicy) -> Option<u64> {
    if tx_policy(policy.allocation_policy).is_none() {
        return Some(0);
    }
    let bytes = 1 + PREFIX.len() as u64 + 62 + 5 * 64 + 68 + 4 * 8;
    limit(policy).checked_mul(bytes)?.checked_add(1 + COUNT.len() as u64 + 8)
}

fn source_count(route: &PalwKernelRouteStateV1) -> io::Result<u64> {
    match route.aux.get(&(TABLE, COUNT.to_vec())) {
        Some(raw) => borsh::from_slice::<u64>(raw).and_then(|n| if n == 0 { Err(invalid()) } else { Ok(n) }),
        None => Ok(0),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub(in crate::palw_state_v2) struct Budget {
    claim: Hash64,
    final_id: Hash64,
    model: Hash64,
    miner: PalwBondKeyV2,
    profile: Hash64,
    allocation: Hash64,
    safety: u64,
    pause: u64,
    issued: u64,
    expiry: u64,
}

crate::palw_native_resource_v1::wire::wire_struct!(Budget;
    Hash64, Hash64, Hash64, PalwBondKeyV2, Hash64, Hash64, u64, u64, u64, u64);

/// Index lookup only. The result does not attest issuance or eligibility.
pub fn permit_budget_id(id: Hash64) -> Hash64 {
    child_id(id, u16::MAX)
}

/// The high 496 bits index a budget. The remaining 16 bits are the big-endian
/// child number. Allocation and credit-set v2 commit all 64 bytes.
pub fn permit_id(budget: Hash64, index: u16, allocation: Hash64) -> Option<Hash64> {
    if budget.as_byte_slice()[62..] != [0xff, 0xff] || index >= tx_policy(allocation)?.0 {
        return None;
    }
    Some(child_id(budget, index))
}

// Inputs already checked by permit_id or the bounded local inventory.
fn child_id(budget: Hash64, index: u16) -> Hash64 {
    let mut bytes = budget.as_bytes();
    bytes[62..].copy_from_slice(&index.to_be_bytes());
    Hash64::from_bytes(bytes)
}

fn row(id: Hash64) -> Vec<u8> {
    [PREFIX, &id.as_byte_slice()[..62]].concat()
}

fn identity(source: &super::super::gc2_original_receipt::OriginalSource, profile: Hash64, allocation: Hash64) -> Hash64 {
    let mut bytes = digest(
        b"MISAKA/PALW/EXEC_TX/budget/v2",
        &(
            source.work.network_id,
            source.work.genesis_hash,
            source.work.protocol_profile,
            profile,
            allocation,
            source.subject.work_key,
            source.work.execution_anchor,
            source.authenticated_exec,
        ),
    )
    .as_bytes();
    bytes[62..].fill(0xff);
    Hash64::from_bytes(bytes)
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid EXEC_TX budget source")
}

pub(super) fn child(route: &PalwKernelRouteStateV1, id: Hash64) -> Option<Budget> {
    let b: Budget = route.aux_row(TABLE, &row(id))?;
    let index = u16::from_be_bytes(id.as_byte_slice()[62..].try_into().ok()?);
    (index < tx_policy(b.allocation)?.0).then_some(b)
}

#[derive(Clone, Copy)]
pub(super) struct Owner {
    pub(super) claim: Hash64,
    pub(super) model: Hash64,
    pub(super) miner: PalwBondKeyV2,
}

pub(super) fn owner(route: &PalwKernelRouteStateV1, id: Hash64, purpose: ExecPurpose, allocation: Hash64) -> Option<Owner> {
    if let Some(b) = child(route, id) {
        return (purpose == ExecPurpose::Transactions && allocation == b.allocation).then_some(Owner {
            claim: b.claim,
            model: b.model,
            miner: b.miner,
        });
    }
    let (a, claim, _) = route.issued_exec_credit(id)?;
    // V2 has one SLICE source at I17. Reusing it as TX would mint N + 1.
    if tx_policy(allocation).is_some() && purpose == ExecPurpose::Transactions {
        return None;
    }
    Some(Owner { claim, model: a.model, miner: a.miner })
}

impl Budget {
    fn verify(&self, state: &PalwChainStateV2) -> io::Result<Hash64> {
        let contract = state.gc2_minimal_contract()?.ok_or_else(invalid)?;
        self.verify_with_policy(state, &contract.schedule, contract.is_t13_market_1())
    }

    fn matches_schedule(&self, policy: &SchedulePolicy) -> bool {
        self.profile == policy.purpose_domain
            && self.allocation == policy.allocation_policy
            && self.issued >= policy.activation_daa
            && self.issued.checked_add(policy.credit_lifetime_daa) == Some(self.expiry)
    }

    fn verify_with_policy(&self, state: &PalwChainStateV2, policy: &SchedulePolicy, market_1: bool) -> io::Result<Hash64> {
        if !self.matches_schedule(policy) {
            return Err(invalid());
        }
        let f = state.minimal_native_final_receipt(self.claim)?.ok_or_else(invalid)?;
        let public = state.fow1_public_final_receipt(&f.subject().as_bytes()).ok_or_else(invalid)?;
        let source = state.gc2_original_source(self.claim)?.ok_or_else(invalid)?;
        let selected = state.minimal_review_candidate_set(self.claim)?.ok_or_else(invalid)?.source;
        let (_, provisional) = tx_policy(self.allocation).ok_or_else(invalid)?;
        if source.open_daa < policy.activation_daa
            || f.id() != self.final_id
            || public.miner != self.miner
            || selected.model != self.model
            || f.work() != source.subject.work_key
            || selected.work_key != f.work()
            || self.expiry <= self.issued
            || public.final_daa > self.issued
            || (provisional && origin::provisional_daa(state, self.claim, public.final_daa, market_1)? != Some(self.issued))
        {
            return Err(invalid());
        }
        if !provisional {
            let (a, claim, expiry) = state.winner_exec_credit(f.work()).ok_or_else(invalid)?;
            if claim != self.claim
                || a.model != self.model
                || a.miner != self.miner
                || expiry != self.expiry
                || state.moe3_minimal_review_award(claim)?.is_none()
            {
                return Err(invalid());
            }
        }
        Ok(identity(&source, self.profile, self.allocation))
    }

    fn stage(&self, route: &PalwKernelRouteStateV1, permit: Hash64, daa: u64, live: bool) -> Stage {
        let has = |prefix| route.aux.contains_key(&(TABLE, key(prefix, permit)));
        if has(USED) {
            Stage::Consumed
        } else if daa < self.issued || has(VOID) || !live {
            Stage::Invalidated
        } else if daa > self.expiry {
            Stage::Expired
        } else if has(HELD) {
            Stage::Reserved
        } else {
            Stage::Active
        }
    }

    fn live(&self, state: &PalwChainStateV2) -> bool {
        self.checked_live(state).unwrap_or(false)
    }

    fn checked_live(&self, state: &PalwChainStateV2) -> io::Result<bool> {
        Ok(state.model_safety_predecessor(self.model).map(|(_, n)| n) == Some(self.safety)
            && state.model_burn_receipt(self.model).map_or(0, |r| r.generation()) == self.pause
            && !state.common_model_stopped(self.model)
            && state.fast_final_contract_exists(self.claim)?
            && state.fast_final_provisional_award_allowed(self.claim)?
            && state.minimal_failed_review(self.claim)?.is_none()
            && state.minimal_work_fault(self.claim)?.is_none())
    }

    fn replay_eligible(&self, state: &PalwChainStateV2, daa: u64, market_1: bool) -> io::Result<bool> {
        // The new Genesis has no pre-cut model admission. Historical deltas
        // do not carry their protocol cut, so preserve their original rules.
        Ok(self.checked_live(state)?
            && state.bond(&self.miner).is_some_and(|m| m.status == PalwBondStatusV2::Active)
            && (!market_1 || state.common_model_mining_authorized(self.model, daa)))
    }

    fn producer_active(&self, state: &PalwChainStateV2, daa: u64, cut: Option<u64>) -> bool {
        state.model_mining_authorized_at_cut(self.model, daa, cut)
            && state.bond(&self.miner).is_some_and(|m| m.status == PalwBondStatusV2::Active)
    }
}

pub(in crate::palw_state_v2) fn issue(
    builder: &mut TransitionBuilder<'_>,
    boundary: Boundary,
    daa: u64,
) -> Result<(), PalwStateV2Error> {
    let Some(policy) = builder.extras.exec_schedule_policy else { return Ok(()) };
    let Some((_, provisional)) = tx_policy(policy.allocation_policy) else { return Ok(()) };
    if !builder.extras.testnet_winner_contracts || daa < policy.activation_daa {
        return Ok(());
    }
    let bad = PalwStateV2Error::DeltaMismatch("EXEC_TX budget differs from the original Final");
    let state = &builder.state;
    let Some(claim) = boundary.eligible_claim(state, provisional).map_err(|_| bad.clone())? else { return Ok(()) };
    let Some(f) = state.minimal_native_final_receipt(claim).map_err(|_| bad.clone())? else { return Ok(()) };
    let source = state.gc2_original_source(claim).map_err(|_| bad.clone())?.ok_or(bad.clone())?;
    // No backfill of a legacy Original or a missed provisional issuance.
    if source.open_daa < policy.activation_daa {
        return Ok(());
    }
    let id = identity(&source, policy.purpose_domain, policy.allocation_policy);
    let route = state.kernel_route.as_ref().ok_or(bad.clone())?;
    if let Some(raw) = route.aux.get(&(TABLE, row(id))) {
        let b: Budget = borsh::from_slice(raw).map_err(|_| bad.clone())?;
        if !matches!(boundary, Boundary::Maturity(_))
            || !provisional
            || b.claim != claim
            || b.final_id != f.id()
            || b.verify(state).map_err(|_| bad.clone())? != id
        {
            return Err(bad);
        }
        return Ok(());
    }
    if !boundary.issues_for(provisional) {
        return Ok(());
    }
    let count = source_count(route).map_err(|_| bad.clone())?;
    if !route.aux.contains_key(&(TABLE, history::NEXT.to_vec())) || count >= limit(&policy) {
        return Ok(());
    }
    let public = state.fow1_public_final_receipt(&f.subject().as_bytes()).ok_or(bad.clone())?;
    let model = state.minimal_review_candidate_set(claim).map_err(|_| bad.clone())?.ok_or(bad.clone())?.source.model;
    if !state.model_mining_authorized_at_cut(model, daa, builder.extras.current_protocol_cut)
        || !state.bond(&public.miner).is_some_and(|b| b.status == PalwBondStatusV2::Active)
        || state.execution_close_role_assignment(source.work.execution_anchor).map_err(|_| bad.clone())?.is_none()
        || state.fast_payload_pins(claim).map_err(|_| bad.clone())?.is_none()
    {
        return Ok(());
    }
    let b = Budget {
        claim,
        final_id: f.id(),
        model,
        miner: public.miner,
        profile: policy.purpose_domain,
        allocation: policy.allocation_policy,
        issued: daa,
        expiry: daa.checked_add(policy.credit_lifetime_daa).ok_or(bad.clone())?,
        safety: state.model_safety_predecessor(model).ok_or(bad.clone())?.1,
        pause: state.model_burn_receipt(model).map_or(0, |r| r.generation()),
    };
    if !b.live(state) {
        return Ok(());
    }
    if b.verify(state).map_err(|_| bad.clone())? != id {
        return Err(bad);
    }
    builder.write_kernel_row_encoded_v1(TABLE, COUNT, Some(&(count + 1)))?;
    builder.write_kernel_row_encoded_v1(TABLE, &row(id), Some(&b))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetView {
    pub budget: Hash64,
    pub final_id: Hash64,
    pub provisional: bool,
    pub issued: u16,
    pub issued_daa: u64,
    pub expiry_daa: u64,
    pub reserved: u16,
    pub consumed: u16,
    pub invalidated: u16,
    pub expired: u16,
    pub unreserved: u16,
}

impl PalwChainStateV2 {
    pub fn can_reserve_schedule(
        &self,
        opening: &control::ReserveOpening,
        policy: &SchedulePolicy,
        daa: u64,
        cut: Option<u64>,
    ) -> bool {
        opening
            .credits
            .iter()
            .all(|&(id, purpose)| self.exec_credit_hold(id).is_none() && self.active_permit(id, purpose, policy, daa, cut).is_ok())
    }

    pub(crate) fn schedule_credit_owner(&self, id: Hash64, purpose: ExecPurpose, allocation: Hash64) -> Option<PalwBondKeyV2> {
        Some(owner(self.kernel_route.as_ref()?, id, purpose, allocation)?.miner)
    }

    /// Discovery is scoped to the installed native plan. Keep the original
    /// receipt and all spend/hold checks authoritative at reservation time.
    pub fn exec_tx_budget_claims(&self) -> io::Result<Vec<Hash64>> {
        self.exec_tx_budget_claims_bounded(u64::MAX)
    }

    /// Cap observation cost before walking the table. Never truncate a response
    /// since a partial inventory cannot demonstrate exhaustion.
    pub fn exec_tx_budget_claims_bounded(&self, maximum_sources: u64) -> io::Result<Vec<Hash64>> {
        let mut live = Vec::new();
        self.visit_live_tx_budgets(maximum_sources, None, |_, _, b, _| {
            live.try_reserve(1).map_err(io::Error::other)?;
            live.push((b.expiry, b.claim));
            Ok(())
        })?;
        live.sort_unstable();
        Ok(live.into_iter().map(|(_, claim)| claim).collect())
    }

    // Read the adopted contract once for an immutable snapshot. Callers
    // must discard their local accumulation on any error, never return
    // a prefix of the authenticated inventory as a complete result.
    fn visit_live_tx_budgets(
        &self,
        maximum_sources: u64,
        selected: Option<&SchedulePolicy>,
        mut visit: impl FnMut(&PalwKernelRouteStateV1, u64, &Budget, Hash64) -> io::Result<()>,
    ) -> io::Result<()> {
        let Some(route) = &self.kernel_route else { return Ok(()) };
        let expected = source_count(route)?;
        let mut rows =
            route.aux.range((TABLE, PREFIX.to_vec())..).take_while(|((table, k), _)| *table == TABLE && k.starts_with(PREFIX));
        if expected == 0 {
            return if rows.next().is_some() { Err(invalid()) } else { Ok(()) };
        }
        let contract = self.gc2_minimal_contract()?.ok_or_else(invalid)?;
        let policy = contract.schedule;
        if selected.is_some_and(|configured| *configured != policy) {
            return Err(invalid());
        }
        if expected > maximum_sources || expected > limit(&policy) || tx_policy(policy.allocation_policy).is_none() {
            return Err(invalid());
        }
        let daa = self.last_point().ok_or_else(invalid)?.daa_score;
        let mut count = 0;
        for ((_, k), raw) in rows {
            count += 1;
            if count > expected {
                return Err(invalid());
            }
            let b: Budget = borsh::from_slice(raw)?;
            if b.issued <= daa && daa <= b.expiry && b.checked_live(self)? {
                let id = b.verify_with_policy(self, &policy, contract.is_t13_market_1())?;
                if *k != row(id) {
                    return Err(invalid());
                }
                visit(route, daa, &b, id)?;
            }
        }
        if count != expected {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn exec_tx_budget(&self, claim: Hash64, policy: &SchedulePolicy) -> io::Result<Option<BudgetView>> {
        let Some((count, provisional)) = tx_policy(policy.allocation_policy) else { return Ok(None) };
        let Some(source) = self.gc2_original_source(claim)? else { return Ok(None) };
        let id = identity(&source, policy.purpose_domain, policy.allocation_policy);
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, row(id)))) else { return Ok(None) };
        let b: Budget = borsh::from_slice(raw)?;
        let contract = self.gc2_minimal_contract()?.ok_or_else(invalid)?;
        if contract.schedule != *policy || b.claim != claim || b.verify_with_policy(self, policy, contract.is_t13_market_1())? != id {
            return Err(invalid());
        }
        let daa = self.last_point().ok_or_else(invalid)?.daa_score;
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let live = b.checked_live(self)?;
        let mut view = BudgetView {
            budget: id,
            final_id: b.final_id,
            provisional,
            issued: count,
            issued_daa: b.issued,
            expiry_daa: b.expiry,
            reserved: 0,
            consumed: 0,
            invalidated: 0,
            expired: 0,
            unreserved: 0,
        };
        for index in 0..count {
            let permit = permit_id(id, index, policy.allocation_policy).ok_or_else(invalid)?;
            match b.stage(route, permit, daa, live) {
                Stage::Consumed => view.consumed += 1,
                Stage::Invalidated => view.invalidated += 1,
                Stage::Expired => view.expired += 1,
                Stage::Reserved => view.reserved += 1,
                Stage::Active => view.unreserved += 1,
            }
        }
        Ok(Some(view))
    }

    pub(super) fn child_stage(&self, id: Hash64, daa: u64) -> Option<Stage> {
        let route = self.kernel_route.as_ref()?;
        let b = child(route, id)?;
        Some(b.stage(route, id, daa, b.live(self)))
    }

    pub(super) fn active_permit(
        &self,
        id: Hash64,
        purpose: ExecPurpose,
        policy: &SchedulePolicy,
        daa: u64,
        cut: Option<u64>,
    ) -> Result<Owner, PalwStateV2Error> {
        let bad = PalwStateV2Error::DeltaMismatch("inactive or mismatched EXEC permit");
        let route = self.kernel_route.as_ref().ok_or(bad.clone())?;
        let o = owner(route, id, purpose, policy.allocation_policy).ok_or(bad.clone())?;
        if let Some(b) = child(route, id) {
            if !b.matches_schedule(policy)
                || !(b.issued..=b.expiry).contains(&daa)
                || self.exec_credit_terminal(id)
                || !b.live(self)
                || !b.producer_active(self, daa, cut)
            {
                return Err(bad);
            }
        } else {
            self.active_work(id, daa, cut)?;
        }
        Ok(o)
    }
}

pub(in crate::palw_state_v2) fn validate_state(state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    let bad = PalwStateV2Error::DeltaMismatch("invalid restored EXEC_TX budget");
    let expected = source_count(route).map_err(|_| bad.clone())?;
    if expected != 0
        && (expected > limit(&state.gc2_minimal_contract().map_err(|_| bad.clone())?.ok_or(bad.clone())?.schedule)
            || !route.aux.contains_key(&(TABLE, history::NEXT.to_vec())))
    {
        return Err(bad);
    }
    if expected != 0 {
        disposition::check_restored(route).map_err(|_| bad.clone())?;
    }
    let mut count = 0;
    for ((t, k), raw) in route.aux.range((TABLE, PREFIX.to_vec())..) {
        if *t != TABLE || !k.starts_with(PREFIX) {
            break;
        }
        let b: Budget = borsh::from_slice(raw).map_err(|_| bad.clone())?;
        count += 1;
        if count > expected || *k != row(b.verify(state).map_err(|_| bad.clone())?) {
            return Err(bad);
        }
    }
    if count != expected {
        return Err(bad);
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn check_delta(delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    super::restore::check_debits(delta.point.block, &delta.entries)
        .map_err(|_| PalwStateV2Error::DeltaMismatch("EXEC spend differs from original hold or carrier clock"))?;
    let bad = PalwStateV2Error::DeltaMismatch("EXEC_TX budget must be a single original issuance");
    let mut inserted = BTreeSet::new();
    let mut increments = 0;
    for e in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table, key: k, old, new } = e else { continue };
        if k == COUNT {
            let prior: u64 = old.as_deref().map(borsh::from_slice).transpose().map_err(|_| bad.clone())?.unwrap_or(0);
            let next: u64 = borsh::from_slice(new.as_deref().ok_or(bad.clone())?).map_err(|_| bad.clone())?;
            if *table != TABLE || (old.is_some() && prior == 0) || prior.checked_add(1) != Some(next) {
                return Err(bad);
            }
            increments += 1;
        }
        if !k.starts_with(PREFIX) {
            continue;
        }
        if *table != TABLE || k.len() != PREFIX.len() + 62 || old.is_some() || !inserted.insert(&k[PREFIX.len()..]) {
            return Err(bad);
        }
        let b: Budget = borsh::from_slice(new.as_ref().ok_or(bad.clone())?).map_err(|_| bad.clone())?;
        if b.issued != delta.point.daa_score || b.expiry <= b.issued || tx_policy(b.allocation).is_none() {
            return Err(bad);
        }
    }
    if increments != inserted.len() {
        return Err(bad);
    }
    // A later transition may have the same DAA. It is the parent inventory,
    // not strict DAA inequality or journal order, that determines availability.
    if !inserted.is_empty() {
        for e in &delta.entries {
            let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, .. } = e else { continue };
            let Some(prefix) = [LOCK, HELD, USED, VOID].into_iter().find(|p| k.starts_with(p)) else { continue };
            if inserted.contains(k[prefix.len()..].get(..62).ok_or(bad.clone())?) {
                return Err(bad);
            }
        }
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn check_replayed_issuance(
    state: &PalwChainStateV2,
    delta: &PalwStateDeltaV2,
) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch("replayed EXEC_TX issuance lacks its authenticated original");
    if let Some(route) = &state.kernel_route {
        // Most deltas touch no children. Load the installed contract at most
        // once, only for a new reservation or spend, never for a release.
        let mut installed = None;
        disposition::check_replayed(route, delta, |b| {
            let (policy, market_1) = match installed {
                Some(pair) => pair,
                None => {
                    let contract = state.gc2_minimal_contract()?.ok_or_else(invalid)?;
                    let pair = (contract.schedule, contract.is_t13_market_1());
                    installed = Some(pair);
                    pair
                }
            };
            if !b.matches_schedule(&policy) || !b.replay_eligible(state, delta.point.daa_score, market_1)? {
                return Err(invalid());
            }
            Ok(policy.exec_slot_mask)
        })
        .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid EXEC_TX child transition"))?;
    }
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { key: k, new: Some(raw), .. } = entry else { continue };
        if !k.starts_with(PREFIX) {
            continue;
        }
        let b: Budget = borsh::from_slice(raw).map_err(|_| bad.clone())?;
        let route = state.kernel_route.as_ref().ok_or(bad.clone())?;
        let contract = state.gc2_minimal_contract().map_err(|_| bad.clone())?.ok_or(bad.clone())?;
        let market_1 = contract.is_t13_market_1();
        let id = b.verify_with_policy(state, &contract.schedule, market_1).map_err(|_| bad.clone())?;
        if *k != row(id)
            || !b.replay_eligible(state, delta.point.daa_score, market_1).map_err(|_| bad.clone())?
            || !route.aux.contains_key(&(TABLE, history::NEXT.to_vec()))
            || !(1..=limit(&contract.schedule)).contains(&source_count(route).map_err(|_| bad.clone())?)
        {
            return Err(bad);
        }
        if market_1 {
            let source = state.gc2_original_source(b.claim).map_err(|_| bad.clone())?.ok_or(bad.clone())?;
            if state.execution_close_role_assignment(source.work.execution_anchor).map_err(|_| bad.clone())?.is_none()
                || state.fast_payload_pins(b.claim).map_err(|_| bad.clone())?.is_none()
            {
                return Err(bad);
            }
        }
        let matches = if tx_policy(b.allocation).ok_or(bad.clone())?.1 {
            let f = state.minimal_native_final_receipt(b.claim).map_err(|_| bad.clone())?.ok_or(bad.clone())?;
            f.block() == delta.point.block
                || (contract.is_t13_market_1()
                    && state.fast_public_window(b.claim).map_err(|_| bad.clone())?.is_some_and(|w| w.opened == delta.point))
        } else {
            state.moe3_award_receipt(b.claim).ok_or(bad.clone())?.block == delta.point.block
        };
        if !matches {
            return Err(bad);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_kernel_route_v1::palw_kernel_route_policy_v1,
        palw_state_v2::gc2_original_receipt::{
            read_source,
            tests::{forfeiture_manifest_fixture, install_forfeiture_source},
        },
        palw_unified_carrier_and_eligibility_v1::schedule::allocation::{EligibleSlots, rank_pair_policy_id, tx_policy_id},
        tx::TransactionOutpoint,
    };
    use std::collections::BTreeMap;

    fn h(x: u64) -> Hash64 {
        Hash64::from_u64_word(x)
    }

    #[test]
    fn tx_budget_identity_binds_native_source_but_not_repackaging() {
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default());
        let manifest = forfeiture_manifest_fixture();
        let claim = install_forfeiture_source(&mut route, &manifest, h(7), 3, h(81), h(31), h(5), 40);
        let original = read_source(&route, claim).unwrap().unwrap();
        let allocation = tx_policy_id(100, true).unwrap();
        let id = identity(&original, h(3), allocation);
        let mut other = original;
        other.subject.original_id = h(999);
        other.original_block = h(998);
        assert_eq!(identity(&other, h(3), allocation), id);
        other.work.execution_anchor = h(8);
        assert_ne!(identity(&other, h(3), allocation), id);
        assert_ne!(identity(&original, h(4), allocation), id);
        assert_ne!(identity(&original, h(3), tx_policy_id(100, false).unwrap()), id);
        let mut other = original;
        other.work.genesis_hash = h(9);
        assert_ne!(identity(&other, h(3), allocation), id);
        other = original;
        other.subject.work_key = h(10);
        assert_ne!(identity(&other, h(3), allocation), id);
    }

    #[test]
    fn tx_budget_v2_inventory_and_allocation_are_indexed_and_capacity_bounded() {
        let (_, activation) = crate::palw_gc2::minimal_activation_v1::fixture();
        let budget = Hash64::from_bytes([0xff; 64]);
        assert!(tx_policy_id(101, true).is_none());
        assert!(tx_policy(rank_pair_policy_id()).is_none());
        for count in [100u16, 200, 300, 600] {
            for provisional in [true, false] {
                let allocation = tx_policy_id(count, provisional).unwrap();
                let policy = SchedulePolicy {
                    allocation_policy: allocation,
                    max_schedule_slots: 1200,
                    max_reservation_changes: count.into(),
                    ..activation.schedule
                };
                let members: BTreeMap<_, _> =
                    (0..count).map(|i| (permit_id(budget, i, allocation).unwrap(), ExecPurpose::Transactions)).collect();
                assert_eq!(members.len(), usize::from(count));
                assert!(permit_id(budget, count, allocation).is_none());
                assert!(permit_id(*members.keys().next().unwrap(), 0, allocation).is_none());
                let freeze = ScheduleFreeze {
                    network: h(2),
                    carrier_network: policy.carrier_network,
                    policy_generation: policy.generation,
                    generation: 4,
                    round: 3,
                    roster: h(4),
                    purpose_domain: policy.purpose_domain,
                    credit_set: h(9),
                    reservation: h(5),
                    allocation_policy: allocation,
                    first_slot: 100,
                    end_slot_exclusive: 1300,
                };
                let opening = control::ReserveOpening::new(freeze, members.clone());
                let mut packet = opening.payload().unwrap();
                assert_eq!(control::ReserveOpening::decode(&packet, &policy).unwrap(), opening);
                assert_ne!(opening.freeze.credit_set, credit_set_root(&members));
                packet[..8].copy_from_slice(control::RESERVE);
                assert!(control::ReserveOpening::decode(&packet, &policy).is_err());
                let slots: Vec<_> = (100..1300).filter(|&slot| policy.exec_slot(slot)).take(count as usize).collect();
                let eligible = EligibleSlots::new(&slots, 100..1300, 1200).unwrap();
                let seed = [5; 32];
                let (assigned, root) = eligible.allocate_for(allocation, h(1), h(2), &seed, &members).unwrap();
                assert_eq!(assigned.len(), members.len());
                assert_eq!(assigned.values().copied().collect::<BTreeMap<_, _>>(), members);
                assert_ne!(root, eligible.allocate(h(1), h(2), &seed, &members).unwrap().1);
                assert!(
                    EligibleSlots::new(&slots[1..], 100..1300, 1200)
                        .unwrap()
                        .allocate_for(allocation, h(1), h(2), &seed, &members)
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn t13_budget_requires_original_schedule_and_cannot_be_reissued_at_maturity() {
        let (_, activation) = crate::palw_gc2::minimal_activation_v1::fixture();
        let policy = SchedulePolicy {
            purpose_domain: h(5),
            allocation_policy: tx_policy_id(600, true).unwrap(),
            activation_daa: 40,
            credit_lifetime_daa: 720,
            ..activation.schedule
        };
        let b = Budget {
            claim: h(1),
            final_id: h(2),
            model: h(3),
            miner: PalwBondKeyV2(TransactionOutpoint::new(h(4), 0)),
            profile: policy.purpose_domain,
            allocation: policy.allocation_policy,
            safety: 1,
            pause: 0,
            issued: 40,
            expiry: 760,
        };
        let (count, provisional) = tx_policy(policy.allocation_policy).unwrap();
        assert_eq!(count, 600);
        assert!(!Boundary::Maturity(b.claim).issues_for(provisional));
        assert!(b.matches_schedule(&policy));
        assert!(!b.matches_schedule(&SchedulePolicy { activation_daa: b.issued + 1, ..policy }));
        assert!(!b.matches_schedule(&SchedulePolicy { credit_lifetime_daa: 721, ..policy }));
        assert!(!b.matches_schedule(&SchedulePolicy { allocation_policy: tx_policy_id(600, false).unwrap(), ..policy }));
        assert!(!Budget { issued: u64::MAX - 719, expiry: 0, ..b }.matches_schedule(&policy));
    }

    #[test]
    fn tx_budget_child_is_never_slice_and_duplicate_journal_is_rejected() {
        let allocation = tx_policy_id(100, true).unwrap();
        let budget = Hash64::from_bytes([0xff; 64]);
        let permit = permit_id(budget, 99, allocation).unwrap();
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        let b = Budget {
            claim: h(1),
            final_id: h(2),
            model: h(3),
            miner: PalwBondKeyV2(TransactionOutpoint::new(h(4), 0)),
            profile: h(5),
            allocation,
            safety: 1,
            pause: 0,
            issued: 7,
            expiry: 19,
        };
        let entry =
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: row(budget), old: None, new: Some(borsh::to_vec(&b).unwrap()) };
        let point = PalwBlockContextV2 { block: h(10), daa_score: 7, blue_score: 7, subsidy: 0 };
        let counter = PalwDeltaEntryV2::KernelRouteRow {
            table: TABLE,
            key: COUNT.to_vec(),
            old: None,
            new: Some(borsh::to_vec(&1u64).unwrap()),
        };
        let mut delta = PalwStateDeltaV2 { point, entries: vec![counter, entry.clone()] };
        check_delta(&delta).unwrap();
        if let PalwDeltaEntryV2::KernelRouteRow { old, .. } = &mut delta.entries[0] {
            *old = Some(borsh::to_vec(&0u64).unwrap());
        }
        assert!(check_delta(&delta).is_err()); // zero must be represented by an absent counter
        if let PalwDeltaEntryV2::KernelRouteRow { old, .. } = &mut delta.entries[0] {
            *old = None;
        }
        delta.entries.push(entry.clone());
        assert!(check_delta(&delta).is_err());
        delta.entries.pop();
        let instant = PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: key(HELD, permit), old: None, new: Some(vec![]) };
        delta.entries.insert(0, instant.clone());
        assert!(check_delta(&delta).is_err());
        delta.entries.remove(0);
        delta.entries.push(instant);
        assert!(check_delta(&delta).is_err());
        delta.entries.pop();
        check_delta(&delta).unwrap();
        let before = state.state_root();
        super::super::super::apply_delta_entry(&mut state, &entry, false).unwrap();
        assert!(check_replayed_issuance(&state, &delta).is_err()); // absent native Final
        let route = state.kernel_route.as_ref().unwrap();
        assert!(owner(route, permit, ExecPurpose::Slice, allocation).is_none());
        assert!(owner(route, permit, ExecPurpose::Transactions, rank_pair_policy_id()).is_none());
        assert!(owner(route, permit, ExecPurpose::Transactions, tx_policy_id(100, false).unwrap()).is_none());
        assert_eq!(owner(route, permit, ExecPurpose::Transactions, allocation).unwrap().miner, b.miner);
        assert_eq!(b.stage(route, permit, 6, true), Stage::Invalidated);
        assert_eq!(b.stage(route, permit, 7, true), Stage::Active);
        assert_eq!(b.stage(route, permit, 19, true), Stage::Active);
        assert_eq!(b.stage(route, permit, 20, true), Stage::Expired);
        assert_eq!(b.stage(route, permit, 7, false), Stage::Invalidated);
        assert_eq!(state.exec_credit_state(permit, 7), Some(Stage::Invalidated));
        let other_branch = state.clone();
        let cancel = PalwDeltaEntryV2::KernelRouteRow {
            table: TABLE,
            key: key(VOID, permit),
            old: None,
            new: Some(borsh::to_vec(&h(11)).unwrap()),
        };
        super::super::super::apply_delta_entry(&mut state, &cancel, false).unwrap();
        assert!(state.exec_credit_terminal(permit));
        assert!(!other_branch.exec_credit_terminal(permit));
        super::super::super::apply_delta_entry(&mut state, &cancel, true).unwrap();
        assert_eq!(other_branch.state_root(), state.state_root());
        super::super::super::apply_delta_entry(&mut state, &entry, true).unwrap();
        assert_eq!(before, state.state_root());
        assert_eq!(state.exec_credit_state(permit, 7), None);
    }
}
