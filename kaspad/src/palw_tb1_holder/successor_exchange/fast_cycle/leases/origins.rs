//! A certified handover can have two independently selected origins.
//! Only a wait opening an origin can be deferred. In particular, a
//! WouldBlock from inside the visitor, the journal or the post-read
//! checks must propagate before the other assignment is considered.
use super::*;
use kaspa_consensus_core::palw_state_v2::PalwChainStateV2;

pub(super) struct Origins {
    version: u16,
    pair: bool,
    wait: Option<io::Error>,
}

impl Origins {
    pub(super) fn select<T>(
        version: u16,
        request: certified::Request,
        targets: Vec<certified::Target>,
        mut inspect: impl FnMut(&mut Self, certified::Target) -> io::Result<Option<T>>,
    ) -> io::Result<Option<T>> {
        let pair = version == CycleLeaseV1::CERTIFIED_SUCCESSOR
            && !matches!(request, certified::Request::Reply { .. })
            && matches!(targets.as_slice(), [a, b] if a.0 == b.0 && a.1 != b.1 && a.2 != b.2
                && a.5.is_some() && b.5.is_some());
        let mut reads = Self { version, pair, wait: None };
        let candidate = certified::first_eligible(targets, |target| inspect(&mut reads, target))?;
        // None causes the caller to discard outstanding exchanges. Do not
        // report it while an independently selected origin remains unread.
        match (candidate, reads.wait) {
            (None, Some(error)) => Err(error),
            (result, _) => Ok(result),
        }
    }

