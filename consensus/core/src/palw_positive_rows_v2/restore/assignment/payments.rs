//! Reconstruct the actual op12 spends of A and all J, including retired J.
//! The C journal supplies its own validated debits to the same cursor walk.
//! No new rights or persisted indexes.
use super::*;
use crate::palw_positive_rows_v2::restore::funding_relay::retained_rotation;
use AssignmentSettlementFundingV2 as Owner;
use AssignmentSettlementLegV2 as Leg;
use misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2;

#[derive(Clone, Copy)]
struct Line {
    owner: Owner,
    at: AcceptedOrigin,
    input: NativeOutpoint,
    leg: Leg,
    amount: u64,
}

// Settlement and Assignment are disjoint row kinds. No settlement uses
// the nonce index. Charge at most one compact line per physical row.
const _: () = assert!(
    std::mem::size_of::<Line>() <= crate::palw_native_resource_v1::positive_rows::POSITIVE_ROW_ASSIGNMENT_NONCE_INDEX_BYTES_V1
);

pub(super) struct Ledger(Vec<Line>);

fn point(p: NativeOutpoint) -> ([u8; 64], u32) {
    (p.transaction.0, p.index)
}

impl Ledger {
    pub(super) fn reserve(reader: &mut Reader<'_>, prefix: &[u8]) -> Result<Self, PositiveRowErrorV2> {
        let count = reader
            .aux
            .range((KERNEL_AUX_TABLE, prefix.to_vec())..)
            .take_while(|((table, key), _)| *table == KERNEL_AUX_TABLE && key.starts_with(prefix))
            .count();
        add(&mut reader.report.reference_reads, u64::try_from(count).map_err(|_| ContractError::Budget)?)?;
        let mut rows = Vec::new();
        rows.try_reserve_exact(count).map_err(|_| ContractError::Budget)?;
        Ok(Self(rows))
    }

    pub(super) fn push(&mut self, s: &AssignmentSettlementRow) {
        self.0.push(Line { owner: s.funding, at: s.origin, input: s.debit, leg: s.leg, amount: s.amount });
    }

    fn order(&mut self, frames: u64) -> Result<(), PositiveRowErrorV2> {
        let rows = &mut self.0;
        // FundingCarriers checks once IDs across A/J and paid C receipts.
        rows.sort_unstable_by_key(|l| point(l.input));
        if rows.windows(2).any(|w| w[0].input == w[1].input && w[0].at != w[1].at) {
            return inconsistent();
        }
        // validate_assignment_settlement_row requires an exact journal
        // position for every line. One event per distinct carrier plus
        // equal cardinality proves the reverse direction, including the
        // absence of unbacked frames in the middle of the journal.
        rows.sort_unstable_by_key(|l| l.at.carrier_transaction.0);
        let mut events = 0;
        for group in rows.chunk_by(|a, b| a.at.carrier_transaction == b.at.carrier_transaction) {
            let first = group[0];
            if group.iter().any(|l| l.at != first.at || l.owner != first.owner || l.input != first.input || l.amount == 0) {
                return inconsistent();
            }
            add(&mut events, 1)?;
        }
        if events != frames {
            return inconsistent();
        }
        rows.sort_unstable_by_key(|l| {
            let bond = match l.owner {
                Owner::Poster => None,
                Owner::Prover(p) => Some(point(p)),
            };
            (bond, l.at.accepted_blue_score, l.at.accepted_tx_ordinal, l.at.event_ordinal)
        });
        Ok(())
    }

