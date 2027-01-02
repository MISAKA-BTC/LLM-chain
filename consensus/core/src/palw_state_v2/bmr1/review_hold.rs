//! Reserve unwind work at case opening. A native duty may end while its
//! model is under review. Only its detached amount then consumes extra room.
use super::*;
use crate::palw_tb1::mad2_admission::review::{Action, Record};
use crate::tx::TransactionOutpoint;

// Isolated profile capacity, one scheduling unit per case plus one per lot.
pub(in crate::palw_state_v2) const PRIVATE_UNWIND_UNITS: u32 = 512;
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("invalid BMR1 review hold ledger");

pub(super) fn scheduled(deadline: u64, model: Hash64) -> Vec<u8> {
    let mut key = vec![b'G'];
    key.extend_from_slice(&deadline.to_be_bytes());
    key.extend_from_slice(model.as_byte_slice());
    key
}

fn funding_prefix(bond: PalwBondKeyV2) -> Vec<u8> {
    let mut key = source_key(bond);
    key[0] = b'H';
    key
}

pub(super) fn balance_key(bond: PalwBondKeyV2, r: Record) -> Vec<u8> {
    let mut key = funding_prefix(bond);
    key.extend_from_slice(&r.terms.deadline.to_be_bytes());
    key.extend_from_slice(r.terms.model.as_byte_slice());
    key
}

impl PalwChainStateV2 {
    pub fn bmr1_review_targets_funding(&self, model: Hash64, funding: crate::tx::TransactionOutpoint) -> bool {
        let bond = PalwBondKeyV2(funding);
        self.kernel_route
            .as_ref()
            .is_some_and(|r| r.retirement_lots.range((model, bond, 0)..=(model, bond, u64::MAX)).next().is_some())
    }

    /// Expired rows have no withdrawal or headroom effect, including for
    /// selected-parent reads made before the candidate's expiry sweep.
    pub(crate) fn bmr1_review_balance(&self, bond: PalwBondKeyV2, daa: u64) -> Result<(u64, u64), PalwStateV2Error> {
        let Some(route) = &self.kernel_route else { return Ok((0, 0)) };
        if route.retirement_lots.is_empty() {
            return Ok((0, 0));
        }
        let prefix = funding_prefix(bond);
        let Some(next) = daa.checked_add(1) else { return Ok((0, 0)) };
        let mut start = prefix.clone();
        start.extend_from_slice(&next.to_be_bytes());
        route.aux.range((TABLE, start)..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(&prefix)).try_fold(
            (0u64, 0u64),
            |(total, detached), (_, bytes)| {
                let (a, b): (u64, u64) = borsh::from_slice(bytes).map_err(|_| INVALID)?;
                if b > a {
                    return Err(INVALID);
                }
                Ok((total.checked_add(a).ok_or(INVALID)?, detached.checked_add(b).ok_or(INVALID)?))
            },
        )
    }

    pub(in crate::palw_state_v2) fn opening_lot_scope(&self, model: Hash64, daa: u64) -> Option<crate::palw_bmr1::RetirementLotScope> {
        self.opening_lot_scope_with_limit(model, daa, PRIVATE_UNWIND_UNITS)
    }

    pub(in crate::palw_state_v2) fn opening_lot_scope_with_limit(
        &self,
        model: Hash64,
        daa: u64,
        limit: u32,
    ) -> Option<crate::palw_bmr1::RetirementLotScope> {
        let route = self.kernel_route.as_ref()?;
        let start = scheduled(daa.checked_add(1)?, Hash64::default());
        let used = route
            .aux
            .range((TABLE, start)..)
            .take_while(|((t, k), _)| *t == TABLE && k.first() == Some(&b'G'))
            .try_fold(0u32, |used, (_, raw)| used.checked_add(borsh::from_slice::<u32>(raw).ok()?))?;
        let room = limit.checked_sub(used)?.checked_sub(1)?;
        let lots = self.bmr1_retirement_lot_scope(model, room).ok()?;
        // Opening freezes spending. Check that this parent's receipt set can
        // already be enumerated by the terminal ballot before taking the hold.
        self.bmr1_receipt_scope(model, limit).ok()?;
        Some(lots)
    }
}

