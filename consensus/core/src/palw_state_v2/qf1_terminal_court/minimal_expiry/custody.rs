//! Check the accepted EXEC at cold import and the exact release at a replay
//! edge. The aggregate model and bond balances may already include another Job.
use super::*;
use crate::palw_bond_budget_v1::{
    PALW_BUDGET_TABLE_BONDS_V1, PALW_BUDGET_TABLE_CLAIMS_V1, PALW_BUDGET_TABLE_MODELS_V1, PalwBondBudgetStateV1, PalwBudgetBondRowV1,
    PalwBudgetClaimRowV1, PalwModelBudgetRowV1,
};

type Expired = (Hash64, u64, u64);

fn receipt(key: &[u8], raw: &[u8]) -> Result<(Hash64, Expired), PalwStateV2Error> {
    let suffix = key.strip_prefix(DEFERRED_AWARD_EXPIRED).ok_or_else(mismatch)?;
    let claim = Hash64::from_bytes(suffix.try_into().map_err(|_| mismatch())?);
    Ok((claim, borsh::from_slice(raw).map_err(|_| mismatch())?))
}

fn closed(
    state: &PalwChainStateV2,
    value: &IsolatedMinimalActivationV1,
    claim: Hash64,
    record: Expired,
    now: u64,
) -> Result<(), PalwStateV2Error> {
    let (id, at, released) = record;
    let route = state.kernel_route.as_ref().ok_or_else(mismatch)?;
    let offer = selected_contract(state, value, claim, id, at)?;
    let accepted = state.fast_cycle_offer(offer).map_err(|_| mismatch())?.ok_or_else(mismatch)?;
    // A collected row or a previous Court return can leave zero to release.
    // An indivisible Job never returns a fraction of its signed ceiling.
    if now < at
        || state.qf1_deferred_award_window(claim) != Some((id, at))
        || state.qf1_expired_award(claim) != Some(record)
        || pending_deferred_award_due(route, at, claim).map_err(|_| mismatch())?.is_some()
        || (released != 0 && released != accepted.reserved_reward_sompi)
        || state
            .bond_budget()
            .and_then(|book| book.claim_row(&id))
            .is_some_and(|row| row.live || row.open || row.reserved.reward_sompi != 0)
    {
        return Err(mismatch());
    }
    Ok(())
}

impl PalwChainStateV2 {
    pub(in crate::palw_state_v2) fn check_minimal_reward_expiries_v1(&self) -> Result<(), PalwStateV2Error> {
        let Some(value) = self.gc2_minimal_contract().map_err(|_| mismatch())? else {
            return Ok(());
        };
        let route = self.kernel_route.as_ref().ok_or_else(mismatch)?;
        let _workspace = reserve_native_requests_v1(2 * crate::palw_fast_final600::offer::MAX_BODY_BYTES as u64)
            .map_err(PalwStateV2Error::NativeResource)?;
        for prefix in [MINIMAL_DEFERRED_AWARD_DUE, DEFERRED_AWARD_EXPIRED] {
            for ((table, key), raw) in route.aux.range((TABLE, prefix.to_vec())..) {
                if *table != TABLE || !key.starts_with(prefix) {
                    break;
                }
                if prefix == MINIMAL_DEFERRED_AWARD_DUE {
                    let (at, claim) = decode_deferred_award_due_key(key).ok_or_else(mismatch)?;
                    let id = borsh::from_slice(raw).map_err(|_| mismatch())?;
                    if self.qf1_deferred_award_window(claim) != Some((id, at))
                        || route.aux.contains_key(&(TABLE, public_key(DEFERRED_AWARD_EXPIRED, claim)))
                    {
                        return Err(mismatch());
                    }
                    selected_contract(self, &value, claim, id, at)?;
                    if self.last_point().is_none_or(|point| point.daa_score < at)
                        && self.bond_budget().and_then(|book| book.claim_row(&id)).is_none()
                    {
                        return Err(mismatch());
                    }
                } else {
                    let (claim, record) = receipt(key, raw)?;
                    if snapshot_is_minimal(route, claim, record.0, record.1).map_err(|_| mismatch())? {
                        closed(self, &value, claim, record, self.last_point().ok_or_else(mismatch)?.daa_score)?;
                    }
                }
            }
        }
        Ok(())
    }
}

