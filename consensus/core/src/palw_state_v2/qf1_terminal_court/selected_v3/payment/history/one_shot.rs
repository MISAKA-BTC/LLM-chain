//! A pre-fence conviction can leave an intact one-shot award even if
//! reveal and vesting happen much later. The permanent tranche cursor
//! cannot reconstruct its payment. Follow the original offence key.
use super::*;
use crate::palw_vesting_v1::{
    PalwVestingLegKindV1 as Kind, PalwVestingNoteV1 as Note, PalwVestingSourceV1 as Source, palw_reporter_payout_key_v1 as queue,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    // A missing queue at the tip is a request for evidence, not a receipt.
    NeedDrain,
    Queued(Option<Hash64>),
    Moving,
    Vested,
    BeforeIssue,
}

pub(super) struct Right {
    offence: Hash64,
    credit: Payout,
    decision: Observed,
    winner: Option<Bond>,
    award_daa: Option<u64>,
    paid_daa: Option<u64>,
    stage: Stage,
}

impl Right {
    pub(super) fn complete(&self) -> bool {
        self.stage == Stage::BeforeIssue
    }
}

impl Trace {
    pub(super) fn register_single(&mut self, tip: &State, item: &Collection, decision: Observed) -> io::Result<()> {
        let offence = item.offence;
        let key = queue(&offence);
        let credit = Payout { payload: item.beneficiary.ok_or_else(invalid)?, amount: item.awarded };
        let stage = match (tip.reporter_reward(&offence), tip.pending_payout(&key)) {
            (Some(v), None) if *v == credit => Stage::Vested,
            (None, Some(v)) if *v == credit => Stage::Queued(None),
            (None, None) => Stage::NeedDrain,
            _ => return Err(invalid()),
        };
        let binding = tip.qf1_reporter_income(offence).map(|(row, _)| row);
        let right = Right {
            offence,
            credit,
            decision,
            stage,
            winner: binding.and_then(|r| r.recipient),
            award_daa: binding.and_then(|r| r.awarded_daa),
            paid_daa: binding.and_then(|r| r.paid_daa),
        };
        self.expect_issue(decision)?;
        add(&mut self.singles, key, right)
    }

