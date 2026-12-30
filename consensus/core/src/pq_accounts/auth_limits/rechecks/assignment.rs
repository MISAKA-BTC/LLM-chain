//! A transaction's Case replay and a scheduled replay both read the
//! original P row. Project its shape without performing any authentication.
//! Scheduled work belongs to the accepting block, once per due operation.
use super::{Block, Declaration, Scheme, invalid};
use crate::{
    palw_positive_certification_v2::{
        CheckedPositiveProjection, check_positive_certification_result_links_v2, checked_positive_projection_v2,
        positive_certification_row_bytes_v2, positive_subject_key_v2,
    },
    palw_positive_rows_v2::PositiveRowsV2,
    palw_state_v2::PalwChainStateV2,
};
use misaka_palw_positive_contract::{
    identity::Digest,
    messages::ClaimStatus,
    native::{NativeRowKey, certification_subject},
    rows::{CaseRow, NativeRowBody, ResultRow},
};
use std::io;

const BUNDLE: u64 = 2; // miner and funding consent
// Creation and ensure_current in certification_session, then another
// ensure_current in its consumer's check_session.
const SESSION: u64 = 3 * BUNDLE;
// Scheduled replay shares the selected miner and payer signatures. Add the three roles and Full
// Open and BindResult in both journals. Additional Case records are
// charged separately. Both readers compare the signed bytes with the
// bundle already authenticated in that walk. Full inputs remain distinct.
const REPLAY: u64 = 3 + (1 + 2) + SESSION;
const DECISION_BASE: u64 = 5 * BUNDLE + REPLAY;
const RELEASE_BASE: u64 = 3 * BUNDLE + REPLAY;

fn absent() -> io::Error {
    io::Error::other("selected Assignment certification history missing")
}

fn row(state: &PalwChainStateV2, key: NativeRowKey) -> io::Result<NativeRowBody> {
    Ok(PositiveRowsV2::new(state).read(key).map_err(|_| absent())?.ok_or_else(absent)?.body)
}

fn projection(state: &PalwChainStateV2, subject: Digest) -> io::Result<CheckedPositiveProjection> {
    let raw = positive_certification_row_bytes_v2(state, subject).map_err(|_| absent())?.ok_or_else(absent)?;
    checked_positive_projection_v2(&positive_subject_key_v2(subject), raw, None).map_err(|_| absent())
}

#[derive(Default)]
struct Rechecks {
    votes: u64,
    worker_receipts: u64,
    attempts: u64,
    frames: u64,
    rounds: u64,
}

impl Rechecks {
    fn selected(state: &PalwChainStateV2, case: &CaseRow, result: &ResultRow, p: &CheckedPositiveProjection) -> io::Result<Self> {
        check_positive_certification_result_links_v2(&p.fixed.header, result, case).map_err(|_| absent())?;
        let NativeRowBody::AssignmentFunding(funding) = row(state, NativeRowKey::AssignmentFunding(p.fixed.header.assignment))? else {
            return Err(absent());
        };
        // check_replayed_worker_receipt_v2 reopens all votes for the
        // failed return or the actual worker debit, independently of
        // any new decision or attestation in this operation.
        let worker_receipts =
            u64::from(funding.worker.refunded != 0 || funding.surplus.refunded != 0) + u64::from(funding.worker.paid != 0);
        let mut frames = 0;
        if let Some(witness) = case.positive_witness {
            let NativeRowBody::Coverage(coverage) = row(state, NativeRowKey::Coverage(witness))? else {
                return Err(absent());
            };
            if coverage.case != case.case || coverage.result != case.result || coverage.witness != witness {
                return Err(absent());
            }
            frames = coverage.signatures;
        }
        Ok(Self {
            votes: u64::from(p.tally.physical_votes),
            worker_receipts,
            attempts: u64::from(case.usage.witness_attempts),
            frames,
            rounds: case.usage.rounds,
        })
    }

