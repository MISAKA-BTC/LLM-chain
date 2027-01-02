//! A priced escrow can be accountable to both the live claim and its budget.
//! The larger obligation binds the source once. Review preserves the actual
//! lot at opening even if one or both obligations subsequently end.
use super::*;
use borsh::{BorshDeserialize, BorshSerialize};

const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("inconsistent BMR1 priced escrow");

#[derive(Clone, Copy, BorshDeserialize, BorshSerialize)]
pub(in crate::palw_state_v2) struct Exposure {
    model: Hash64,
    /// Original budget liability attributable to this escrow, until its own deadline.
    budget: u64,
    /// Amount already counted by the ordinary claim exposure.
    live: u64,
    /// Zero after full release. A later authorized rebound allocates a fresh lot.
    index: u64,
    ended: bool,
}

impl Exposure {
    fn required(self) -> u64 {
        self.budget.max(self.live)
    }
}

fn funding(bond: PalwBondKeyV2) -> Vec<u8> {
    let mut row_key = source_key(bond);
    row_key[0] = b'f';
    row_key
}

fn record(bond: PalwBondKeyV2, id: Hash64) -> Vec<u8> {
    let mut row_key = funding(bond);
    row_key.extend_from_slice(id.as_byte_slice());
    row_key
}

pub(super) fn owner(bond: PalwBondKeyV2, index: u64) -> Vec<u8> {
    let mut row_key = lot_key(bond, index);
    row_key[0] = b'c';
    row_key
}

fn read(state: &PalwChainStateV2, bond: PalwBondKeyV2, id: Hash64) -> Result<Option<Exposure>, PalwStateV2Error> {
    let raw = state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, record(bond, id))));
    raw.map(|v| borsh::from_slice(v).map_err(|_| INVALID)).transpose()
}

/// Resolve the original price without repricing a legacy claim. A retired
/// row can keep its historical pointer until the budget lifecycle ends.
pub(super) fn restored_price(state: &PalwChainStateV2, lot: Lot, id: Hash64) -> Result<u64, PalwStateV2Error> {
    let row = read(state, lot.funding, id)?.ok_or(INVALID)?;
    if row.index != lot.index || row.model != lot.model || lot.purpose != Purpose::Mining {
        return Err(INVALID);
    }
    if state.bmr1_retirement(row.model).is_some() {
        return if lot.remaining == 0 { Ok(0) } else { Err(INVALID) };
    }
    if !lot.held || lot.remaining < row.required()
        || lot.remaining > row.required() && review_hold::scheduled_case(state, lot.model).is_none()
    {
        return Err(INVALID);
    }
    Ok(row.required())
}

/// Every nonzero priced index must resolve back to this exact claim.
pub(super) fn check_restored_price_row(
    state: &PalwChainStateV2, bond: PalwBondKeyV2, id: Hash64,
) -> Result<(), PalwStateV2Error> {
    let row = read(state, bond, id)?.ok_or(INVALID)?;
    if row.index == 0 {
        return if row.required() == 0 { Ok(()) } else { Err(INVALID) };
    }
    let route = state.kernel_route.as_ref().ok_or(INVALID)?;
    let lot = state.bmr1_lot_checked_v1(bond, row.index)?.ok_or(INVALID)?;
    if route.aux_row::<Hash64>(TABLE, &owner(bond, row.index)) != Some(id) {
        return Err(INVALID);
    }
    restored_price(state, lot, id).map(|_| ())
}

/// The priced escrow has its own claim and reverse-lot records. Review can
/// freeze a larger balance than either obligation still authorizes.
pub(super) fn priced_court_escrow(
    state: &PalwChainStateV2,
    bond: PalwBondKeyV2,
    claim: Hash64,
    model: Hash64,
    index: u64,
    maximum: u64,
) -> Result<bool, crate::palw_bmr1::Refusal> {
    use crate::palw_bmr1::Refusal;
    let Some(row) = read(state, bond, claim).map_err(|_| Refusal::WrongSource)? else { return Ok(false) };
    let route = state.kernel_route.as_ref().ok_or(Refusal::WrongSource)?;
    if index == 0 || row.index != index || row.model != model || route.aux_row::<Hash64>(TABLE, &owner(bond, index)) != Some(claim) {
        return Err(Refusal::WrongSource);
    }
    let now = state.last_point().ok_or(Refusal::WrongSource)?.daa_score;
    let deadline = route
        .aux
        .get(&(TABLE, key(b'i', &claim.as_bytes())))
        .map(|raw| borsh::from_slice::<u64>(raw).map_err(|_| Refusal::WrongSource))
        .transpose()?;
    let budget = if deadline.is_some_and(|daa| daa <= now) { 0 } else { row.budget };
    if maximum > row.live.max(budget) {
        return Err(Refusal::InsufficientCollateral);
    }
    Ok(true)
}

pub(in crate::palw_state_v2) fn tracked(state: &PalwChainStateV2, bond: PalwBondKeyV2, id: Hash64) -> Result<bool, PalwStateV2Error> {
    Ok(read(state, bond, id)?.is_some())
}

