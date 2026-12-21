//! RFC-0012 §3.4. A first EXEC reservation is never a payment.
//! Auxiliary model rows share the existing journal, undo and carriage.
use super::*;
use crate::palw_state_v2::PalwChainStateV2;
type Row = PalwModelBudgetRowV1;
type Book = PalwBondBudgetStateV1;
type Writes = Vec<PalwBudgetWriteV1>;
const MARKER: u64 = u64::MAX - 3;
const WAIT_READY: u64 = u64::MAX;
const QUEUED: u128 = 0;
const USED: u128 = u128::MAX;
const LAPSED: u128 = u128::MAX - 1;

// Pool = (epoch, chosen model, actual carve withheld this epoch).
// Model = (opening rank or first ready epoch, model, target << 64 | funded).
fn pool() -> Hash64 {
    keyed64(b"MISAKA/first-exec/pool/v1", &[])
}
fn key(id: Hash64) -> Hash64 {
    keyed64(b"MISAKA/first-exec/model/v1", &[id.as_byte_slice()])
}
fn model(r: &Row) -> Hash64 {
    Hash64::from_bytes(r.weight.to_le_bytes())
}
fn row(epoch: u64, id: Hash64, capital: u128) -> Row {
    Row { epoch, weight: PalwAllocationWeightV1::from_le_bytes(id.as_bytes()), capital, reserved_sompi: MARKER }
}
pub(super) fn is_record(r: &Row) -> bool {
    r.reserved_sompi == MARKER
}
fn put_row(b: &mut Book, k: Hash64, r: Row, j: &mut Writes) {
    if b.models.get(&k) != Some(&r) {
        put(&mut b.models, PALW_BUDGET_TABLE_MODELS_V1, &k, Some(r), j);
    }
}
fn entry(b: &Book, id: Hash64) -> Option<Row> {
    b.models.get(&key(id)).copied().filter(|r| is_record(r) && model(r) == id)
}
pub(super) fn deduction(b: &Book, epoch: u64) -> u64 {
    b.models.get(&pool()).filter(|r| is_record(r) && r.epoch == epoch).map_or(0, |r| r.capital as u64)
}
fn eligible(b: &Book, id: Hash64, epoch: u64) -> bool {
    b.models.get(&id).is_some_and(|r| r.epoch == epoch && !Book::is_allocation_aux_row_v1(r) && r.capital > 0 && !r.weight.is_zero())
}
fn funded(r: &Row) -> bool {
    r.capital != QUEUED && r.capital < LAPSED && r.capital >> 64 == u128::from(r.capital as u64)
}
fn live(r: &Row, epoch: u64) -> bool {
    funded(r) && r.epoch <= epoch && epoch - r.epoch < first_lead::t12::EXEC_V4_EPOCHS
}
fn enroll(b: &mut Book, id: Hash64, rank: u64, used: bool, j: &mut Writes) {
    if !b.models.contains_key(&key(id)) {
        put_row(b, key(id), row(rank, id, if used { USED } else { QUEUED }), j);
    }
}
pub fn census_digest(block: Hash64, daa: u64, cohort: &[(u64, Hash64)], unused: u8) -> Hash64 {
    keyed64(b"MISAKA/first-exec/census/v1", &[&enc(&(block, daa, cohort, unused))])
}

