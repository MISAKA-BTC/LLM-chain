//! Follow the original disclosure window, including a forfeited finder
//! reserve with no payout. Same-block priority awards never open one.
use super::*;
use crate::{
    palw_state_v2::{PalwPendingRewardV1 as Pending, bmr1::qf1::RecoveryReceipt},
    palw_vesting_v1::PalwVestingNoteV1 as Note,
};

#[derive(Clone, Copy)]
enum Stage {
    Closed,
    Winner(Hash64, Bond),
    Open(Pending),
    Before,
}

pub(super) struct Reserve {
    receipt: RecoveryReceipt,
    decision: Observed,
    stage: Stage,
}

impl Reserve {
    pub(super) fn complete(&self) -> bool {
        matches!(self.stage, Stage::Before)
    }

    fn rewind(&mut self, point: &Point, old: Option<Pending>, new: Option<Pending>, width: u64) -> io::Result<Option<u64>> {
        let r = &self.receipt;
        let end = self.decision.daa.checked_add(width).ok_or_else(invalid)?;
        if point.daa_score < self.decision.daa || (point.block == self.decision.block && point.daa_score != self.decision.daa) {
            return Err(invalid());
        }
        match (self.stage, old, new) {
            (state @ (Stage::Closed | Stage::Winner(..)), Some(p), None) => {
                let winner = match state {
                    Stage::Winner(block, bond) if block == point.block => Some(bond),
                    Stage::Closed if r.finder_output.is_none() => None,
                    _ => return Err(invalid()),
                };
                if point.block == r.decision
                    || p.best.map(|best| best.reporter) != winner
                    || point.daa_score <= end
                    || p.reveal_until != end
                    || p.amount != r.finder_reserve
                    || p.evidence_id != r.evidence
                    || p.best.map(|winner| winner.payload) != r.finder_output
                {
                    return Err(invalid());
                }
                self.stage = Stage::Open(p);
                Ok(Some(end))
            }
            (Stage::Open(expected), previous, Some(next)) if next == expected && next.reveal_until == end => {
                recovery::distribution::check_pending(r, point, previous, next)?;
                self.stage = previous.map_or(Stage::Before, Stage::Open);
                Ok(None)
            }
            _ => Err(invalid()),
        }
    }
}

impl Trace {
    pub(super) fn include_reserve(&mut self, state: &State, item: &Collection, decision: Observed) -> io::Result<()> {
        let receipt = state.qf1_bmr1_recovery(item.offence).ok_or_else(invalid)?;
        if receipt.decision != decision.block || receipt.remaining_reserve() != Some(item.reserved) {
            return Err(invalid());
        }
        let stage = match state.reward_pending(&item.offence).copied() {
            Some(p) if item.reserved != 0 && state.last_point().is_some_and(|tip| tip.daa_score <= p.reveal_until) => Stage::Open(p),
            None if item.reserved == 0 => Stage::Closed,
            _ => return Err(invalid()),
        };
        add(&mut self.reserves, item.offence, Reserve { receipt, decision, stage })
    }