pub(super) fn model(state: &PalwChainStateV2, bond: PalwBondKeyV2, id: Hash64) -> Result<Option<Hash64>, PalwStateV2Error> {
    Ok(read(state, bond, id)?.filter(|r| r.budget > 0).map(|r| r.model))
}

pub(super) fn supplement(state: &PalwChainStateV2, bond: PalwBondKeyV2, now: u64) -> Result<u128, PalwStateV2Error> {
    let Some(route) = &state.kernel_route else { return Ok(0) };
    let prefix = funding(bond);
    route.aux.range((TABLE, prefix.clone())..).take_while(|((t, row_key), _)| *t == TABLE && row_key.starts_with(&prefix)).try_fold(
        0u128,
        |sum, ((_, row_key), v)| {
            let row: Exposure = borsh::from_slice(v).map_err(|_| INVALID)?;
            let excess = row.budget.saturating_sub(row.live);
            if excess == 0 || state.bmr1_retirement(row.model).is_some() {
                return Ok(sum);
            }
            let id: &[u8; 64] = row_key[prefix.len()..].try_into().map_err(|_| INVALID)?;
            let until: Option<u64> = route.aux_row(TABLE, &key(b'i', id));
            if until.is_some_and(|d| d <= now) && !state.retirement_review(row.model).is_some_and(|r| r.active(now)) {
                return Ok(sum);
            }
            sum.checked_add(u128::from(excess)).ok_or(INVALID)
        },
    )
}

fn resize(
    builder: &mut TransitionBuilder<'_>,
    bond: PalwBondKeyV2,
    id: Hash64,
    row: &mut Exposure,
    old_required: u64,
    frozen: bool,
) -> Result<(), PalwStateV2Error> {
    let need = row.required();
    if row.index == 0 && need == 0 {
        return Ok(());
    }
    let backing = builder.state.bond(&bond).ok_or(INVALID)?;
    let mut source = builder.state.bmr1_source_checked_v1(bond)?.unwrap_or(Source {
        funding: bond,
        owner: backing.operator_id,
        sequence: 0,
        reserved: 0,
    });
    if source.funding != bond || source.owner != backing.operator_id {
        return Err(INVALID);
    }
    let mut lot = if row.index == 0 {
        if frozen {
            return Err(INVALID);
        }
        let (reserved_source, lot) =
            source.reserve(backing.collateral, row.model, Purpose::Mining, need, None).map_err(|_| INVALID)?;
        ensure_unused_lot(&builder.state, bond, lot.index)?;
        source = reserved_source;
        row.index = lot.index;
        builder.write_kernel_row(TABLE, owner(bond, lot.index), Some(borsh::to_vec(&id).expect("claim id")))?;
        Lot { held: true, ..lot }
    } else {
        let lot = builder.state.bmr1_lot_checked_v1(bond, row.index)?.ok_or(INVALID)?;
        let pointer = builder.state.kernel_route.as_ref().and_then(|r| r.aux_row::<Hash64>(TABLE, &owner(bond, lot.index)));
        if pointer != Some(id)
            || lot.funding != bond
            || lot.index != row.index
            || lot.owner != source.owner
            || lot.model != row.model
            || lot.purpose != Purpose::Mining
            || !lot.held
            || lot.remaining < old_required
        {
            return Err(INVALID);
        }
        if frozen {
            let case = review_hold::scheduled_case(&builder.state, row.model).ok_or(INVALID)?;
            if need > lot.remaining {
                return Err(INVALID);
            }
            review_hold::change_detached(builder, case, bond, lot.remaining - old_required, lot.remaining - need)?;
            return Ok(());
        }
        if need == lot.remaining {
            return Ok(());
        }
        let retained = source.reserved.checked_sub(lot.remaining).and_then(|n| n.checked_add(need)).ok_or(INVALID)?;
        if need > lot.remaining && retained > backing.collateral {
            return Err(INVALID);
        }
        source.reserved = retained;
        Lot { remaining: need, sequence: lot.sequence.checked_add(1).ok_or(INVALID)?, ..lot }
    };
    if need == 0 {
        builder.write_kernel_row(TABLE, owner(bond, lot.index), None)?;
        row.index = 0;
        lot.held = false;
    }
    builder.write_kernel_row(TABLE, source_key(bond), Some(borsh::to_vec(&source).expect("fixed source")))?;
    builder.write_kernel_row(TABLE, lot_key(bond, lot.index), Some(borsh::to_vec(&lot).expect("fixed lot")))
}

fn write(builder: &mut TransitionBuilder<'_>, bond: PalwBondKeyV2, id: Hash64, row: Exposure) -> Result<(), PalwStateV2Error> {
    let keep = !(row.ended && row.budget == 0 && row.index == 0);
    builder.write_kernel_row(TABLE, record(bond, id), keep.then(|| borsh::to_vec(&row).expect("fixed priced exposure")))
}

