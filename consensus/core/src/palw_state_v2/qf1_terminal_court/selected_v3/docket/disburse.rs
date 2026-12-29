//! Bridge from each held GC2CRT03 deposit to the existing native payout
//! queue. The journal retains the gross history. A row on the queue is a
//! debt until the normal parent coinbase drain produces its output.
use super::*;
use crate::palw_state_v2::palw_panel_payout_key_v1;

type Accounts = BTreeMap<Hash64, ServiceBalance>;

/// The signed source is the stable key across slot reuse. Never pay the
/// historical prefix in Release.delivery again. An assessed storage share
/// remains reserved until its own service outcome is authenticated.
fn visit<E>(
    before: &Accounts,
    after: &Accounts,
    invalid: impl Fn() -> E,
    mut credit: impl FnMut(Hash64, u64) -> Result<(), E>,
) -> Result<(), E> {
    if before.keys().any(|k| !after.contains_key(k)) {
        return Err(invalid());
    }
    for (source, current) in after {
        let mut initial = 0;
        if let Some(previous) = before.get(source) {
            if previous.total().ok() != Some(previous.opening) {
                return Err(invalid());
            }
            if previous.refund.is_some() {
                if previous != current {
                    return Err(invalid());
                }
                continue;
            }
            if previous.opening != current.opening
                || previous.occupation_burn != current.occupation_burn
                || !current.delivery.starts_with(&previous.delivery)
                || previous.judgment.is_some()
                || !previous.storage.is_empty()
            {
                return Err(invalid());
            }
            initial = previous.delivery.len();
        }
        if current.refund.is_none() && (current.judgment.is_some() || !current.storage.is_empty())
            || current.refund.is_some() && current.held != 0
            || current.total().ok() != Some(current.opening)
        {
            return Err(invalid());
        }
        for &(_, payee, amount) in &current.delivery[initial..] {
            if amount == 0 || payee == Hash64::default() {
                return Err(invalid());
            }
            credit(payee, amount)?;
        }
        for (payee, amount) in [current.judgment, current.refund].into_iter().flatten() {
            if payee == Hash64::default() {
                return Err(invalid());
            }
            if amount != 0 {
                credit(payee, amount)?;
            }
        }
    }
    Ok(())
}

pub(super) fn enqueue(builder: &mut TransitionBuilder<'_>, before: &Accounts, after: &Accounts) -> Result<(), Error> {
    let bad = || Error::DeltaMismatch("GC2 service payout differs from dedicated deposit");
    visit(before, after, bad, |payee, amount| {
        let key = palw_panel_payout_key_v1(&payee);
        if builder.state.pending_payout(&key).is_some_and(|p| p.payload != payee) {
            return Err(bad());
        }
        builder.add_panel_payout(payee, amount)
    })
}

/// The credit run immediately precedes its docket. The last entry of
/// another case is its own docket, so no adjacent authority can borrow it.
pub(super) fn preceding(entries: &[Entry]) -> &[Entry] {
    let first = entries
        .iter()
        .rposition(|e| {
            !matches!(e,
                Entry::Payout{key,new:Some(p),..} if *key==palw_panel_payout_key_v1(&p.payload)
            )
        })
        .map_or(0, |i| i + 1);
    &entries[first..]
}

/// Reserve the worst encoded payout delta (both old and new amounts)
/// before the dedicated deposit can be removed. Pending cases still need
/// room for a judgment and refund even if all expire on the same edge.
pub(super) fn reserve(before: &Accounts, after: &Accounts, outstanding: usize) -> io::Result<u64> {
    // headroom::growth covers active cases. After slot release, the
    // separately held positive storage shares still need room for their
    // eventual credits, including shares from retired generations.
    let mut count = after.values().try_fold(outstanding, |n, balance| {
        let reserved = balance.storage.values().filter(|&&amount| amount != 0).count();
        n.checked_add(reserved).ok_or_else(invalid)
    })?;
    visit(before, after, invalid, |_, _| {
        count = count.checked_add(1).ok_or_else(invalid)?;
        Ok(())
    })?;
    let pay = crate::palw_state_v2::PalwPayoutV2 { payload: Hash64::default(), amount: u64::MAX };
    let frame = Entry::Payout { key: Hash64::default(), old: Some(pay), new: Some(pay) };
    let width = borsh::object_length(&frame)?;
    count.checked_mul(width).and_then(|n| u64::try_from(n).ok()).ok_or_else(invalid)
}

