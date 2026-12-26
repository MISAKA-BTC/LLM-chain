//! RFC-0014 §9. A selected parent authenticates elapsed time and Ready.
//! Only the virtual child supplies the scores for independent Lease and Job admission.
use kaspa_consensus_core::{Hash64, api::ConsensusApi};
use std::io;

#[derive(Clone, Copy)]
pub(super) struct IntakeClock {
    tip: Hash64,
    child: Option<Child>,
}

#[derive(Clone, Copy)]
struct Child {
    scores: (u64, u64),
    generation: u64,
}

impl Child {
    const fn follows(self, blue: u64, daa: u64) -> bool {
        self.scores.0 > blue && self.scores.1 >= daa
    }

    fn read(native: &dyn ConsensusApi, tip: Hash64) -> io::Result<Self> {
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let scores = native.palw_tb1_candidate_clock(tip)?;
        if native.palw_producer_read_generation_v1() != Some(generation) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(Self { scores, generation })
    }
}

const _: () = {
    let child = Child { scores: (110, 10), generation: 5 };
    assert!(child.follows(100, 10) && child.follows(109, 9));
    assert!(!child.follows(110, 10) && !child.follows(100, 11));
};

impl IntakeClock {
    pub(super) fn candidate_daa(self) -> Option<u64> {
        self.child.map(|child| child.scores.1)
    }

    #[cfg(test)]
    pub(super) fn legacy(tip: Hash64) -> Self {
        Self { tip, child: None }
    }

    pub(super) fn read(native: &dyn ConsensusApi, tip: Hash64, independent: bool) -> io::Result<Self> {
        let child = independent.then(|| Child::read(native, tip)).transpose()?;
        Ok(Self { tip, child })
    }

    pub(super) fn scores(self, block: Hash64, blue: u64, daa: u64) -> io::Result<(u64, u64)> {
        if self.tip != block || self.child.is_some_and(|child| !child.follows(blue, daa)) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(self.child.map_or((blue, daa), |child| child.scores))
    }

    // The virtual merge set may change even if the sink stays put.
    pub(super) fn recheck(self, native: &dyn ConsensusApi, quote_daa: Option<u64>) -> io::Result<()> {
        if let Some(expected) = self.child {
            let actual = Child::read(native, self.tip)?;
            if actual.generation != expected.generation {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Self::check(expected.scores, actual.scores, quote_daa)?;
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

    struct Ledger(Hash64, u64, u64, Option<u64>);

    impl ConsensusApi for Ledger {
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            self.3
        }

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
        let initial = Ledger(tip, 101, 51, Some(7));
        let at = IntakeClock::read(&initial, tip, true).unwrap();
        assert_eq!(at.scores(tip, 100, 51).unwrap(), (101, 51));
        at.recheck(&initial, Some(51)).unwrap();
        for changed in [
            Ledger(tip, 104, 51, Some(7)),
            Ledger(tip, 101, 53, Some(7)),
            Ledger(other, 101, 51, Some(7)),
            Ledger(tip, 101, 51, Some(8)),
            Ledger(tip, 101, 51, None),
        ] {
            assert_eq!(at.recheck(&changed, None).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
        assert!(IntakeClock::read(&initial, other, true).is_err());
        let old = IntakeClock::read(&initial, other, false).unwrap();
        assert_eq!(old.scores(other, 90, 49).unwrap(), (90, 49));
        old.recheck(&initial, None).unwrap();
    }

    #[test]
    fn merge_during_read_rejects_identical_scores_before_reservation() {
        use std::sync::atomic::{AtomicU64, Ordering};
        struct Moving(AtomicU64);
        impl ConsensusApi for Moving {
            fn palw_producer_read_generation_v1(&self) -> Option<u64> {
                Some(self.0.load(Ordering::Relaxed))
            }
            fn palw_tb1_candidate_clock(&self, _: Hash64) -> io::Result<(u64, u64)> {
                self.0.fetch_add(1, Ordering::Relaxed);
                Ok((101, 51))
            }
        }
        let api = Moving(AtomicU64::new(7));
        let tip = Hash64::from_u64_word(3);
        assert_eq!(IntakeClock::read(&api, tip, true).err().unwrap().kind(), io::ErrorKind::WouldBlock);
        IntakeClock::read(&api, tip, false).unwrap().recheck(&api, None).unwrap();
        assert_eq!(api.0.load(Ordering::Relaxed), 8);
    }

    #[test]
    fn first_child_after_ready_may_jump_blue_without_advancing_daa() {
        let tip = Hash64::from_u64_word(3);
        let at = IntakeClock { tip, child: Some(Child { scores: (107, 51), generation: 8 }) };
        assert_eq!(at.scores(tip, 100, 51).unwrap(), (107, 51));
        assert_eq!(at.scores(tip, 107, 51).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(at.scores(tip, 100, 52).is_err());
        assert!(at.scores(Hash64::from_u64_word(4), 100, 51).is_err());
        let legacy = IntakeClock::legacy(tip);
        assert_eq!(legacy.scores(tip, 100, 51).unwrap(), (100, 51));
    }

    #[test]
    fn same_tip_virtual_change_or_different_quote_requires_retry() {
        let pair = (101, 51);
        IntakeClock::check(pair, pair, Some(51)).unwrap();
        IntakeClock::check(pair, pair, None).unwrap();
        for (observed, quote) in [((102, 51), None), ((101, 52), None), (pair, Some(50))] {
            assert_eq!(IntakeClock::check(pair, observed, quote).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
    }
}