pub(super) fn claim_change(
    builder: &mut TransitionBuilder<'_>,
    bond: PalwBondKeyV2,
    id: Hash64,
    model: Hash64,
    old: Option<u64>,
    new: Option<u64>,
) -> Result<(), PalwStateV2Error> {
    let saved = read(&builder.state, bond, id)?;
    let mut row = match (old, saved) {
        (None, None) => Exposure { model, budget: 0, live: 0, index: 0, ended: false },
        (Some(_), None) => return Ok(()), // The historical claim has no priced lot.
        (Some(before), Some(r)) if r.live == before && !r.ended && r.model == model => r,
        _ => return Err(INVALID),
    };
    let previous = saved.map_or(0, Exposure::required);
    row.live = new.unwrap_or(0);
    row.ended = new.is_none();
    let frozen = review_hold::scheduled_case(&builder.state, model).is_some();
    resize(builder, bond, id, &mut row, previous, frozen)?;
    write(builder, bond, id, row)
}

/// Bind the original price to the row actually reserved by the budget writer.
pub(in crate::palw_state_v2) fn bind_budget(
    builder: &mut TransitionBuilder<'_>,
    bond: PalwBondKeyV2,
    id: Hash64,
) -> Result<(), PalwStateV2Error> {
    let Some(mut row) = read(&builder.state, bond, id)? else { return Ok(()) };
    let claim = builder.state.claim(&id).ok_or(INVALID)?;
    let actual = builder.state.bond_budget().and_then(|b| b.claim_row(&id)).ok_or(INVALID)?;
    let total =
        claim.reserved.checked_add(claim.rights_reserved).and_then(|fixed| fixed.checked_add(u128::from(row.live))).ok_or(INVALID)?;
    if row.ended
        || row.budget != 0
        || claim.bond != bond
        || actual.bond != bond
        || actual.accepted_daa != claim.accepted_daa
        || claim.class_id != row.model
        || !actual.open
        || actual.liability_sompi != total
    {
        return Err(INVALID);
    }
    row.budget = row.live;
    write(builder, bond, id, row)
}

/// After the live escrow releases, its original budget can still own a
/// priced principal. A review may also retain a detached, uncollectible tail.
pub(super) fn court_budget_lot(
    state: &PalwChainStateV2,
    bond: PalwBondKeyV2,
    id: Hash64,
) -> Result<Option<(Lot, u64)>, PalwStateV2Error> {
    let Some(row) = read(state, bond, id)? else { return Ok(None) };
    if row.live != 0 || row.budget == 0 || state.bmr1_retirement(row.model).is_some() {
        return Ok(None);
    }
    let lot = state.bmr1_lot(bond, row.index).ok_or(INVALID)?;
    if lot.model != row.model || !lot.held || lot.remaining < row.budget {
        return Err(INVALID);
    }
    Ok(Some((lot, row.budget)))
}

pub(super) fn settle_court_budget_lot(
    builder: &mut TransitionBuilder<'_>,
    id: Hash64,
    mut lot: Lot,
    debit: u64,
) -> Result<Lot, PalwStateV2Error> {
    let mut row = read(&builder.state, lot.funding, id)?.ok_or(INVALID)?;
    if row.index != lot.index || row.live != 0 || lot.model != row.model {
        return Err(INVALID);
    }
    row.budget = row.budget.checked_sub(debit).ok_or(INVALID)?;
    if lot.remaining == 0 {
        builder.write_kernel_row(TABLE, owner(lot.funding, lot.index), None)?;
        row.index = 0;
        lot.held = false;
    }
    write(builder, lot.funding, id, row)?;
    Ok(lot)
}

pub(super) fn end_budget(builder: &mut TransitionBuilder<'_>, bond: PalwBondKeyV2, id: Hash64) -> Result<(), PalwStateV2Error> {
    let Some(mut row) = read(&builder.state, bond, id)? else { return Ok(()) };
    if row.budget == 0 {
        return Ok(());
    }
    if builder.state.bmr1_retirement(row.model).is_some() {
        if row.index != 0 {
            let lot = builder.state.bmr1_lot(bond, row.index).ok_or(INVALID)?;
            if lot.model != row.model || lot.remaining != 0 {
                return Err(INVALID);
            }
            builder.write_kernel_row(TABLE, owner(bond, row.index), None)?;
        }
        return builder.write_kernel_row(TABLE, record(bond, id), None);
    }
    let previous = row.required();
    row.budget = 0;
    let frozen = review_hold::scheduled_case(&builder.state, row.model).is_some();
    resize(builder, bond, id, &mut row, previous, frozen)?;
    write(builder, bond, id, row)
}

pub(super) fn close_review(builder: &mut TransitionBuilder<'_>, lot: Lot) -> Result<u64, PalwStateV2Error> {
    let Some(id) = builder.state.kernel_route.as_ref().and_then(|r| r.aux_row(TABLE, &owner(lot.funding, lot.index))) else {
        return Ok(0);
    };
    let mut row = read(&builder.state, lot.funding, id)?.ok_or(INVALID)?;
    if row.index != lot.index || row.model != lot.model {
        return Err(INVALID);
    }
    let need = row.required();
    let detached = lot.remaining.checked_sub(need).ok_or(INVALID)?;
    if detached > 0 {
        resize(builder, lot.funding, id, &mut row, need, false)?;
        write(builder, lot.funding, id, row)?;
    }
    Ok(detached)
}