// The manifest covers the prefix through the selected checkpoint. A jump
// beyond retention makes the suffix unverifiable and disables migration.
fn migrate(
    b: &mut Book,
    state: &PalwChainStateV2,
    mirror: &PalwBondBudgetMirrorV1,
    f: first_lead::Testnet12Fence,
    now: u64,
    cut: Option<u64>,
    j: &mut Writes,
) {
    let Some(h) = f.exec_history else { return };
    if now < h.through_daa || now - h.through_daa >= mirror.policy.window_daa {
        return;
    }
    let mut cohort = Vec::new();
    for id in state.class_ids() {
        let Some((block, vote)) = state.effective_admission_receipt_at_cut(id, h.through_daa, cut) else { continue };
        let Some(rank) = f.openings.iter().position(|v| v.is_some_and(|(_, k)| k == block)) else { continue };
        if vote.yes
            && vote.proposal.generation == 1
            && vote.proposal.model == id
            && state.moe3_market(id).is_some()
            && !state.moe3_legacy_market_pending(id)
            && state.first_lead_market_position(id).is_none()
        {
            cohort.push((rank as u64, id));
        }
    }
    cohort.sort_unstable();
    if cohort.is_empty()
        || cohort.len() > 7
        || h.unused_mask >> cohort.len() != 0
        || census_digest(h.selected_block, h.through_daa, &cohort, h.unused_mask) != h.census
    {
        return;
    }
    let mut mask = h.unused_mask;
    for claim in b.claims.values() {
        if claim.accepted_daa < h.through_daa
            || !(claim.origin.moe2_exec_expiry().is_some()
                || matches!(claim.origin, PalwBudgetOriginV1::Attempt | PalwBudgetOriginV1::Rider))
        {
            continue;
        }
        let Some((id, _)) = claim.model else { return };
        if let Some(i) = cohort.iter().position(|x| x.1 == id) {
            mask &= !(1 << i);
        }
    }
    for (i, (rank, id)) in cohort.into_iter().enumerate() {
        let spent = mask & (1 << i) == 0 || b.models.get(&id).is_some_and(|r| r.reserved_sompi != 0);
        enroll(b, id, rank, spent, j);
    }
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn tick(
    b: &mut Book,
    state: &PalwChainStateV2,
    mirror: &PalwBondBudgetMirrorV1,
    f: first_lead::Testnet12Fence,
    price: u64,
    now: u64,
    cut: Option<u64>,
    carve: u64,
    j: &mut Writes,
) -> Result<(), &'static str> {
    if !f.exec_v4() || now < f.activation_daa {
        return Ok(());
    }
    let epoch = b.header.allocation.ok_or("missing first EXEC allocation")?;
    if mirror.allocation_epoch_at(now) != Some(epoch.index)
        || price == 0
        || price > crate::constants::MAX_SOMPI
        || b.header.policy_digest != mirror.policy.digest()
    {
        return Err("invalid first EXEC policy");
    }
    if !b.models.contains_key(&pool()) {
        migrate(b, state, mirror, f, now, cut, j);
    }
    let ready = match state.tb1_common_initial_recovery().map_err(|_| "invalid TB1 initial recovery")? {
        Some(receipt) => {
            state.tb1_common_joint_ready(receipt.terms.assignment()).map_err(|_| "invalid common Ready")?.is_some()
                || state.tb1_successor_joint_ready().map_err(|_| "invalid successor Ready")?.is_some()
        }
        None => false,
    };
    advance(
        b,
        epoch.index,
        price,
        carve,
        ready,
        |id| state.first_lead_market_position(id).and_then(|r| r.checked_add(7)),
        |id| state.model_mining_authorized_at_cut(id, now, cut),
        j,
    )
}

#[allow(clippy::too_many_arguments)]
fn advance(
    b: &mut Book,
    epoch: u64,
    price: u64,
    carve: u64,
    ready: bool,
    opening: impl Fn(Hash64) -> Option<u64>,
    authorized: impl Fn(Hash64) -> bool,
    j: &mut Writes,
) -> Result<(), &'static str> {
    let pk = pool();
    let prior = b.models.get(&pk).copied();
    if prior.is_some_and(|p| !is_record(&p) || p.epoch > epoch) {
        return Err("first EXEC pool conflict");
    }
    let roll = prior.is_none_or(|p| p.epoch < epoch);
    let mut control = prior.filter(|_| !roll).unwrap_or_else(|| row(epoch, Hash64::default(), 0));
    if roll {
        let new: Vec<_> = b
            .models
            .iter()
            .filter(|(_, r)| r.epoch == epoch && !Book::is_allocation_aux_row_v1(r))
            .filter_map(|(&id, _)| opening(id).map(|rank| (rank, id)))
            .collect();
        for (rank, id) in new {
            enroll(b, id, rank, false, j);
        }
    }
    let mut choice = None;
    let mut updates = Vec::new();
    for (k, r) in b.models.iter().filter(|(_, r)| is_record(r) && r.capital < LAPSED) {
        if *k == pk || (!roll && r.capital == QUEUED) {
            continue;
        }
        let id = model(r);
        if id == Hash64::default() || *k != key(id) {
            return Err("invalid first EXEC identity");
        }
        let valid = eligible(b, id, epoch) && authorized(id);
        if r.capital == QUEUED {
            if valid {
                let v = (1, r.epoch, id);
                choice = Some(choice.map_or(v, |old| std::cmp::min(old, v)));
            }
        } else if !valid || (r.epoch != WAIT_READY && !live(r, epoch)) {
            updates.push((*k, row(epoch, id, LAPSED)));
        } else if !funded(r) {
            if roll {
                choice = Some((0, 0, id));
            }
        } else if ready && r.epoch == WAIT_READY {
            updates.push((*k, row(epoch, id, r.capital)));
        }
    }
    for (k, r) in updates {
        put_row(b, k, r, j);
    }
    if let Some((_, _, id)) = choice {
        control = row(epoch, id, 0);
        if entry(b, id).is_some_and(|r| r.capital == QUEUED) {
            put_row(b, key(id), row(WAIT_READY, id, u128::from(price) << 64), j);
        }
    }
    let id = model(&control);
    if let Some(mut r) = entry(b, id).filter(|r| r.capital > 0 && r.capital < LAPSED && !funded(r)) {
        let target = (r.capital >> 64) as u64;
        if target != price {
            return Err("changed first EXEC price");
        }
        let take = carve.min(target.checked_sub(r.capital as u64).ok_or("first EXEC overfunded")?);
        r.capital += u128::from(take);
        control.capital += u128::from(take);
        if control.capital > u128::from(b.header.allocation.ok_or("missing first EXEC allocation")?.accrued_sompi) {
            return Err("first EXEC exceeds worker carve");
        }
        if ready && funded(&r) {
            r.epoch = epoch;
        }
        put_row(b, key(id), r, j);
    }
    put_row(b, pk, control, j);
    Ok(())
}
pub(super) fn mark_used(b: &mut Book, id: Hash64, epoch: u64, j: &mut Writes) {
    if !b.models.contains_key(&pool()) {
        return;
    }
    if entry(b, id).is_none_or(|r| r.capital < LAPSED) {
        put_row(b, key(id), row(epoch, id, USED), j);
    }
}

