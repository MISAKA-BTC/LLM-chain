//! Reopen only the adjacent writes of the native budget operations.
//! A later payment replaces the reservation deadline before retirement.
//! The eventual release also removes the amount from the same bond.
use super::*;
use crate::palw_bond_budget_v1::{
    PALW_BUDGET_TABLE_BONDS_V1 as BONDS, PALW_BUDGET_TABLE_RELEASES_V1 as RELEASES, PalwBudgetBondRowV1 as Balance,
};

fn release(entry: Option<&Entry>, id: Hash64, due: u64, insert: bool) -> bool {
    let Some(Entry::BondBudgetRow { table: RELEASES, key, old, new }) = entry else { return false };
    let (empty, present) = if insert { (old, new) } else { (new, old) };
    empty.is_none() && present.as_ref().is_some_and(Vec::is_empty) && borsh::from_slice::<(u64, Hash64)>(key).ok() == Some((due, id))
}

pub(super) fn reserved(run: &[Entry], id: Hash64, held: Debt) -> bool {
    let [insert, Entry::BondBudgetRow { table: BONDS, key, old, new: Some(new) }, ..] = run else { return false };
    if !release(Some(insert), id, held.reuse_not_before, true) || borsh::from_slice::<Bond>(key).ok() != Some(held.bond) {
        return false;
    }
    let Ok(previous) = old.as_deref().map(borsh::from_slice::<Balance>).transpose() else { return false };
    let mut balance = previous.unwrap_or_default();
    let Some(next) = balance.window.checked_add(held.reserved) else { return false };
    balance.window = next;
    balance.latest_release_daa = u64::MAX;
    borsh::from_slice::<Balance>(new).ok() == Some(balance)
}

pub(super) fn paid(prefix: &[Entry], id: Hash64, held: Debt, window: u64) -> bool {
    let Some(first) = held.accepted_daa.checked_add(window) else { return false };
    if first >= held.reuse_not_before {
        // Two different selected blocks may share a DAA. The writer
        // performs no extension in that case.
        return first == held.reuse_not_before;
    }
    // put_bond elides no-op updates, including a latest release already
    // at u64::MAX. If present the update must change only that clock.
    let prefix = match prefix {
        [rest @ .., Entry::BondBudgetRow { table: BONDS, key, old: Some(old), new: Some(new) }] => {
            let Ok(mut b) = borsh::from_slice::<Balance>(old) else { return false };
            if borsh::from_slice::<Bond>(key).ok() != Some(held.bond) || b.latest_release_daa >= held.reuse_not_before {
                return false;
            }
            b.latest_release_daa = held.reuse_not_before;
            if borsh::from_slice::<Balance>(new).ok() != Some(b) {
                return false;
            }
            rest
        }
        _ => prefix,
    };
    let [.., remove, Entry::BondBudgetRow { table: CLAIMS, key, old: Some(old), new: Some(new) }, insert] = prefix else {
        return false;
    };
    key.as_slice() == id.as_byte_slice()
        && release(Some(remove), id, first, false)
        && borsh::from_slice::<Debt>(old).ok() == Some(Debt { reuse_not_before: first, ..held })
        && borsh::from_slice::<Debt>(new).ok() == Some(held)
        && release(Some(insert), id, held.reuse_not_before, true)
}

pub(super) fn expired(prefix: &[Entry], id: Hash64, held: Debt) -> bool {
    let [.., remove, Entry::BondBudgetRow { table: BONDS, key, old: Some(old), new }] = prefix else { return false };
    if !release(Some(remove), id, held.reuse_not_before, false) || borsh::from_slice::<Bond>(key).ok() != Some(held.bond) {
        return false;
    }
    let Ok(mut balance) = borsh::from_slice::<Balance>(old) else { return false };
    let Some(left) = balance.window.checked_sub(held.reserved) else { return false };
    balance.window = left;
    if left.is_zero() && balance.open_claims == 0 && balance.liability_hold_until == 0 {
        new.is_none()
    } else {
        new.as_deref().is_some_and(|bytes| borsh::from_slice::<Balance>(bytes).ok() == Some(balance))
    }
}