// Use the writer's local before/after pairs: a second Job in this
// block can debit the same model and bond before or after this one.
fn check_accounts(
    book: &PalwBondBudgetStateV1,
    entries: &[PalwDeltaEntryV2],
    main: usize,
    id: Hash64,
    row: PalwBudgetClaimRowV1,
) -> Result<(), PalwStateV2Error> {
    if book.claim_row(&id) != Some(&row) {
        return Err(mismatch());
    }
    let amount = row.reserved.reward_sompi;
    let views = book.unissued_exec_views(id, &row).map_err(|_| mismatch())?;
    let first = main.checked_sub(usize::from(row.in_window)).ok_or_else(mismatch)?;
    if let Some((model, _)) = book.unissued_exec_model(&row) {
        let Some(PalwDeltaEntryV2::BondBudgetRow { table: PALW_BUDGET_TABLE_MODELS_V1, key, old: Some(old), new: Some(new) }) =
            first.checked_sub(1).and_then(|index| entries.get(index))
        else {
            return Err(mismatch());
        };
        let mut expected: PalwModelBudgetRowV1 = borsh::from_slice(old).map_err(|_| mismatch())?;
        expected.reserved_sompi = expected.reserved_sompi.checked_sub(amount).ok_or_else(mismatch)?;
        if key.as_slice() != model.as_byte_slice().as_slice()
            || row.model != Some((model, expected.epoch))
            || borsh::from_slice::<PalwModelBudgetRowV1>(new).map_err(|_| mismatch())? != expected
        {
            return Err(mismatch());
        }
    }
    let mut tail = entries[first..].iter();
    for (owner, before) in std::iter::once((id, row)).chain(views.into_iter().flatten()) {
        if before.in_window {
            let Some(PalwDeltaEntryV2::BondBudgetRow { table: PALW_BUDGET_TABLE_BONDS_V1, key, old: Some(old), new: Some(new) }) =
                tail.next()
            else {
                return Err(mismatch());
            };
            let mut expected: PalwBudgetBondRowV1 = borsh::from_slice(old).map_err(|_| mismatch())?;
            expected.window.reward_sompi = expected.window.reward_sompi.checked_sub(amount).ok_or_else(mismatch)?;
            if borsh::from_slice::<PalwBondKeyV2>(key).map_err(|_| mismatch())? != before.bond
                || borsh::from_slice::<PalwBudgetBondRowV1>(new).map_err(|_| mismatch())? != expected
            {
                return Err(mismatch());
            }
        }
        let Some(PalwDeltaEntryV2::BondBudgetRow { table: PALW_BUDGET_TABLE_CLAIMS_V1, key, old: Some(old), new: Some(new) }) =
            tail.next()
        else {
            return Err(mismatch());
        };
        let mut expected = before;
        expected.reserved.reward_sompi = 0;
        if key.as_slice() != owner.as_byte_slice().as_slice()
            || borsh::from_slice::<PalwBudgetClaimRowV1>(old).map_err(|_| mismatch())? != before
            || borsh::from_slice::<PalwBudgetClaimRowV1>(new).map_err(|_| mismatch())? != expected
        {
            return Err(mismatch());
        }
    }
    Ok(())
}