    pub(super) fn reconcile(
        mut self,
        reader: &mut Reader<'_>,
        poster: &AssignmentFundingRow,
        frames: u64,
        paid_joins: u64,
    ) -> Result<(), PositiveRowErrorV2> {
        self.order(frames)?;
        let mut poster_totals = Totals::default();
        let mut joined = 0;
        for lines in self.0.chunk_by(|a, b| a.owner == b.owner) {
            match lines[0].owner {
                Owner::Poster => {
                    let account = Account {
                        funded: poster.funding_origin,
                        original: poster.original_outpoint,
                        initial: poster.initial_locked,
                        current: poster.current_outpoint,
                        remaining: poster.remaining()?,
                        last: poster.last_settlement.map(|m| m.origin),
                    };
                    poster_totals = account.check(lines, |output, previous, event, left| {
                        retained_rotation(reader, poster.assignment, output, previous, event, left, RelayFundingPurposeV2::PosterA)
                    })?;
                }
                Owner::Prover(prover) => {
                    check_join(reader, poster.assignment, prover, lines)?;
                    add(&mut joined, 1)?;
                }
            }
        }
        if joined != paid_joins {
            return inconsistent();
        }
        match (poster_totals.last_input, poster.last_settlement) {
            (Some((input, before)), Some(_)) => reader.check_last_poster_relay(poster, input, before)?,
            (None, None)
                if poster.current_outpoint == Some(poster.original_outpoint) && poster.remaining()? == poster.initial_locked => {}
            _ => return inconsistent(),
        }
        poster_totals.check_legs(&[poster.worker, poster.fee, poster.capital, poster.surplus], poster.worker.paid, poster.fee.paid)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Account {
    pub funded: AcceptedOrigin,
    pub original: NativeOutpoint,
    pub initial: u64,
    pub current: Option<NativeOutpoint>,
    pub remaining: u64,
    pub last: Option<AcceptedOrigin>,
}

#[derive(Default)]
pub(super) struct Totals {
    worker: u64,
    pub service: u64,
    returned: u64,
    burned: u64,
    last_input: Option<(NativeOutpoint, u64)>,
}

impl Totals {
    fn check_legs(&self, legs: &[BalanceLeg], worker: u64, fee: u64) -> Result<(), PositiveRowErrorV2> {
        let sum = |get: fn(&BalanceLeg) -> u64| legs.iter().try_fold(0u64, |n, l| n.checked_add(get(l)).ok_or(ContractError::Budget));
        if self.worker != worker
            || self.service != fee
            || sum(|l| l.paid)? != worker.checked_add(fee).ok_or(ContractError::Budget)?
            || self.returned != sum(|l| l.refunded)?
            || self.burned != sum(|l| l.burned)?
        {
            return inconsistent();
        }
        Ok(())
    }
}

impl Account {
    fn check(
        self,
        lines: &[Line],
        observe: impl FnMut(NativeOutpoint, (NativeOutpoint, AcceptedOrigin), AcceptedOrigin, u64) -> Result<bool, PositiveRowErrorV2>,
    ) -> Result<Totals, PositiveRowErrorV2> {
        if lines.is_empty() || lines.iter().any(|l| l.leg == Leg::WorkerPayment && l.owner != Owner::Poster) {
            return inconsistent();
        }
        self.replay(lines, |l| l.at, |l| (l.input, l.leg, l.amount), observe)
    }

    // Callers validate one-use identities and sort by accepted order.
    // A single op12 may pay several units but consumes only input zero.
    pub(super) fn replay<T>(
        self,
        lines: &[T],
        event: impl Fn(&T) -> AcceptedOrigin,
        debit: impl Fn(&T) -> (NativeOutpoint, Leg, u64),
        mut observe: impl FnMut(NativeOutpoint, (NativeOutpoint, AcceptedOrigin), AcceptedOrigin, u64) -> Result<bool, PositiveRowErrorV2>,
    ) -> Result<Totals, PositiveRowErrorV2> {
        let mut last = None;
        let mut cursor = Some(self.original);
        let mut remaining = self.initial;
        let mut totals = Totals::default();
        // Older packages can retire independently. Once a bound R2 is
        // observed, the last live continuation still needs its own bound
        // R2. A pending package and an older paid cursor cannot replace it.
        let mut last_bound = None;
        for group in lines.chunk_by(|a, b| event(a) == event(b)) {
            let at = event(&group[0]);
            let input = cursor.ok_or(PositiveRowErrorV2::InconsistentLinks)?;
            let previous = last.unwrap_or(self.funded);
            if at.event_ordinal != 0 || !relay_origin_precedes_v2(previous, at) || at.carrier_transaction == self.original.transaction
            {
                return inconsistent();
            }
            totals.last_input = Some((input, remaining));
            let mut direct = 0u32;
            let mut refund = false;
            for line in group {
                let (spent, leg, amount) = debit(line);
                if spent != input || amount == 0 {
                    return inconsistent();
                }
                remaining = remaining.checked_sub(amount).ok_or(ContractError::Budget)?;
                match leg {
                    Leg::WorkerPayment | Leg::ServiceFee => {
                        add(if leg == Leg::ServiceFee { &mut totals.service } else { &mut totals.worker }, amount)?;
                        direct = direct.checked_add(1).ok_or(ContractError::Budget)?;
                    }
                    Leg::Refund | Leg::CapitalReturn => {
                        add(&mut totals.returned, amount)?;
                        refund = true;
                    }
                    Leg::Burn => add(&mut totals.burned, amount)?,
                }
            }
            let index = direct.checked_add(u32::from(refund)).ok_or(ContractError::Budget)?;
            cursor = (remaining != 0).then_some(NativeOutpoint { transaction: at.carrier_transaction, index });
            if let Some(output) = cursor
                && observe(output, (input, previous), at, remaining)?
            {
                last_bound = Some(output);
            }
            last = Some(at);
        }
        if let (Some(live), Some(bound)) = (cursor, last_bound)
            && live != bound
        {
            return inconsistent();
        }
        if last != self.last || cursor != self.current || remaining != self.remaining {
            return inconsistent();
        }
        Ok(totals)
    }
}

#[inline(never)]
fn check_join(
    reader: &mut Reader<'_>,
    assignment: AssignmentId,
    prover: NativeOutpoint,
    lines: &[Line],
) -> Result<(), PositiveRowErrorV2> {
    let NativeRowBody::AssignmentProverFunding(row) = reader.required(NativeRowKey::AssignmentProverFunding { assignment, prover })?
    else {
        return Err(PositiveRowErrorV2::WrongRowKind);
    };
    let account = Account {
        funded: row.funding_origin,
        original: row.original_outpoint,
        initial: row.initial_locked,
        current: row.current_outpoint,
        remaining: row.remaining()?,
        last: row.last_settlement.map(|m| m.origin),
    };
    let totals = account.check(lines, |_, _, _, _| Ok(false))?;
    totals.check_legs(&[row.fee, row.capital, row.surplus], 0, row.fee.paid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_rows_v2::tests::origin;

    fn at(n: u8) -> AcceptedOrigin {
        AcceptedOrigin { carrier_transaction: NativeHash64([n; 64]), accepted_tx_ordinal: n.into(), event_ordinal: 0, ..origin() }
    }
    fn coin(n: u8, index: u32) -> NativeOutpoint {
        NativeOutpoint { transaction: at(n).carrier_transaction, index }
    }
    fn line(n: u8, input: NativeOutpoint, leg: Leg, amount: u64) -> Line {
        Line { owner: Owner::Poster, at: at(n), input, leg, amount }
    }
    fn history() -> (Account, Vec<Line>) {
        // Original 50. A service and two returns leave 38 at position 2.
        // A burn leaves 35 at position 0. Two subsequent fees leave 22.
        let account =
            Account { funded: at(1), original: coin(1, 3), initial: 50, current: Some(coin(8, 1)), remaining: 22, last: Some(at(8)) };
        let rows = vec![
            line(8, coin(7, 1), Leg::ServiceFee, 5),
            line(4, coin(1, 3), Leg::CapitalReturn, 4),
            line(5, coin(4, 2), Leg::Burn, 3),
            line(4, coin(1, 3), Leg::ServiceFee, 4),
            line(7, coin(5, 0), Leg::ServiceFee, 8),
            line(4, coin(1, 3), Leg::Refund, 4),
        ];
        (account, rows)
    }
    fn run(account: Account, rows: Vec<Line>, frames: u64) -> Result<Totals, PositiveRowErrorV2> {
        let mut ledger = Ledger(rows);
        ledger.order(frames)?;
        account.check(&ledger.0, |_, _, _, _| Ok(false))
    }

    #[test]
    fn restore_last_debit_requires_the_previous_coin_and_one_combined_refund_output() {
        let a =
            Account { funded: at(1), original: coin(1, 0), initial: 175, current: Some(coin(4, 1)), remaining: 50, last: Some(at(4)) };
        let first = line(4, a.original, Leg::Refund, 100);
        let second = line(4, a.original, Leg::Refund, 25);
        let check = |account, other| run(account, vec![first, other], 1);
        assert_eq!(check(a, second).unwrap().last_input, Some((a.original, 175)));
        assert!(check(Account { current: Some(coin(4, 2)), ..a }, second).is_err());
        assert!(check(Account { remaining: 49, ..a }, second).is_err());
        assert!(check(a, Line { input: coin(1, 1), ..second }).is_err());
        let closed = Account { last: Some(at(6)), remaining: 0, current: None, ..a };
        let close = |input| run(closed, vec![first, second, line(6, input, Leg::Refund, 50)], 2);
        assert_eq!(close(coin(4, 1)).unwrap().last_input, Some((coin(4, 1), 50)));
        assert!(close(a.original).is_err());
    }

    #[test]
    fn restore_rejects_a_second_event_even_when_all_debits_and_the_final_cursor_match() {
        let (account, mut rows) = history();
        rows[2].at.event_ordinal = 1;
        assert!(run(account, rows, 4).is_err());
    }

    #[test]
    fn retained_middle_rotation_requires_the_live_package_after_initial_custody_retires() {
        let (account, rows) = history();
        let mut ledger = Ledger(rows);
        ledger.order(4).unwrap();
        let replay = |a: Account, retained: &[NativeOutpoint]| a.check(&ledger.0, |point, _, _, _| Ok(retained.contains(&point)));
        let middle = coin(5, 0);
        let live = coin(8, 1);
        // With no retained R, these rows alone cannot distinguish the old
        // cooperative profile. The original Open remains authoritative.
        replay(account, &[]).unwrap();
        replay(account, &[live]).unwrap();
        replay(account, &[middle, live]).unwrap();
        assert!(replay(account, &[middle]).is_err());
        assert!(replay(account, &[middle, coin(8, 0)]).is_err());
        // A spend to zero has no new cursor requiring custody.
        let closed = Account { initial: 28, remaining: 0, current: None, ..account };
        replay(closed, &[middle]).unwrap();
    }

    #[test]
    fn poster_restore_replays_every_change_position_and_preserves_the_order_of_a_replacement_branch() {
        let (account, rows) = history();
        let mut ledger = Ledger(rows.clone());
        ledger.order(4).unwrap();
        let mut balances = vec![];
        let totals = account
            .check(&ledger.0, |out, prior, event, remaining| {
                balances.push((out, prior, event, remaining));
                Ok(true)
            })
            .unwrap();
        assert_eq!((totals.service, totals.returned, totals.burned), (17, 8, 3));
        assert_eq!(
            balances,
            vec![
                (coin(4, 2), (coin(1, 3), at(1)), at(4), 38),
                (coin(5, 0), (coin(4, 2), at(4)), at(5), 35),
                (coin(7, 1), (coin(5, 0), at(5)), at(7), 27),
                (coin(8, 1), (coin(7, 1), at(7)), at(8), 22),
            ]
        );
        for (i, bad) in [(2, coin(4, 1)), (2, coin(4, 3)), (4, coin(5, 1)), (0, coin(7, 0))] {
            let mut changed = rows.clone();
            changed[i].input = bad;
            assert!(run(account, changed, 4).is_err());
        }
        let mut fork = rows;
        fork[2].at = at(6);
        assert!(run(account, fork.clone(), 4).is_err());
        fork[4].input = coin(6, 0);
        run(account, fork, 4).unwrap();
    }

    #[test]
    fn settlement_census_rejects_a_phantom_frame_or_mixed_funding() {
        let (account, rows) = history();
        for frames in [0, 3, 5, u64::MAX] {
            assert!(run(account, rows.clone(), frames).is_err());
        }
        assert!(Ledger(vec![]).order(1).is_err());
        let mut bad = rows.clone();
        bad[1].owner = Owner::Prover(coin(20, 1));
        assert!(Ledger(bad).order(4).is_err());
        let mut bad = rows.clone();
        bad[0].input = rows[2].input;
        bad[0].owner = Owner::Prover(coin(20, 1));
        assert!(Ledger(bad).order(4).is_err());
        let mut bad = rows.clone();
        bad[1].at.accepting_block = NativeHash64([99; 64]);
        assert!(Ledger(bad).order(4).is_err());
        let mut bad = rows;
        bad[2].at.accepting_block = NativeHash64([99; 64]);
        assert!(run(account, bad, 4).is_err());
    }

    #[test]
    fn retired_join_keeps_its_own_chain_even_with_interleaved_equal_value_spends() {
        let (account, mut rows) = history();
        let owner = Owner::Prover(coin(30, 2));
        let join = Account { funded: at(2), original: coin(2, 0), initial: 13, current: None, remaining: 0, last: Some(at(9)) };
        let first = Line { owner, ..line(3, join.original, Leg::ServiceFee, 8) };
        let last = Line { owner, ..line(9, coin(3, 1), Leg::CapitalReturn, 5) };
        rows.extend([last, first]);
        let mut ledger = Ledger(rows);
        ledger.order(6).unwrap();
        let (a, j) = ledger.0.split_at(6);
        assert!(a.iter().all(|l| l.owner == Owner::Poster));
        assert!(j.iter().all(|l| l.owner == owner));
        account.check(a, |_, _, _, _| Ok(false)).unwrap();
        join.check(j, |_, _, _, _| Ok(false)).unwrap();
        let rejected = |f, l| run(join, vec![f, l], 2).is_err();
        assert!(rejected(first, Line { input: coin(4, 2), ..last }));
        assert!(rejected(Line { leg: Leg::WorkerPayment, ..first }, last));
        assert!(rejected(Line { amount: 13, ..first }, last));
        assert!(rejected(Line { amount: 9, ..first }, last));
        assert!(rejected(Line { amount: 7, ..first }, last));
    }
}