    // These selected counters cover both panel checks and the role for
    // each witness, then frame, retained witness and role per packet.
    // Only fresh source requests advance rounds. Coalesced requests,
    // other witnesses' frames, rotated roles and larger original inputs
    // are not inferred from these counters. A saturated quote can reject
    // before looking up any of those variable-size archived records.
    fn history(&self) -> io::Result<u64> {
        self.attempts
            .checked_add(self.frames)
            .and_then(|n| n.checked_mul(3))
            .and_then(|n| n.checked_add(self.rounds.checked_mul(2)?))
            .and_then(|n| n.checked_add(self.votes.checked_mul(self.worker_receipts)?))
            .ok_or_else(invalid)
    }

    fn current(&self, kind: u8, passed: bool) -> io::Result<u64> {
        let history = self.history()?;
        match kind {
            1 | 3..=6 => Ok(history),
            // The literal packet signature was charged by native_static.
            2 => history.checked_add(2).ok_or_else(invalid), // retained witness + matching role
            // check_session before insertion sees n votes, the next one
            // sees n+1. The current statement itself is in native_static.
            7 => self
                .votes
                .checked_mul(2)
                .and_then(|n| n.checked_add(2 * SESSION + BUNDLE + 1))
                .and_then(|n| n.checked_add(history))
                .ok_or_else(invalid),
            // A successful or failed worker decision checks every vote.
            // Only PositivePassed creates the session. Qualification and
            // selected application each perform a fresh replay.
            12 => history
                .checked_add(self.votes)
                .and_then(|n| n.checked_add(if passed { SESSION } else { 0 }))
                .and_then(|n| n.checked_mul(2))
                .ok_or_else(invalid),
            _ => Err(invalid()),
        }
    }

    fn scheduled(&self, release: bool, sequence: u64) -> io::Result<u64> {
        let history = self.history()?;
        let base = if release { RELEASE_BASE } else { DECISION_BASE };
        sequence
            .checked_sub(1)
            .and_then(|n| n.checked_add(base))
            .and_then(|n| n.checked_add(history))
            .and_then(|n| n.checked_add(self.votes))
            .ok_or_else(invalid)
    }
}

// draw_due_positive_cases_v2 and advance_due_positive_cases_v2
// independently require their selected queues to fit the original
// live-case cap. Check before projecting even the first retained row.
fn check_due_limit<T>(mut subjects: impl Iterator<Item = T>, live: usize) -> io::Result<()> {
    if subjects.nth(live).is_some() {
        return Err(invalid());
    }
    Ok(())
}

fn reserve_probe(block: &mut Block, reads: u64) -> io::Result<()> {
    let checks = reads.checked_mul(BUNDLE).ok_or_else(invalid)?;
    block.reserve(Scheme::MlDsa87.cost().times(checks)?, Declaration::default())?.finish().map(drop)
}

impl Block {
    /// Extra selected checks only. The caller adds literal signatures,
    /// archive pins and Full inputs. This is never a replay permit.
    pub fn assignment_case_rechecks_v2(state: &PalwChainStateV2, case: &CaseRow, result: &ResultRow, kind: u8) -> io::Result<u64> {
        let p = projection(state, certification_subject(&result.result))?;
        Rechecks::selected(state, case, result, &p)?.current(kind, case.status == ClaimStatus::PositivePassed)
    }

    /// Worker decisions also run when the *literal* journal is walked.
    /// The caller prices all requests and attempts from their carriers,
    /// including coalesced requests absent from the aggregate counters.
    pub fn assignment_worker_rechecks_v2(state: &PalwChainStateV2, case: &CaseRow, result: &ResultRow) -> io::Result<u64> {
        let p = projection(state, certification_subject(&result.result))?;
        let selected = Rechecks::selected(state, case, result, &p)?;
        selected.votes.checked_mul(selected.worker_receipts).ok_or_else(invalid)
    }