// The first claim edit is the unissued return. Subsequent close/forget
// edits leave its reward at zero. A previously returned or collected right
// cannot be counted as a second positive release.
fn release_edge(
    entries: &[PalwDeltaEntryV2],
    id: Hash64,
    released: u64,
    parent: Option<&PalwBondBudgetStateV1>,
) -> Result<(), PalwStateV2Error> {
    let mut remaining = released;
    for (index, entry) in entries.iter().enumerate() {
        let PalwDeltaEntryV2::BondBudgetRow { table: PALW_BUDGET_TABLE_CLAIMS_V1, key, old, new } = entry else {
            continue;
        };
        if key.as_slice() != id.as_byte_slice().as_slice() {
            continue;
        }
        let mut before: PalwBudgetClaimRowV1 = borsh::from_slice(old.as_deref().ok_or_else(mismatch)?).map_err(|_| mismatch())?;
        let after = new.as_deref().map(borsh::from_slice::<PalwBudgetClaimRowV1>).transpose().map_err(|_| mismatch())?;
        if before.reserved.reward_sompi != remaining || after.is_some_and(|row| row.reserved.reward_sompi != 0) {
            return Err(mismatch());
        }
        if remaining != 0 {
            if let Some(book) = parent {
                check_accounts(book, entries, index, id, before)?;
            }
            before.reserved.reward_sompi = 0;
            if after != Some(before) {
                return Err(mismatch());
            }
            remaining = 0;
        }
    }
    if remaining != 0 {
        return Err(mismatch());
    }
    Ok(())
}

pub(in crate::palw_state_v2::qf1_terminal_court) fn check_delta(
    state: &PalwChainStateV2,
    delta: &PalwStateDeltaV2,
    revert: bool,
) -> Result<(), PalwStateV2Error> {
    check_entries(state, delta.point, &delta.entries, revert)
}

pub(in crate::palw_state_v2::qf1_terminal_court) fn check_entries(
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    entries: &[PalwDeltaEntryV2],
    child: bool,
) -> Result<(), PalwStateV2Error> {
    let mut start = 0;
    let mut paired_due = None;
    for (i, entry) in entries.iter().enumerate() {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else {
            continue;
        };
        if key.starts_with(MINIMAL_DEFERRED_AWARD_DUE) && new.is_none() {
            let (at, _) = decode_deferred_award_due_key(key).ok_or_else(mismatch)?;
            // Earlier deletes are positive consumption or window shortening.
            if at <= point.daa_score && paired_due != Some(i) {
                return Err(mismatch());
            }
        }
        if !key.starts_with(DEFERRED_AWARD_EXPIRED) {
            continue;
        }
        let Some(value) = state.gc2_minimal_contract().map_err(|_| mismatch())? else {
            continue;
        };
        let route = state.kernel_route.as_ref().ok_or_else(mismatch)?;
        let (claim, record) = receipt(key, new.as_deref().ok_or_else(mismatch)?)?;
        let (id, at, released) = record;
        let _workspace = reserve_native_requests_v1(2 * crate::palw_fast_final600::offer::MAX_BODY_BYTES as u64)
            .map_err(PalwStateV2Error::NativeResource)?;
        if !snapshot_is_minimal(route, claim, id, at).map_err(|_| mismatch())? {
            continue;
        }
        let due = scoped_deferred_award_due_key(MINIMAL_DEFERRED_AWARD_DUE, at, claim);
        if old.is_some()
            || at > point.daa_score
            || !matches!(entries.get(i+1),
            Some(PalwDeltaEntryV2::KernelRouteRow {table:TABLE,key,old:Some(raw),new:None})
            if key == &due && raw.as_slice() == id.as_byte_slice().as_slice())
        {
            return Err(mismatch());
        }
        if child {
            closed(state, &value, claim, record, point.daa_score)?;
        } else {
            let (_, held) = pending_contract(state, &value, claim, id, at)?;
            if held || state.bond_budget().and_then(|book| book.claim_row(&id)).map_or(0, |row| row.reserved.reward_sompi) != released
            {
                return Err(mismatch());
            }
        }
        release_edge(&entries[start..i], id, released, if child { None } else { state.bond_budget() })?;
        paired_due = Some(i + 1);
        start = i + 2;
    }
    Ok(())
}