    pub(super) fn read(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        source: Hash64,
        recheck: impl FnOnce() -> io::Result<()>,
        mut visit: impl FnMut(&PalwChainStateV2) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut entered = false;
        let result: io::Result<bool> = (|| {
            if CycleLeaseV1::resident_version(self.version) && !selected_ancestor(native, self.version, source, tip)? {
                return Ok(false);
            }
            native.palw_tb1_read_schedule_state(tip, source, &mut |state| {
                if entered {
                    return Err(bad("lease source callback repeated"));
                }
                entered = true;
                visit(state)
            })?;
            Ok(true)
        })();
        match result {
            Err(error) if self.pair && source != tip && !entered && error.kind() == io::ErrorKind::WouldBlock => {
                recheck()?;
                self.wait.get_or_insert(error);
                Ok(())
            }
            Err(error) => Err(error),
            Ok(false) => Ok(()),
            Ok(true) if entered => recheck(),
            Ok(true) => Err(io::ErrorKind::WouldBlock.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use certified::{Request, Target};
    use io::ErrorKind::{InvalidData, WouldBlock};

    const V4: u16 = CycleLeaseV1::CERTIFIED_SUCCESSOR;
    const POLL: Request = Request::Poll { fresh: true };

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn pair() -> Vec<Target> {
        vec![(5, h(1), h(11), 3, 0, Some(h(21))), (5, h(2), h(12), 2, 0, Some(h(22)))]
    }

    #[derive(Clone, Copy)]
    enum Step {
        AncestorWait,
        OpenWait,
        Read,
        AfterWait,
        Absent,
        Repeated,
        Corrupt,
    }

    impl ConsensusApi for Step {
        fn palw_gc2_checked_ancestor_v1(&self, _: Hash64, _: Hash64) -> io::Result<bool> {
            match self {
                Self::AncestorWait => Err(io::Error::new(WouldBlock, "ancestor")),
                _ => Ok(true),
            }
        }

        fn palw_tb1_read_schedule_state(
            &self,
            _: Hash64,
            _: Hash64,
            visit: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
        ) -> io::Result<()> {
            match self {
                Self::AncestorWait => panic!("ancestor wait must precede open"),
                Self::OpenWait => Err(io::Error::new(WouldBlock, "open")),
                Self::Absent => Ok(()),
                Self::Corrupt => Err(InvalidData.into()),
                Self::Read => visit(&PalwChainStateV2::genesis()),
                Self::AfterWait => {
                    visit(&PalwChainStateV2::genesis())?;
                    Err(WouldBlock.into())
                }
                Self::Repeated => {
                    let state = PalwChainStateV2::genesis();
                    visit(&state)?;
                    visit(&state)
                }
            }
        }
    }

    #[test]
    fn either_origin_can_wait_before_entry_without_using_the_other_seats_history() {
        for request in [POLL, Request::Collect] {
            for wait in [Step::AncestorWait, Step::OpenWait] {
                for reverse in [true, false] {
                    let mut targets = pair();
                    if reverse {
                        targets.reverse();
                    }
                    let first = targets[0].1;
                    let second = targets[1].1;
                    let mut checks = Vec::new();
                    let mut visits = Vec::new();
                    let selected = Origins::select(V4, request, targets, |reads, target| {
                        let source = target.1;
                        let mode = if source == first { wait } else { Step::Read };
                        let mut draft = None;
                        reads.read(
                            &mode,
                            h(99),
                            source,
                            || {
                                checks.push(source);
                                Ok(())
                            },
                            |_| {
                                visits.push(source);
                                draft = Some(source);
                                Ok(())
                            },
                        )?;
                        Ok(draft)
                    })
                    .unwrap();
                    assert_eq!(checks, [first, second]);
                    assert_eq!(visits, [second]);
                    assert_eq!(selected, Some(second));
                }
            }
        }
    }

    #[test]
    fn no_draft_preserves_first_wait_but_a_later_journal_error_wins() {
        for later in [None, Some(WouldBlock), Some(InvalidData)] {
            let err = Origins::select(V4, POLL, pair(), |reads, target| {
                let step = if target.1 == h(1) {
                    Step::AncestorWait
                } else {
                    match later {
                        None => return Ok(None),
                        Some(WouldBlock) => Step::OpenWait,
                        Some(_) => return Err(io::Error::new(InvalidData, "journal")),
                    }
                };
                reads.read(&step, h(99), target.1, || Ok(()), |_| panic!())?;
                Ok(None::<()>)
            })
            .unwrap_err();
            assert_eq!(err.to_string(), if later == Some(InvalidData) { "journal" } else { "ancestor" });
        }
    }

    #[test]
    fn visitor_post_read_and_view_failures_do_not_fall_through() {
        for step in [Step::Read, Step::AfterWait, Step::Corrupt, Step::Repeated, Step::Absent, Step::OpenWait] {
            let result = Origins::select(V4, POLL, pair(), |reads, target| {
                assert_eq!(target.1, h(1));
                reads.read(
                    &step,
                    h(99),
                    target.1,
                    || {
                        assert!(matches!(step, Step::OpenWait));
                        Err(io::Error::new(WouldBlock, "changed view"))
                    },
                    |_| {
                        if matches!(step, Step::Read) {
                            return Err(WouldBlock.into());
                        }
                        Ok(())
                    },
                )?;
                Ok(None::<()>)
            });
            let err = result.unwrap_err();
            if matches!(step, Step::OpenWait) {
                assert_eq!(err.to_string(), "changed view");
            }
            let expected = if matches!(step, Step::Corrupt | Step::Repeated) { InvalidData } else { WouldBlock };
            assert_eq!(err.kind(), expected);
        }
    }

    #[test]
    fn single_directed_legacy_and_tip_reads_never_defer() {
        for (version, request, count, tip) in [
            (V4, POLL, 1, h(99)),
            (V4, Request::Reply { assignment: h(11), fresh: false }, 2, h(99)),
            (CycleLeaseV1::RESIDENT, POLL, 2, h(99)),
            (V4, POLL, 2, h(1)),
        ] {
            let mut targets = pair();
            targets.truncate(count);
            let result = Origins::select(version, request, targets, |reads, target| {
                assert_eq!(target.1, h(1));
                reads.read(&Step::OpenWait, tip, target.1, || panic!(), |_| panic!())?;
                Ok(None::<()>)
            });
            assert_eq!(result.unwrap_err().to_string(), "open");
        }
    }
}