    pub fn reserve_assignment_maturities_v2(&mut self, state: &PalwChainStateV2, daa: u64, live: usize) -> io::Result<()> {
        let Some(route) = state.kernel_route_state_v1() else { return Ok(()) };
        check_due_limit(route.undrawn_positive_certification_subjects_v2(daa), live)?;
        check_due_limit(route.ready_positive_certification_subjects_v2(daa), live)?;
        let mut trial = self.clone();
        for (release, subject) in route
            .ready_positive_certification_subjects_v2(daa)
            .map(|s| (false, s))
            .chain(route.releasable_positive_certification_subjects_v2(daa).take(live).map(|s| (true, s)))
        {
            let p = projection(state, Digest(subject.as_bytes()))?;
            let NativeRowBody::Case(case) = row(state, NativeRowKey::Case(p.fixed.header.case))? else {
                return Err(absent());
            };
            if case.result != p.fixed.header.result {
                return Err(absent());
            }
            if daa >= case.maturity_daa {
                let NativeRowBody::Result(r) = row(state, NativeRowKey::Result(case.result))? else { return Err(absent()) };
                let NativeRowBody::JournalHead(head) = row(state, NativeRowKey::JournalHead(case.case))? else { return Err(absent()) };
                if head.case != case.case || head.history.origin != case.last_event {
                    return Err(absent());
                }
                let checks = Rechecks::selected(state, &case, &r, &p)?.scheduled(release, head.sequence)?;
                trial.reserve(Scheme::MlDsa87.cost().times(checks)?, Declaration::default())?.finish()?;
                // Even the smallest replay exceeds today's limits. A
                // future table change cannot turn a lower bound into a permit.
                return Err(invalid());
            }
            // No replay below maturity. Readiness runs before the fold
            // and in advance_due_positive_cases. Release probes parent and
            // current separately, without the preload.
            reserve_probe(&mut trial, 2)?;
        }
        *self = trial;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pq_accounts::auth_limits::TX_MAX;

    #[test]
    fn selected_draw_and_decision_limits_stop_before_projection() {
        assert!(check_due_limit(0..0, 0).is_ok());
        assert!(check_due_limit(0..1, 0).is_err());
        for queue in [0..3, 4..7] {
            assert!(check_due_limit(queue, 3).is_ok());
        }
        let mut inspected = 0;
        assert!(check_due_limit((0..).inspect(|_| inspected += 1), 3).is_err());
        assert_eq!(inspected, 4);
    }

    #[test]
    fn physical_votes_follow_each_session_and_each_retained_worker_decision() {
        let mut c = Rechecks { votes: 2, attempts: 1, frames: 2, rounds: 3, ..Default::default() };
        assert_eq!(c.history().unwrap(), 15);
        assert_eq!(c.current(2, false).unwrap(), 17);
        assert_eq!(c.current(7, true).unwrap(), 15 + 14 + 2 + 3);
        assert_eq!(c.current(12, false).unwrap(), 2 * (15 + 2));
        assert_eq!(c.current(12, true).unwrap(), 2 * (15 + 2 + 6));
        c.worker_receipts = 1;
        assert_eq!(c.current(6, false).unwrap(), 17);
        assert_eq!(c.current(7, true).unwrap(), 17 + 14 + 2 + 3);
        assert_eq!(c.scheduled(false, 7).unwrap(), 22 + 6 + 17 + 2);
        c.votes = u64::MAX;
        assert!(c.current(7, true).is_err());
        c.votes = 0;
        assert_eq!(c.current(7, true).unwrap(), 15 + 14 + 1);
        assert!(c.scheduled(false, 0).is_err());
        assert!(c.scheduled(true, u64::MAX).is_err());
        c.rounds = u64::MAX;
        assert!(c.history().is_err());
    }

    #[test]
    fn scheduled_case_probes_share_block_space_and_mature_replay_exceeds_one_operation() {
        let ml = Scheme::MlDsa87.cost();
        let mut block = Block::default();
        for n in [1, 2, 2] {
            reserve_probe(&mut block, n).unwrap();
        }
        assert_eq!(block.used(), ml.times(10).unwrap());
        assert!(reserve_probe(&mut block, u64::MAX).is_err());
        let decision = Rechecks::default().scheduled(false, 1).unwrap();
        let release = Rechecks { votes: 1, ..Default::default() }.scheduled(true, 2).unwrap();
        assert_eq!((decision, release), (22, 20));
        for n in [decision, release] {
            let usage = ml.times(n).unwrap();
            assert!(!usage.fits(TX_MAX));
            assert!(block.reserve(usage, Declaration::default()).is_err());
            assert_eq!(block.used(), ml.times(10).unwrap());
        }
    }
}