/// In both directions verify the same forward run. Repeated destinations
/// still have distinct additions; map CAS checks their successive balances.
pub(super) fn replay(before: &Accounts, after: &Accounts, rows: &[Entry]) -> io::Result<()> {
    let mut run = rows.iter();
    visit(before, after, invalid, |payee, amount| {
        let Some(Entry::Payout { key, old, new: Some(p) }) = run.next() else {
            return Err(invalid());
        };
        if *key != palw_panel_payout_key_v1(&payee)
            || p.payload != payee
            || old.is_some_and(|p| p.payload != payee)
            || old.map_or(0, |p| p.amount).checked_add(amount) != Some(p.amount)
        {
            return Err(invalid());
        }
        Ok(())
    })?;
    if run.next().is_some() {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_state_v2::PalwPayoutV2;
    fn row(to: Hash64, before: u64, amount: u64) -> Entry {
        let pay = |amount| PalwPayoutV2 { payload: to, amount };
        Entry::Payout { key: palw_panel_payout_key_v1(&to), old: (before != 0).then(|| pay(before)), new: Some(pay(before + amount)) }
    }
    #[test]
    fn release_credits_only_new_parts_and_return_and_keeps_unverified_storage() {
        let id = Hash64::from_u64_word;
        let source = id(1);
        let to = id(2);
        let accepted = Position { block: id(3), group: 1, order: 2, ms: 4 };
        let old =
            ServiceBalance { opening: 41, held: 30, occupation_burn: 6, delivery: vec![(accepted, to, 5)], ..Default::default() };
        let before = Accounts::from([(source, old.clone())]);
        replay(&Accounts::new(), &before, &[row(to, 0, 5)]).unwrap();
        let mut closed = old.clone();
        closed.held = 0;
        closed.delivery.push((Position { order: 3, ..accepted }, to, 7));
        closed.storage.insert(id(8), 6);
        closed.refund = Some((to, 17));
        let after = Accounts::from([(source, closed)]);
        let a = row(to, 5, 7);
        let b = row(to, 12, 17);
        let rows = [a.clone(), b.clone()];
        replay(&before, &after, preceding(&rows)).unwrap();
        assert_eq!(reserve(&before, &after, 0).unwrap(), reserve(&after, &after, 2).unwrap());
        replay(&after, &after, &[]).unwrap();
        assert!(replay(&after, &after, std::slice::from_ref(&b)).is_err());
        assert!(replay(&before, &after, &[b.clone(), a.clone()]).is_err());
        assert!(replay(&before, &after, &[row(to, 5, 24)]).is_err());
        assert!(replay(&before, &after, &[a.clone(), row(id(9), 0, 17)]).is_err());
        assert!(replay(&before, &after, &[a, b, row(id(8), 0, 6)]).is_err());
        assert!(replay(&after, &before, &[]).is_err());
    }

    #[test]
    fn released_generations_still_reserve_each_unsettled_storage_credit() {
        let id = Hash64::from_u64_word;
        let balance = ServiceBalance {
            opening: 19,
            occupation_burn: 2,
            storage: BTreeMap::from([(id(80), 3), (id(81), 0), (id(82), 5)]),
            refund: Some((id(90), 9)),
            ..Default::default()
        };
        let generations = Accounts::from([(id(1), balance.clone()), (id(2), balance)]);
        let empty = Accounts::new();
        let width = reserve(&empty, &empty, 1).unwrap();
        // Two immediate refunds; two positive held shares per generation.
        assert_eq!(reserve(&empty, &generations, 0).unwrap(), 6 * width);
        assert_eq!(reserve(&generations, &generations, 1).unwrap(), 5 * width);
        assert!(reserve(&generations, &generations, usize::MAX).is_err());
        replay(&generations, &generations, &[]).unwrap();
        assert!(replay(&generations, &generations, &[row(id(80), 0, 3)]).is_err());
    }

    #[test]
    fn selected_service_credits_merge_once_then_drain_and_restore_with_the_parent() {
        use crate::palw_state_v2::{
            PalwStateCarriageV2, PalwStateParamsV2, PalwTransitionExtrasV1, apply_delta_v2, apply_palw_transition_v2, revert_delta_v2,
        };
        let h = Hash64::from_u64_word;
        let params = PalwStateParamsV2::new(100, 1, 1, 1, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1::default();
        let mut b = TransitionBuilder::new(&State::genesis(), &params, false, false, false, false, &extras);
        let payee = h(73);
        let key = palw_panel_payout_key_v1(&payee);
        let accepted = Position { block: h(20), group: 0, order: 5, ms: 300 };
        let first =
            ServiceBalance { opening: 32, occupation_burn: 5, held: 22, delivery: vec![(accepted, payee, 5)], ..Default::default() };
        let before = Accounts::from([(h(40), first.clone())]);
        let mut closed = first;
        closed.held = 0;
        closed.judgment = Some((payee, 5));
        closed.storage.insert(h(81), 5);
        closed.refund = Some((payee, 12));
        let after = Accounts::from([(h(40), closed)]);
        enqueue(&mut b, &Accounts::new(), &before).unwrap();
        let start = b.entries.len();
        enqueue(&mut b, &before, &after).unwrap();
        replay(&before, &after, &b.entries[start..]).unwrap();
        let end = b.entries.len();
        enqueue(&mut b, &after, &after).unwrap();
        assert_eq!(end, b.entries.len());
        assert_eq!(b.state.pending_payout(&key), Some(&PalwPayoutV2 { payload: payee, amount: 22 }));
        assert_eq!(b.state.pending_payouts_iter().count(), 1);
        let parent = PalwStateCarriageV2::from_state(&b.state).into_state(&params, Some(b.state.state_root())).unwrap();
        let point = Point { block: h(2), daa_score: 1, blue_score: 1, subsidy: 0 };
        let (paid, delta) = apply_palw_transition_v2(&parent, &params, &point, &[], None).unwrap();
        assert!(paid.pending_payout(&key).is_none());
        assert_eq!(apply_delta_v2(&parent, &delta, &params).unwrap(), paid);
        assert_eq!(revert_delta_v2(&paid, &delta, &params).unwrap(), parent);
    }

    #[test]
    fn service_credit_requires_the_original_prefix_and_preserves_the_occupation_burn() {
        let id = Hash64::from_u64_word;
        let to = id(1);
        let at = Position { block: id(3), group: 0, order: 2, ms: 4 };
        let account = ServiceBalance { opening: 25, held: 10, occupation_burn: 5, delivery: vec![(at, to, 10)], ..Default::default() };
        let before = Accounts::from([(id(4), account.clone())]);
        let mut end = account;
        end.held = 0;
        end.judgment = Some((id(9), 10));
        end.refund = Some((to, 0));
        let mut after = Accounts::from([(id(4), end)]);
        replay(&before, &after, &[row(id(9), 0, 10)]).unwrap();
        assert!(replay(&before, &after, &[row(id(9), 0, 15)]).is_err());
        let mut short = before.clone();
        short.get_mut(&id(4)).unwrap().held -= 1;
        assert!(replay(&short, &after, &[row(id(9), 0, 10)]).is_err());
        after.get_mut(&id(4)).unwrap().delivery[0].0.order += 1;
        assert!(replay(&before, &after, &[row(id(9), 0, 10)]).is_err());
    }
}