impl PalwBondBudgetStateV1 {
    /// Only signed, model-bound EXEC reservations can consume the dedicated debit.
    /// None means normal admission must still run in full.
    #[allow(clippy::too_many_arguments)]
    pub fn reserve_first_exec_v1(
        &mut self,
        policy: &PalwBondBudgetPolicyV1,
        capital: u64,
        claim_id: Hash64,
        bond: PalwBondKeyV2,
        id: Hash64,
        daa: u64,
        ask: PalwBudgetAskV1,
        origin: PalwBudgetOriginV1,
        j: &mut Writes,
    ) -> Result<Option<u64>, PalwBudgetRefusalV1> {
        let Some(r) = entry(self, id) else { return Ok(None) };
        let Some(e) = self.header.allocation else { return Ok(None) };
        if !live(&r, e.index)
            || !eligible(self, id, e.index)
            || !matches!(origin, PalwBudgetOriginV1::Moe2ExecBound { .. } | PalwBudgetOriginV1::FastJobOffer { .. })
            || ask.block_units != 0
            || ask.final_weight != 0
            || ask.reward_sompi != r.capital as u64
        {
            return Ok(None);
        }
        let rate = u128::from(palw_bond_budget_export_cap_v1(policy, 1000));
        if policy.digest() != self.header.policy_digest
            || rate == 0
            || ask.liability_sompi != (u128::from(ask.reward_sompi) * 1000).div_ceil(rate)
            || daa < e.start_daa
            || self.models.get(&pool()).is_none_or(|p| !is_record(p) || p.epoch != e.index)
        {
            return Err(PalwBudgetRefusalV1::Short { dim: PalwBudgetDimV1::Reward });
        }
        let mode = PalwHoldModeV1::for_origin(origin);
        let grant = self.preview_claim_moded_v1(policy, capital, bond, None, ask, mode)?;
        if grant.reward_sompi != ask.reward_sompi {
            return Err(PalwBudgetRefusalV1::Short { dim: PalwBudgetDimV1::Reward });
        }
        self.reserve_liable_moded_v1(
            policy,
            capital,
            claim_id,
            bond,
            Some((id, first_lead::DEDICATED_DEBIT)),
            daa,
            grant,
            ask.liability_sompi,
            origin,
            true,
            mode,
            j,
        )?;
        mark_used(self, id, e.index, j);
        Ok(Some(first_lead::DEDICATED_DEBIT))
    }
}