fn each_lot(builder: &mut TransitionBuilder<'_>, r: Record, units: u32, open: bool) -> Result<(), PalwStateV2Error> {
    let model = r.terms.model;
    let mut low = (model, PalwBondKeyV2(TransactionOutpoint::new(Hash64::default(), 0)), 0);
    let high = (model, PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_bytes([255; 64]), u32::MAX)), u64::MAX);
    let mut left = units.checked_sub(1).ok_or(INVALID)?;
    while let Some(next) = builder
        .state
        .kernel_route
        .as_ref()
        .ok_or(INVALID)?
        .retirement_lots
        .range((std::ops::Bound::Excluded(low), std::ops::Bound::Included(high)))
        .next()
        .copied()
    {
        left = left.checked_sub(1).ok_or(INVALID)?;
        low = next;
        let (_, bond, index) = next;
        let lot = builder.state.bmr1_lot(bond, index).ok_or(INVALID)?;
        let key = balance_key(bond, r);
        let (total, detached) =
            builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux_row::<(u64, u64)>(TABLE, &key).unwrap_or_default();
        let balance = if open {
            if !lot.held {
                return Err(INVALID);
            }
            (total.checked_add(lot.remaining).ok_or(INVALID)?, detached)
        } else {
            let mut detached = detached.checked_sub(formula::close_review(builder, lot)?).ok_or(INVALID)?;
            if !lot.held {
                let source = builder.state.bmr1_source(bond).ok_or(INVALID)?;
                let (source, released) = source.release(lot, r.terms.deadline, false, lot.sequence).map_err(|_| INVALID)?;
                detached = detached.checked_sub(lot.remaining).ok_or(INVALID)?;
                builder.write_kernel_row(TABLE, source_key(bond), Some(borsh::to_vec(&source).expect("fixed source")))?;
                builder.write_kernel_row(TABLE, lot_key(bond, index), Some(borsh::to_vec(&released).expect("fixed lot")))?;
            }
            (total.checked_sub(lot.remaining).ok_or(INVALID)?, detached)
        };
        if balance.1 > balance.0 {
            return Err(INVALID);
        }
        builder.write_kernel_row(TABLE, key, (balance.0 != 0).then(|| borsh::to_vec(&balance).expect("fixed review balance")))?;
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn open(
    builder: &mut TransitionBuilder<'_>,
    r: Record,
    daa: u64,
) -> Result<crate::palw_bmr1::RetirementLotScope, PalwStateV2Error> {
    let limit = builder.extras.bmr1_policy.map_or(PRIVATE_UNWIND_UNITS, |policy| policy.unwind_units);
    let scope = builder.state.opening_lot_scope_with_limit(r.terms.model, daa, limit).ok_or(INVALID)?;
    if builder.extras.bmr1_policy.is_some() {
        builder.write_kernel_row_encoded_v1(TABLE, &qf1::review_limit_key(r.terms.case_id), Some(&limit))?;
    }
    let units = scope.count.checked_add(1).ok_or(INVALID)?;
    each_lot(builder, r, units, true)?;
    builder.write_kernel_row(
        TABLE,
        scheduled(r.terms.deadline, r.terms.model),
        Some(borsh::to_vec(&units).expect("fixed capacity")),
    )?;
    Ok(scope)
}

pub(in crate::palw_state_v2) fn close(builder: &mut TransitionBuilder<'_>, r: Record) -> Result<(), PalwStateV2Error> {
    let k = scheduled(r.terms.deadline, r.terms.model);
    let units = builder.state.kernel_route.as_ref().and_then(|route| route.aux_row(TABLE, &k)).ok_or(INVALID)?;
    each_lot(builder, r, units, false)?;
    builder.write_kernel_row(TABLE, k, None)
}

/// Consume the signed execution cut. The bond slash is the existing native
/// withdrawal burn obligation. A projected lot cannot debit another purpose.
pub(in crate::palw_state_v2) fn burn_lots(
    builder: &mut TransitionBuilder<'_>,
    record: Record,
    signed: crate::palw_bmr1::RetirementLotScope,
) -> Result<(), PalwStateV2Error> {
    let model = record.terms.model;
    if scheduled_case(&builder.state, model) != Some(record) {
        return Err(INVALID);
    }
    let schedule = scheduled(record.terms.deadline, model);
    let units: u32 = builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux_row(TABLE, &schedule).ok_or(INVALID)?;
    let capacity = qf1::review_limit(&builder.state, record.terms.case_id)?;
    let limit = units.checked_sub(1).filter(|&n| n < capacity).ok_or(INVALID)?;
    let mut debits = Vec::new();
    if builder.state.visit_retirement_lots(model, limit, |debit| debits.push(debit))? != signed {
        return Err(INVALID);
    }
    for group in debits.chunk_by(|a, b| a.lot.funding == b.lot.funding) {
        let bond = group[0].lot.funding;
        let balance = balance_key(bond, record);
        let (held, detached): (u64, u64) =
            builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux_row(TABLE, &balance).ok_or(INVALID)?;
        let total = group.iter().try_fold(0u64, |n, debit| n.checked_add(debit.lot.remaining)).ok_or(INVALID)?;
        if held != total || detached > held {
            return Err(INVALID);
        }
        let mut source = builder.state.bmr1_source(bond).ok_or(INVALID)?;
        for debit in group {
            let lot = debit.lot;
            super::qf1::retiring(builder, lot)?;
            let (next, consumed) = source.retire(lot, model, lot.sequence).map_err(|_| INVALID)?;
            if next.reserved != debit.remaining_source_reservation || consumed.remaining != 0 {
                return Err(INVALID);
            }
            builder.write_kernel_row_encoded_v1(TABLE, &lot_key(bond, lot.index), Some(&consumed))?;
            source = next;
        }
        if builder.slash_bond(bond, total.into())? != total
            || builder.state.bond(&bond).ok_or(INVALID)?.collateral != group.last().ok_or(INVALID)?.remaining_bond_collateral
        {
            return Err(INVALID);
        }
        builder.write_kernel_row_encoded_v1(TABLE, &source_key(bond), Some(&source))?;
        builder.write_kernel_row(TABLE, balance, None)?;
    }
    builder.write_kernel_row(TABLE, schedule, None)
}

pub(in crate::palw_state_v2) fn expire(builder: &mut TransitionBuilder<'_>, daa: u64) -> Result<(), PalwStateV2Error> {
    let end = scheduled(daa, Hash64::from_bytes([255; 64]));
    loop {
        let Some(route) = &builder.state.kernel_route else { return Ok(()) };
        let Some(((_, k), _)) = route.aux.range((TABLE, vec![b'G'])..=(TABLE, end.clone())).next() else { return Ok(()) };
        let model = Hash64::from_bytes(k.get(9..).and_then(|x| x.try_into().ok()).ok_or(INVALID)?);
        let r = builder.state.retirement_review(model).ok_or(INVALID)?;
        if r.terms.action != Action::Open || scheduled(r.terms.deadline, model) != *k {
            return Err(INVALID);
        }
        close(builder, r)?;
    }
}

pub(super) fn scheduled_case(state: &PalwChainStateV2, model: Hash64) -> Option<Record> {
    let r = state.retirement_review(model)?;
    (r.terms.action == Action::Open && state.kernel_route.as_ref()?.aux.contains_key(&(TABLE, scheduled(r.terms.deadline, model))))
        .then_some(r)
}

pub(super) fn detach(builder: &mut TransitionBuilder<'_>, r: Record, lot: Lot) -> Result<Lot, PalwStateV2Error> {
    let key = balance_key(lot.funding, r);
    let (total, detached): (u64, u64) =
        builder.state.kernel_route.as_ref().and_then(|route| route.aux_row(TABLE, &key)).ok_or(INVALID)?;
    let next = detached.checked_add(lot.remaining).filter(|n| *n <= total).ok_or(INVALID)?;
    if !lot.held || lot.liability_until.is_some() {
        return Err(INVALID);
    }
    builder.write_kernel_row(TABLE, key, Some(borsh::to_vec(&(total, next)).expect("fixed review balance")))?;
    Ok(Lot { held: false, sequence: lot.sequence.checked_add(1).ok_or(INVALID)?, ..lot })
}

/// A claim rebound restores the same frozen atoms to ordinary exposure.
pub(super) fn reattach(builder: &mut TransitionBuilder<'_>, r: Record, lot: Lot) -> Result<Lot, PalwStateV2Error> {
    let key = balance_key(lot.funding, r);
    let (total, detached): (u64, u64) =
        builder.state.kernel_route.as_ref().and_then(|route| route.aux_row(TABLE, &key)).ok_or(INVALID)?;
    if lot.held || lot.liability_until.is_some() || detached > total {
        return Err(INVALID);
    }
    let balance = (total, detached.checked_sub(lot.remaining).ok_or(INVALID)?);
    builder.write_kernel_row(TABLE, key, Some(borsh::to_vec(&balance).expect("fixed review balance")))?;
    Ok(Lot { held: true, sequence: lot.sequence.checked_add(1).ok_or(INVALID)?, ..lot })
}

/// The post-Final producer's original budget still owns this lot. A Court
/// debit during a model review reduces the amount a later vote may burn.
pub(super) fn collect_held(
    builder: &mut TransitionBuilder<'_>,
    record: Record,
    lot: Lot,
    amount: u64,
) -> Result<(), PalwStateV2Error> {
    let k = balance_key(lot.funding, record);
    let (total, detached): (u64, u64) =
        builder.state.kernel_route.as_ref().and_then(|route| route.aux_row(TABLE, &k)).ok_or(INVALID)?;
    let left = total.checked_sub(amount).filter(|n| *n >= detached).ok_or(INVALID)?;
    if !lot.held || amount > lot.remaining {
        return Err(INVALID);
    }
    builder.write_kernel_row_encoded_v1(TABLE, &k, (left > 0).then_some(&(left, detached)))
}

pub(super) fn change_detached(
    builder: &mut TransitionBuilder<'_>,
    r: Record,
    bond: PalwBondKeyV2,
    old: u64,
    new: u64,
) -> Result<(), PalwStateV2Error> {
    if old == new {
        return Ok(());
    }
    let k = balance_key(bond, r);
    let (total, detached): (u64, u64) =
        builder.state.kernel_route.as_ref().and_then(|route| route.aux_row(TABLE, &k)).ok_or(INVALID)?;
    let next = detached.checked_sub(old).and_then(|n| n.checked_add(new)).filter(|n| *n <= total).ok_or(INVALID)?;
    builder.write_kernel_row(TABLE, k, Some(borsh::to_vec(&(total, next)).expect("fixed review balance")))
}
