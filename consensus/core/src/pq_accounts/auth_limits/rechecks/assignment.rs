//! Scheduled Case work belongs to the accepting block. No current
//! transaction pays for it. Look up only the selected fixed fields here:
//! ready_positive_certification_case_v2 would itself authenticate a bundle.
use super::{Block, Declaration, Scheme, invalid};
use crate::{
    palw_positive_certification_v2::{checked_positive_projection_v2, positive_certification_row_bytes_v2, positive_subject_key_v2},
    palw_positive_rows_v2::PositiveRowsV2,
    palw_state_v2::PalwChainStateV2,
};
use misaka_palw_positive_contract::{identity::Digest, native::NativeRowKey, rows::NativeRowBody};
use std::io;

const BUNDLE: u64 = 2; // miner and funding consent
// Both paths rebuild three Open roles, payer, miner (PreparedCheck
// and ContractCourt), and read Full Open + Result in two journals.
// certification_session reads a bundle and calls ensure_current. The
// session consumer independently calls ensure_current again.
const REPLAY: u64 = 3 + 1 + 2 + (1 + 2) + 3 * BUNDLE;
// Preload readiness, pin, process_history, decide_replayed and readiness
// inside decide. Omit any further events or votes from this lower bound.
const DECISION_FLOOR: u64 = 5 * BUNDLE + REPLAY;
// Parent + current bundles, archive pin, at least one prefix pin for
// Finish, one liable vote and at least one additional Full event.
const RELEASE_FLOOR: u64 = 4 * BUNDLE + REPLAY + 1 + 1;

fn reserve_probe(block: &mut Block, reads: u64) -> io::Result<()> {
    let checks = reads.checked_mul(BUNDLE).ok_or_else(invalid)?;
    block.reserve(Scheme::MlDsa87.cost().times(checks)?, Declaration::default())?.finish().map(drop)
}

impl Block {
    pub fn reserve_assignment_maturities_v2(&mut self, state: &PalwChainStateV2, daa: u64, live: usize) -> io::Result<()> {
        let Some(route) = state.kernel_route_state_v1() else { return Ok(()) };
        let absent = || io::Error::other("selected Assignment certification history missing");
        let mut trial = self.clone();
        for (release, subject) in route
            .ready_positive_certification_subjects_v2(daa)
            .map(|s| (false, s))
            .chain(route.releasable_positive_certification_subjects_v2(daa).take(live).map(|s| (true, s)))
        {
            let subject = Digest(subject.as_bytes());
            let bytes = positive_certification_row_bytes_v2(state, subject).map_err(|_| absent())?.ok_or_else(absent)?;
            let fixed = checked_positive_projection_v2(&positive_subject_key_v2(subject), bytes, None).map_err(|_| absent())?.fixed;
            let Some(NativeRowBody::Case(case)) =
                PositiveRowsV2::new(state).read(NativeRowKey::Case(fixed.header.case)).map_err(|_| absent())?.map(|r| r.body)
            else {
                return Err(absent());
            };
            if case.result != fixed.header.result {
                return Err(absent());
            }
            if daa >= case.maturity_daa {
                // A full replay cannot fit even without the remaining
                // controls, later events or variable votes. Never admit it
                // based on this floor after a future schedule change.
                let floor = if release { RELEASE_FLOOR } else { DECISION_FLOOR };
                trial.reserve(Scheme::MlDsa87.cost().times(floor)?, Declaration::default())?.finish()?;
                return Err(invalid());
            }
            // No replay below maturity. Readiness runs before the fold
            // and in advance_due_positive_cases. Release probes parent and
            // current separately, without the preload.
            reserve_probe(&mut trial, if release || live != 0 { 2 } else { 1 })?;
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
    fn scheduled_case_probes_share_block_space_and_mature_replay_exceeds_one_operation() {
        let ml = Scheme::MlDsa87.cost();
        let mut block = Block::default();
        for n in [1, 2, 2] {
            reserve_probe(&mut block, n).unwrap();
        }
        assert_eq!(block.used(), ml.times(10).unwrap());
        assert!(reserve_probe(&mut block, u64::MAX).is_err());
        assert_eq!((DECISION_FLOOR, RELEASE_FLOOR), (25, 25));
        for n in [DECISION_FLOOR, RELEASE_FLOOR] {
            let usage = ml.times(n).unwrap();
            assert!(!usage.fits(TX_MAX));
            assert!(block.reserve(usage, Declaration::default()).is_err());
            assert_eq!(block.used(), ml.times(10).unwrap());
        }
    }
}
