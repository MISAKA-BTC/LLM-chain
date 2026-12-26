//! RFC-0014 §9. A selected parent authenticates elapsed time and Ready.
//! Only the virtual child supplies the scores for independent Job admission.
use kaspa_consensus_core::{Hash64, api::ConsensusApi};
use std::io;

#[derive(Clone, Copy)]
pub(super) struct JobClock {
    tip: Hash64,
    child: Option<(u64, u64)>,
}

impl JobClock {
    pub(super) fn read(native: &dyn ConsensusApi, tip: Hash64, isolated_review: bool) -> io::Result<Self> {
        let child = isolated_review.then(|| native.palw_tb1_candidate_clock(tip)).transpose()?;
        Ok(Self { tip, child })
    }

    pub(super) fn scores(self, block: Hash64, blue: u64, daa: u64) -> io::Result<(u64, u64)> {
        if self.tip != block || self.child.is_some_and(|(b, d)| b <= blue || d < daa) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(self.child.unwrap_or((blue, daa)))
    }

    // The virtual merge set may change even if the sink stays put.
    pub(super) fn recheck(self, native: &dyn ConsensusApi, quote_daa: Option<u64>) -> io::Result<()> {
        if let Some(expected) = self.child {
            Self::check(expected, native.palw_tb1_candidate_clock(self.tip)?, quote_daa)?;
        }
        Ok(())
    }

    fn check(expected: (u64, u64), observed: (u64, u64), quote_daa: Option<u64>) -> io::Result<()> {
        if expected != observed || quote_daa.is_some_and(|daa| daa != expected.1) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Ledger(Hash64, u64, u64);

    impl ConsensusApi for Ledger {
        fn palw_tb1_candidate_clock(&self, tip: Hash64) -> io::Result<(u64, u64)> {
            if tip != self.0 {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok((self.1, self.2))
        }
    }

    #[test]
    fn unavailable_or_replaced_child_never_falls_back_to_parent() {
        let tip = Hash64::from_u64_word(1);
        let other = Hash64::from_u64_word(2);
        let initial = Ledger(tip, 101, 51);
        let at = JobClock::read(&initial, tip, true).unwrap();
        assert_eq!(at.scores(tip, 100, 51).unwrap(), (101, 51));
        at.recheck(&initial, Some(51)).unwrap();
        for changed in [Ledger(tip, 104, 51), Ledger(tip, 101, 53), Ledger(other, 101, 51)] {
            assert_eq!(at.recheck(&changed, None).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
        assert!(JobClock::read(&initial, other, true).is_err());
        let old = JobClock::read(&initial, other, false).unwrap();
        assert_eq!(old.scores(other, 90, 49).unwrap(), (90, 49));
        old.recheck(&initial, None).unwrap();
    }

    #[test]
    fn first_child_after_ready_may_jump_blue_without_advancing_daa() {
        let tip = Hash64::from_u64_word(3);
        let at = JobClock { tip, child: Some((107, 51)) };
        assert_eq!(at.scores(tip, 100, 51).unwrap(), (107, 51));
        assert_eq!(at.scores(tip, 107, 51).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(at.scores(tip, 100, 52).is_err());
        assert!(at.scores(Hash64::from_u64_word(4), 100, 51).is_err());
        let legacy = JobClock { tip, child: None };
        assert_eq!(legacy.scores(tip, 100, 51).unwrap(), (100, 51));
    }

    #[test]
    fn same_tip_virtual_change_or_different_quote_requires_retry() {
        let pair = (101, 51);
        JobClock::check(pair, pair, Some(51)).unwrap();
        JobClock::check(pair, pair, None).unwrap();
        for (observed, quote) in [((102, 51), None), ((101, 52), None), (pair, Some(50))] {
            assert_eq!(JobClock::check(pair, observed, quote).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
    }
}