    pub(super) fn rewind_reserves(&mut self, point: &Point, entries: &[Entry], width: u64) -> io::Result<()> {
        // The previous selected block can be exactly at the deadline.
        // Checking only the later sweep would allow an overdue interval.
        if self.reveal_end.take().is_some_and(|end| point.daa_score > end) {
            return Err(invalid());
        }
        for entry in entries.iter().rev() {
            match entry {
                Entry::RewardPending { key, old, new } => {
                    let Some(Held(r, _)) = self.reserves.get_mut(key) else { continue };
                    if let Some(end) = r.rewind(point, *old, *new, width)? {
                        self.reveal_end = Some(self.reveal_end.map_or(end, |earlier| earlier.min(end)));
                    }
                }
                Entry::VestingNote(Note::ReporterAwarded { offence_id, payload, sompi, reporter }) => {
                    let Some(Held(r, _)) = self.reserves.get_mut(offence_id) else { continue };
                    // The distribution check also verifies the actual
                    // sweep and winning bond for a later award.
                    if !matches!(r.stage, Stage::Closed) || r.receipt.finder_output != Some(*payload) || *sompi != r.receipt.awarded {
                        return Err(invalid());
                    }
                    if point.block == r.decision.block {
                        if point.daa_score != r.decision.daa {
                            return Err(invalid());
                        }
                        r.stage = Stage::Before;
                    } else {
                        r.stage = Stage::Winner(point.block, *reporter);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{palw_state_v2::PalwRewardWinnerV1 as Winner, tx::TransactionOutpoint};

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn at(n: u64, daa_score: u64) -> Point {
        Point { block: h(n), daa_score, blue_score: n, subsidy: 0 }
    }

    fn original() -> Pending {
        Pending { amount: 4, reveal_until: 16, evidence_id: h(21), best: None }
    }

    fn trace(stage: Stage, paid: bool) -> Trace {
        let mut trace = Trace::default();
        let terminal = matches!(stage, Stage::Closed);
        let receipt = RecoveryReceipt {
            claim: h(40),
            decision: h(10),
            case: h(2),
            evidence_case: h(2),
            evidence: h(21),
            funding: Bond(TransactionOutpoint::new(h(30), 0)),
            lot: 1,
            opening_sequence: 0,
            cap: 10,
            principal_debit: 10,
            finder_reserve: 4,
            initial_burn: 6,
            filing_daa: 9,
            finder_output: paid.then_some(h(51)),
            awarded: if paid { 4 } else { 0 },
            terminal_burn: if terminal && !paid { 4 } else { 0 },
        };
        let decision = Observed { block: h(10), daa: 10, ms: 800 };
        add(&mut trace.reserves, h(22), Reserve { receipt, decision, stage }).unwrap();
        trace
    }

    fn change(old: Option<Pending>, new: Option<Pending>) -> Entry {
        Entry::RewardPending { key: h(22), old, new }
    }

    #[test]
    fn forfeited_reserve_requires_original_opening_and_first_overdue_sweep_even_without_a_cash_award() {
        let p = original();
        let close = |row| change(Some(row), None);
        let open = change(None, Some(p));
        let mut t = trace(Stage::Closed, false);
        t.rewind_reserves(&at(14, 100), &[close(p)], 6).unwrap();
        t.rewind_reserves(&at(13, 16), &[], 6).unwrap();
        assert!(t.finish().is_err());
        t.rewind_reserves(&at(10, 10), &[open.clone()], 6).unwrap();
        assert_eq!(t.finish().unwrap(), None);
        assert!(t.rewind_reserves(&at(10, 10), &[open.clone()], 6).is_err());
        let mut pending = trace(Stage::Open(p), false);
        pending.rewind_reserves(&at(10, 10), &[open], 6).unwrap();
        pending.finish().unwrap();
        for wrong in [Pending { reveal_until: 15, ..p }, Pending { amount: 3, ..p }, Pending { evidence_id: h(79), ..p }] {
            assert!(trace(Stage::Closed, false).rewind_reserves(&at(14, 100), &[close(wrong)], 6).is_err());
        }
        let mut late = trace(Stage::Closed, false);
        late.rewind_reserves(&at(14, 100), &[close(p)], 6).unwrap();
        assert!(late.rewind_reserves(&at(13, 17), &[], 6).is_err());
        assert!(trace(Stage::Closed, false).rewind_reserves(&at(14, 16), &[close(p)], 6).is_err());
    }

    #[test]
    fn finder_improvements_keep_the_original_precommit_order_and_winner_through_the_sweep() {
        let p = original();
        let w = Winner { committed_daa: 7, commitment: h(80), reporter: Bond(TransactionOutpoint::new(h(50), 0)), payload: h(51) };
        let best = Pending { best: Some(w), ..p };
        let first = Pending { best: Some(Winner { committed_daa: 8, ..w }), ..p };
        let grant =
            Entry::VestingNote(Note::ReporterAwarded { offence_id: h(22), reporter: w.reporter, payload: w.payload, sompi: 4 });
        let mut direct = trace(Stage::Closed, true);
        direct.rewind_reserves(&at(10, 10), &[grant.clone()], 6).unwrap();
        direct.finish().unwrap();
        let mut t = trace(Stage::Closed, true);
        t.rewind_reserves(&at(14, 20), &[change(Some(best), None), grant], 6).unwrap();
        t.rewind_reserves(&at(11, 16), &[change(Some(p), Some(first)), change(Some(first), Some(best))], 6).unwrap();
        t.rewind_reserves(&at(10, 10), &[change(None, Some(p))], 6).unwrap();
        t.finish().unwrap();
        for next in [first, Pending { best: Some(Winner { committed_daa: 9, ..w }), ..p }] {
            let mut changed = trace(Stage::Open(next), false);
            assert!(changed.rewind_reserves(&at(11, 16), &[change(Some(best), Some(next))], 6).is_err());
        }
        let mut dropped = trace(Stage::Open(p), false);
        assert!(dropped.rewind_reserves(&at(11, 16), &[change(Some(best), Some(p))], 6).is_err());
    }
}