    pub(super) fn rewind_singles(
        &mut self,
        point: &Point,
        entries: &[Entry],
        payout: Option<(Hash64, Option<u32>)>,
        params: &Params,
    ) -> io::Result<()> {
        // The caller verified the complete parent drain against the
        // actual coinbase. Compact drains have no individual output index.
        for (i, entry) in entries.iter().enumerate().rev() {
            match entry {
                Entry::Payout { key, old, new } => {
                    let Some(Held(r, _)) = self.singles.get_mut(key) else { continue };
                    r.stage = match (r.stage, old, new) {
                        (Stage::NeedDrain, Some(v), None)
                            if *v == r.credit
                                && payout.is_some_and(|(tx, _)| tx != Hash64::default())
                                && r.paid_daa.is_none_or(|at| at == point.daa_score) =>
                        {
                            Stage::Queued(Some(point.block))
                        }
                        (Stage::Moving, None, Some(v)) if *v == r.credit => Stage::Vested,
                        _ => return Err(invalid()),
                    };
                }
                Entry::ReporterReward { key, old, new } => {
                    let id = queue(key);
                    let Some(Held(r, _)) = self.singles.get_mut(&id) else { continue };
                    if r.offence != *key || point.daa_score < r.decision.daa {
                        return Err(invalid());
                    }
                    match (r.stage, old, new, entries.get(i + 1)) {
                        (
                            Stage::Queued(drain),
                            Some(v),
                            None,
                            Some(Entry::VestingNote(Note::Moved { source: Source::Reporter { offence_id }, legs })),
                        ) => {
                            // The writer posts the queue, removes the reward and
                            // journals its sole leg consecutively. A drain in
                            // that block could only have paid a parent row.
                            let [leg] = legs.as_slice() else { return Err(invalid()) };
                            if *key != *offence_id
                                || *v != r.credit
                                || drain == Some(point.block)
                                || leg.kind != Kind::Reporter
                                || leg.payee_bond.is_some()
                                || leg.payload != v.payload
                                || leg.amount != v.amount
                                || leg.queue_key != Some(id)
                                || !matches!(i.checked_sub(1).and_then(|n| entries.get(n)), Some(Entry::Payout { key, .. }) if *key == id)
                            {
                                return Err(invalid());
                            }
                            r.stage = Stage::Moving;
                        }
                        (
                            Stage::Vested,
                            None,
                            Some(v),
                            Some(Entry::VestingNote(Note::ReporterAwarded { offence_id, reporter, payload, sompi })),
                        ) => {
                            if *key != *offence_id
                                || *v != r.credit
                                || *payload != v.payload
                                || *sompi != v.amount
                                || r.winner.is_some_and(|bond| bond != *reporter)
                                || r.award_daa.is_some_and(|at| at != point.daa_score)
                                || params.reporter_income_active_at(r.decision.daa)
                            {
                                return Err(invalid());
                            }
                            r.stage = Stage::BeforeIssue;
                            let decision = r.decision;
                            self.issued(decision)?;
                        }
                        _ => return Err(invalid()),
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
    use crate::{
        palw_bond_budget_v1::{PalwBondBudgetMirrorV1, PalwBondBudgetPolicyV1},
        palw_vesting_v1::PalwVestingLegV1,
        tx::TransactionOutpoint,
    };

    #[test]
    fn pre_fence_recovery_follows_its_own_vesting_and_physical_drain_even_after_expiry() {
        let h = Hash64::from_u64_word;
        let p = |n| Point { block: h(n), daa_score: 12, blue_score: n, subsidy: 0 };
        let decision = Observed { block: h(2), daa: 9, ms: 2000 };
        let award = Payout { amount: 40, payload: h(22) };
        let offence = h(6);
        let key = queue(&offence);
        let item = Collection {
            offence,
            owner: h(3),
            funding: Bond(TransactionOutpoint::new(h(4), 0)),
            lot: 1,
            sequence: 0,
            cap: 100,
            debit: 100,
            initial_burn: 60,
            reserved: 0,
            awarded: 40,
            beneficiary: Some(award.payload),
            terminal_burn: 0,
        };
        let settings = |from| {
            Params::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0)
                .unwrap()
                .with_bond_budget(Some(PalwBondBudgetMirrorV1 {
                    from_daa: 9,
                    policy: PalwBondBudgetPolicyV1::unapproved_probe_v1(),
                    allocation: None,
                }))
                .with_reporter_income_from(Some(from))
        };
        let params = settings(10);
        let award_rows = [
            Entry::ReporterReward { key: offence, old: None, new: Some(award) },
            Entry::VestingNote(Note::ReporterAwarded {
                offence_id: offence,
                reporter: Bond(TransactionOutpoint::new(h(7), 0)),
                payload: award.payload,
                sompi: award.amount,
            }),
        ];
        let moved = [
            Entry::Payout { key, old: None, new: Some(award) },
            Entry::ReporterReward { key: offence, old: Some(award), new: None },
            Entry::VestingNote(Note::Moved {
                source: Source::Reporter { offence_id: offence },
                legs: vec![PalwVestingLegV1 {
                    kind: Kind::Reporter,
                    payee_bond: None,
                    payload: award.payload,
                    amount: award.amount,
                    queue_key: Some(key),
                }],
            }),
        ];
        let drain = [Entry::Payout { key, old: Some(award), new: None }];
        let paid = Some((h(8), Some(2)));
        let start = |tip: &State| {
            let mut trace = Trace::default();
            trace.register_single(tip, &item, decision).unwrap();
            trace
        };
        let tip = State::genesis();
        let mut trace = start(&tip);
        assert!(trace.tracks_drain(key, award.payload));
        assert!(!trace.tracks_drain(h(99), award.payload));
        assert!(trace.finish().is_err());
        assert!(start(&tip).rewind(&tip, &p(4), &drain, None, &params).is_err());
        assert!(start(&tip).rewind(&tip, &p(3), &moved, None, &params).is_err());
        let mut wrong = drain.clone();
        wrong[0] = Entry::Payout { key, old: Some(Payout { payload: h(23), ..award }), new: None };
        assert!(start(&tip).rewind(&tip, &p(4), &wrong, paid, &params).is_err());
        let together = [moved.as_slice(), drain.as_slice()].concat();
        assert!(start(&tip).rewind(&tip, &p(4), &together, paid, &params).is_err());
        trace.rewind(&tip, &p(4), &drain, paid, &params).unwrap();
        assert!(trace.finish().is_err());
        let issued = [award_rows.as_slice(), moved.as_slice()].concat();
        trace.rewind(&tip, &p(3), &issued, None, &params).unwrap();
        trace.rewind(&tip, &Point { daa_score: 9, ..p(2) }, &[], None, &params).unwrap();
        assert_eq!(trace.finish().unwrap(), None);
        assert!(trace.rewind(&tip, &p(2), &award_rows, None, &params).is_err());

        let mut queued = tip.clone();
        queued.pending_payouts.insert(key, award);
        let mut trace = start(&queued);
        assert!(start(&queued).rewind(&queued, &p(4), &drain, paid, &params).is_err());
        trace.rewind(&queued, &p(3), &moved, None, &params).unwrap();
        trace.rewind(&queued, &Point { daa_score: 9, ..p(2) }, &award_rows, None, &params).unwrap();
        assert_eq!(trace.finish().unwrap(), None);
        let mut held = tip;
        held.reporter_rewards.insert(offence, award);
        let edge = Point { daa_score: 9, ..p(2) };
        assert!(start(&held).rewind(&held, &edge, &award_rows, None, &settings(9)).is_err());
        let mut trace = start(&held);
        trace.rewind(&held, &edge, &award_rows, None, &params).unwrap();
        assert_eq!(trace.finish().unwrap(), None);
    }
}