pub(crate) fn view(b: &Book, id: Hash64, roll_pending: bool) -> Option<serde_json::Value> {
    let r = entry(b, id)?;
    let e = b.header.allocation?;
    let active = r.capital != QUEUED && r.capital < LAPSED;
    let started = active && r.epoch != WAIT_READY;
    let status = match r.capital {
        QUEUED => "queued",
        USED => "used",
        LAPSED => "expired",
        _ if !funded(&r) => "funding",
        _ if !started => "waitingForJointReady",
        _ if live(&r, e.index) => "reserved",
        _ => "expired",
    };
    Some(serde_json::json!({
      "status":status,
      "rewardSompi":active.then_some((r.capital>>64) as u64),
      "fundedSompi":active.then_some(r.capital as u64),
      "expiresExclusiveEpoch":if started {r.epoch.checked_add(first_lead::t12::EXEC_V4_EPOCHS)}else{None},
      "budgetReady":!roll_pending&&live(&r,e.index)&&eligible(b,id,e.index),
      "requiresSignedQuoteAndServiceChecks":true
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::TransactionOutpoint;
    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }
    fn bond() -> PalwBondKeyV2 {
        PalwBondKeyV2(TransactionOutpoint::new(h(100), 1))
    }
    fn book() -> (PalwBondBudgetPolicyV1, Book) {
        let p = crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1();
        let mut b = Book::new(0, &p);
        let alloc = palw_model_bond_allocation_estimate_v1();
        b.assign(&alloc, bond(), &[(h(1), 7000), (h(2), 7000)], 1, 14000, 0, |_| true, &mut vec![]).unwrap();
        roll(&mut b, 2);
        (p, b)
    }
    fn roll(b: &mut Book, e: u64) {
        b.roll_epoch_v3(
            &palw_model_bond_allocation_estimate_v1(),
            e,
            e * 720,
            |_| (14000, true),
            &BTreeMap::new(),
            |_, a| a,
            &mut vec![],
        );
    }
    fn step(b: &mut Book, carve: u64, ready: bool) {
        let e = b.header.allocation.unwrap().index;
        b.accrue(carve, &mut vec![]);
        advance(b, e, 5, carve, ready, |_| Some(1), |_| true, &mut vec![]).unwrap();
    }
    #[test]
    fn first_exec_partial_before_roll_then_wait_for_tb1_and_expire_once() {
        let (_, mut b) = book();
        b.accrue(100, &mut vec![]);
        step(&mut b, 3, false);
        let id = h(1).min(h(2));
        let other = h(1).max(h(2));
        assert_eq!(b.model_available(&id), 50);
        assert_eq!(entry(&b, id).unwrap().capital as u64, 3);
        assert_eq!(entry(&b, other).unwrap().capital, QUEUED);
        roll(&mut b, 3);
        step(&mut b, 4, false);
        assert_eq!(deduction(&b, 3), 2);
        assert_eq!(b.model_available(&id), 1);
        assert_eq!(view(&b, id, false).unwrap()["status"], "waitingForJointReady");
        roll(&mut b, 4);
        step(&mut b, 5, true);
        assert_eq!(deduction(&b, 4), 5);
        for m in [id, other] {
            assert_eq!(view(&b, m, false).unwrap()["budgetReady"], true);
            assert_eq!(view(&b, m, true).unwrap()["budgetReady"], false);
        }
        roll(&mut b, 5);
        step(&mut b, 2, true);
        assert!(live(&entry(&b, id).unwrap(), 5));
        assert_eq!(deduction(&b, 5), 0);
        roll(&mut b, 6);
        step(&mut b, 5, true);
        assert_eq!(entry(&b, id).unwrap().capital, LAPSED);
        enroll(&mut b, id, 0, false, &mut vec![]);
        assert_eq!(entry(&b, id).unwrap().capital, LAPSED);
    }
    #[test]
    fn first_exec_exact_liability_replay_and_single_debit() {
        let (p, mut b) = book();
        step(&mut b, 5, true);
        let id = h(1).min(h(2));
        let origin = PalwBudgetOriginV1::Moe2ExecBound { expires_at: 2200, close: h(19), slot: 1 };
        let ask = PalwBudgetAskV1 { reward_sompi: 5, liability_sompi: 20, ..Default::default() };
        let mut j = vec![];
        let before = b.clone();
        let reserve = |b: &mut Book, a, cap, j: &mut Writes| b.reserve_first_exec_v1(&p, cap, h(20), bond(), id, 1441, a, origin, j);
        let cap = crate::constants::MAX_SOMPI;
        assert_eq!(reserve(&mut b, PalwBudgetAskV1 { block_units: 1, ..ask }, cap, &mut j), Ok(None));
        assert!(reserve(&mut b, PalwBudgetAskV1 { liability_sompi: 19, ..ask }, cap, &mut j).is_err());
        assert!(reserve(&mut b, ask, 0, &mut j).is_err());
        assert!(j.is_empty());
        assert_eq!(reserve(&mut b, ask, cap, &mut j), Ok(Some(u64::MAX)));
        assert_eq!(reserve(&mut b, ask, cap, &mut j), Ok(None));
        assert_eq!(b.models[&id].reserved_sompi, 0);
        assert_eq!(b.claim_row(&h(20)).unwrap().model, Some((id, u64::MAX)));
        let after = b.clone();
        for undo in [true, false] {
            for i in 0..j.len() {
                let PalwBudgetWriteV1::Row { table, key, old, new } = &j[if undo { j.len() - i - 1 } else { i }] else { panic!() };
                b.apply_row(*table, key, old, new, undo).unwrap();
            }
            assert!(b == if undo { before.clone() } else { after.clone() });
        }
        roll(&mut b, 3);
        step(&mut b, 5, true);
        assert_eq!(entry(&b, id).unwrap().capital, USED);
        assert_eq!(b.claim_row(&h(20)).unwrap().model, Some((id, u64::MAX)));
    }
}
