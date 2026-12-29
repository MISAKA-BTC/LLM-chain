//! Synchronous PALW fold only. UTXO trials and EVM declarations were
//! reserved before the walk. The fold can independently revisit a retained
//! registration even on a quiet block, with no new transaction to charge.
//! The guard never spans an await or worker dispatch. A replay or candidate
//! retry starts with its own copy of the same ordered source reservations.
use super::{Block, Declaration, Scheme, TX_MAX, Usage, invalid};
use std::{cell::RefCell, io};

mod assignment;
pub(crate) mod minimal;

struct Budget {
    block: Block,
    operation: Option<Usage>,
    review: Option<minimal::Reservation>,
    exceeded: bool,
}
thread_local! {
    static FOLD: RefCell<Option<Budget>>=const {RefCell::new(None)};
}

struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        FOLD.with(|state| {
            state.take();
        });
    }
}

/// Called around the authoritative, synchronous fold only. Sticky failure
/// prevents a swallowed inner refusal from publishing a partial transition.
pub fn with_selected_rechecks<T>(reserved: Option<&Block>, fold: impl FnOnce() -> T) -> io::Result<T> {
    let Some(block) = reserved else { return Ok(fold()) };
    FOLD.with(|state| {
        let mut slot = state.borrow_mut();
        if let Some(active) = slot.as_mut() {
            active.exceeded = true;
            return Err(invalid());
        }
        *slot = Some(Budget { block: block.clone(), operation: None, review: None, exceeded: false });
        Ok(())
    })?;
    let _guard = Guard;
    let result = fold();
    if FOLD.with(|state| state.borrow().as_ref().is_none_or(|b| b.exceeded)) {
        return Err(invalid());
    }
    Ok(result)
}

/// Preparation and execution consume the same ordered block budget. Publish
/// the preparation debit even if its caller decides to hold or skip a marker.
/// On a capacity error the whole candidate is refused and retried from source.
pub fn with_selected_preparation<T>(reserved: Option<&mut Block>, prepare: impl FnOnce() -> T) -> io::Result<T> {
    let Some(block) = reserved else { return Ok(prepare()) };
    let Some(subtotal) = block.final_source else { return Ok(prepare()) };
    let (result, next) = with_selected_rechecks(Some(&*block), || {
        let _operation = operation();
        // The trigger, overlapping ALL and Original have already debited
        // the block; only a new dynamic read advances that counter.
        FOLD.with(|slot| {
            if let Some(active) = slot.borrow_mut().as_mut() {
                active.operation = Some(subtotal);
            }
        });
        let result = prepare();
        let next = FOLD.with(|slot| slot.borrow().as_ref().map(|active| active.block.clone()));
        (result, next)
    })?;
    *block = next.ok_or_else(invalid)?;
    Ok(result)
}

pub(crate) fn in_operation() -> bool {
    FOLD.with(|slot| {
        slot.borrow().as_ref().is_some_and(|active| active.operation.is_some() && active.review.is_none() && !active.exceeded)
    })
}

/// One synchronous system operation can reopen several records, some
/// through nested readers. Only the outermost guard owns the counter.
/// This guard may neither cross a worker boundary nor outlive the fold.
#[must_use]
pub(crate) struct Operation {
    outer: bool,
    local: std::marker::PhantomData<std::rc::Rc<()>>,
}

pub(crate) fn operation() -> Operation {
    let outer = FOLD.with(|state| {
        let mut slot = state.borrow_mut();
        let Some(active) = slot.as_mut() else { return false };
        if active.operation.is_some() {
            return false;
        }
        active.operation = Some(Usage::default());
        true
    });
    Operation { outer, local: std::marker::PhantomData }
}

impl Drop for Operation {
    fn drop(&mut self) {
        FOLD.with(|state| {
            if let Some(active) = state.borrow_mut().as_mut() {
                if self.outer {
                    active.operation = None;
                }
                active.exceeded |= std::thread::panicking();
            }
        });
    }
}

fn reserve(count: impl FnOnce() -> io::Result<u64>) -> io::Result<()> {
    FOLD.with(|state| {
        let mut slot = state.borrow_mut();
        let Some(active) = slot.as_mut() else { return Ok(()) };
        if active.exceeded {
            return Err(invalid());
        }
        active.exceeded = true;
        let cost = Scheme::MlDsa87.cost().times(count()?)?;
        let next = active.operation.map(|used| used.add_checked(cost)).transpose()?;
        if next.is_some_and(|used| !used.fits(TX_MAX)) {
            return Err(invalid());
        }
        // Never debit a prepaid review twice. Check the operation first,
        // commit its usage only once the block accepts the same debit.
        active.block.reserve(cost, Declaration::default())?.finish()?;
        active.operation = next;
        active.exceeded = false;
        Ok(())
    })
}

/// The full grant is one system operation. Inspect all approval lengths
/// before opening the Borsh vectors and retain all charges even if the
/// first check fails. Only the matching grant can pass this permit on.
pub(crate) struct ReservedGrant(Option<usize>);
impl ReservedGrant {
    pub(crate) fn consume(self, count: usize) -> io::Result<()> {
        if self.0.is_some_and(|n| n != count) {
            return Err(invalid());
        }
        Ok(())
    }
}

pub(crate) fn registered(context: &[u8]) -> io::Result<ReservedGrant> {
    let mut expected = None;
    reserve(|| {
        let n = super::court_approvals(context)?;
        expected = Some(n);
        let approvals = u64::try_from(n).map_err(|_| invalid())?;
        if approvals == 0 {
            return Err(invalid());
        }
        approvals.checked_add(2).ok_or_else(invalid)
    })?;
    Ok(ReservedGrant(expected))
}

pub(crate) fn signatures(n: usize) -> io::Result<()> {
    reserve(|| u64::try_from(n).map_err(|_| invalid()))
}

/// The two reads at birth (the selected export and captured consumer
/// use) have already been attributed to the FPR2 transaction. A later
/// history walk has no current carrier: reserve each actual recheck on
/// the selected block, even if a caller turns failure into a hold.
pub(crate) enum PrefixRead {
    ReservedAtAdmission,
    Retained,
}

impl PrefixRead {
    pub(crate) fn permit(self) -> io::Result<()> {
        match self {
            Self::ReservedAtAdmission => Ok(()),
            Self::Retained => signatures(1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pq_accounts::auth_limits::BLOCK_MAX;

    fn remaining(checks: u64) -> Block {
        let cost = Scheme::MlDsa87.cost().times(checks).unwrap();
        Block {
            used: Usage {
                checks: BLOCK_MAX.checks - cost.checks,
                auth_bytes: BLOCK_MAX.auth_bytes - cost.auth_bytes,
                units: BLOCK_MAX.units - cost.units,
            },
            ..Default::default()
        }
    }

    #[test]
    fn admitted_prefix_and_later_source_reads_never_share_or_refund_a_permit() {
        for _ in 0..2 {
            let prefix = remaining(2);
            let initial = prefix.used();
            with_selected_rechecks(Some(&prefix), || {
                PrefixRead::ReservedAtAdmission.permit().unwrap();
                PrefixRead::Retained.permit().unwrap();
                PrefixRead::Retained.permit().unwrap();
            })
            .unwrap();
            let swallowed = with_selected_rechecks(Some(&prefix), || {
                PrefixRead::Retained.permit().unwrap();
                PrefixRead::Retained.permit().unwrap();
                let _ = PrefixRead::Retained.permit();
            });
            assert!(swallowed.is_err());
            assert_eq!(prefix.used(), initial);
        }
        with_selected_rechecks(None, || {
            for _ in 0..512 {
                PrefixRead::Retained.permit().unwrap();
            }
        })
        .unwrap();
    }

    fn saved_review(count: usize) -> io::Result<()> {
        use crate::palw_minimal_review_v1::ReviewRoleV1::{G14, GateC};
        minimal::approved(count, || {
            minimal::enrollments(count)?;
            minimal::miner()?;
            minimal::approval(G14)?;
            minimal::approval(GateC)
        })
    }

    #[test]
    fn preparation_inherits_the_source_subtotal_once_and_holds_debits_for_the_fold() {
        let cost = Scheme::MlDsa87.cost();
        let mut prefix = remaining(10);
        prefix.final_source = Some(cost.times(9).unwrap());
        let start = prefix.used();
        for _ in 0..2 {
            let mut pass = prefix.clone();
            let held = with_selected_preparation(Some(&mut pass), || {
                saved_review(3).unwrap();
                None::<()>
            })
            .unwrap();
            assert!(held.is_none());
            assert_eq!(pass.used(), start.add_checked(cost.times(9).unwrap()).unwrap());
            with_selected_rechecks(Some(&pass), || signatures(1)).unwrap().unwrap();
            assert!(with_selected_rechecks(Some(&pass), || signatures(2)).is_err());
            assert_eq!(prefix.used(), start);
        }
        prefix.final_source = Some(cost.times(10).unwrap());
        assert!(
            with_selected_preparation(Some(&mut prefix), || {
                let _ = saved_review(3);
            })
            .is_err()
        );
        assert_eq!(prefix.used(), start);
        with_selected_preparation(None, || saved_review(8)).unwrap().unwrap();
    }

    #[test]
    fn reward_parent_and_current_state_share_the_limit_with_all_confirmers() {
        let check = |confirmers| {
            with_selected_rechecks(Some(&Block::default()), || {
                let _award = operation();
                saved_review(2).unwrap();
                for _ in 0..confirmers {
                    let _confirmed_work = operation();
                    signatures(2).unwrap();
                }
                let _ = saved_review(2);
            })
        };
        check(2).unwrap(); // seven + two pairs + seven
        assert!(check(3).is_err());
    }

    #[test]
    fn window_then_work_and_nested_credit_use_the_same_operation_not_the_next_claim() {
        let run = || -> io::Result<()> {
            let _sweep = operation();
            signatures(2)?;
            let _credit = operation();
            minimal::work(7, || {
                minimal::enrollments(7)?;
                minimal::miner()
            })?;
            signatures(1)
        };
        for budget in [35, 36] {
            let result = with_selected_rechecks(Some(&remaining(budget)), || {
                run().unwrap();
                let _ = run();
            });
            assert_eq!(result.is_ok(), budget == 36);
        }
        assert!(
            with_selected_rechecks(Some(&Block::default()), || {
                let _sweep = operation();
                run().unwrap();
                let _ = signatures(1);
            })
            .is_err()
        );
    }

    #[test]
    fn nested_final_reads_share_one_operation_and_reject_before_reopening() {
        let prefix = remaining(34);
        with_selected_rechecks(Some(&prefix), || {
            let _final = operation();
            saved_review(3).unwrap();
            let _receipt = operation();
            saved_review(3).unwrap(); // 18, fits exactly in whole ML-DSA checks
        })
        .unwrap();
        for _ in 0..2 {
            assert!(
                with_selected_rechecks(Some(&prefix), || {
                    let _final = operation();
                    {
                        let _receipt = operation();
                        saved_review(4).unwrap();
                    }
                    // A second read fits the block but not the same Final.
                    let _ = minimal::approved(4, || -> io::Result<()> { panic!("over-limit reader entered") });
                    assert!(signatures(1).is_err());
                })
                .is_err()
            );
        }
        with_selected_rechecks(None, || {
            let _legacy = operation();
            saved_review(8).unwrap();
            saved_review(8).unwrap();
        })
        .unwrap();
    }

    #[test]
    fn separate_final_operations_reset_only_the_local_counter_on_each_retry() {
        for checks in [33, 34] {
            let prefix = remaining(checks);
            let initial = prefix.used();
            for _ in 0..2 {
                let result = with_selected_rechecks(Some(&prefix), || {
                    for _ in 0..2 {
                        let _final = operation();
                        let _ = saved_review(7);
                    }
                });
                assert_eq!(result.is_ok(), checks == 34);
                assert_eq!(prefix.used(), initial);
            }
        }
    }

    #[test]
    fn held_final_keeps_prepaid_checks_and_mixed_reads_cannot_erase_failure() {
        let prefix = remaining(34);
        let result = with_selected_rechecks(Some(&prefix), || {
            let _final = operation();
            let held = minimal::approved(7, || Err::<(), _>(invalid()));
            assert!(held.is_err());
            PrefixRead::Retained.permit().unwrap();
            assert!(minimal::miner().is_err());
        });
        assert!(result.is_err());
        let interrupted = with_selected_rechecks(Some(&prefix), || {
            let _ = std::panic::catch_unwind(|| {
                let _final = operation();
                saved_review(7).unwrap();
                panic!("abandoned Final")
            });
            assert!(signatures(1).is_err());
        });
        assert!(interrupted.is_err());
    }

    #[test]
    fn retained_approval_and_miner_share_the_candidate_operation_limit() {
        // 8 enrollments need 16 checks. The standalone work fits with
        // the miner. Including two votes would exceed 131072 bytes,
        // even in an otherwise empty block.
        with_selected_rechecks(Some(&remaining(17)), || {
            minimal::work(8, || {
                minimal::enrollments(8)?;
                minimal::miner()
            })
        })
        .unwrap()
        .unwrap();
        for n in [8, usize::MAX] {
            assert!(
                with_selected_rechecks(Some(&Block::default()), || {
                    assert!(minimal::approved(n, || -> io::Result<()> { panic!("opened unaffordable review") }).is_err());
                })
                .is_err()
            );
        }
        // Activation is still the selected fold's responsibility.
        with_selected_rechecks(None, || saved_review(8)).unwrap().unwrap();
    }

    #[test]
    fn repeated_saved_reviews_pay_once_per_walk_and_never_share_an_unused_permit() {
        let prefix = remaining(35);
        let before = prefix.used();
        for _ in 0..2 {
            with_selected_rechecks(Some(&prefix), || {
                saved_review(7).unwrap();
                minimal::miner().unwrap();
                saved_review(7).unwrap();
            })
            .unwrap();
        }
        assert_eq!(prefix.used(), before);
        assert!(
            with_selected_rechecks(Some(&remaining(33)), || {
                saved_review(7).unwrap();
                let _ = saved_review(7);
            })
            .is_err()
        );
        let missing = || {
            minimal::approved(7, || {
                minimal::enrollments(7)?;
                Err::<(), _>(io::ErrorKind::WouldBlock.into())
            })
        };
        with_selected_rechecks(Some(&remaining(34)), || {
            assert_eq!(missing().unwrap_err().kind(), io::ErrorKind::WouldBlock);
            saved_review(7).unwrap();
        })
        .unwrap();
        assert!(
            with_selected_rechecks(Some(&remaining(17)), || {
                let _ = missing();
                let _ = minimal::miner();
            })
            .is_err()
        );
    }

    #[test]
    fn retained_fault_attributes_the_miner_twice_and_only_roles_with_selected_signatures() {
        use crate::palw_minimal_review_v1::ReviewRoleV1::{G14, GateC};
        let run = |n: usize, present: [bool; 2]| {
            minimal::fault(
                n,
                || present,
                || {
                    minimal::enrollments(n)?;
                    minimal::miner()?;
                    minimal::miner()?;
                    for (role, signed) in [G14, GateC].into_iter().zip(present) {
                        if signed {
                            minimal::approval(role)?;
                        }
                    }
                    Ok(())
                },
            )
        };
        for (n, roles, total) in [(8, [false; 2], 18), (7, [true, false], 17), (7, [false, true], 17), (7, [true; 2], 18)] {
            with_selected_rechecks(Some(&remaining(total)), || run(n, roles)).unwrap().unwrap();
            assert!(with_selected_rechecks(Some(&remaining(total - 1)), || run(n, roles)).is_err());
        }
        assert!(with_selected_rechecks(Some(&Block::default()), || run(8, [true, false])).is_err());
        with_selected_rechecks(None, || {
            minimal::fault(usize::MAX, || panic!("legacy projection"), || Ok(())).unwrap();
        })
        .unwrap();
    }

    #[test]
    fn a_caught_unwind_cannot_publish_or_reuse_an_interrupted_review() {
        let prefix = remaining(17);
        let rejected = with_selected_rechecks(Some(&prefix), || {
            let interrupted = std::panic::catch_unwind(|| {
                minimal::approved(7, || -> io::Result<()> {
                    minimal::enrollments(7)?;
                    panic!("interrupted before the miner")
                })
            });
            assert!(interrupted.is_err());
            assert!(minimal::miner().is_err());
        });
        assert!(rejected.is_err());
        with_selected_rechecks(Some(&prefix), || saved_review(7)).unwrap().unwrap();
    }

    #[test]
    fn prepaid_review_rejects_changed_counts_role_substitution_and_nested_or_partial_success() {
        use crate::palw_minimal_review_v1::ReviewRoleV1::{G14, GateC};
        for failure in 0..5 {
            assert!(
                with_selected_rechecks(Some(&Block::default()), || {
                    let _ = minimal::approved(3, || {
                        minimal::enrollments(if failure == 0 { 4 } else { 3 })?;
                        if failure == 1 {
                            return Ok(());
                        }
                        if failure == 2 {
                            return saved_review(3);
                        }
                        minimal::miner()?;
                        minimal::approval(if failure == 3 { GateC } else { G14 })?;
                        minimal::approval(G14)
                    });
                })
                .is_err()
            );
        }
        // No unrelated registration can spend a prepaid role check.
        assert!(
            with_selected_rechecks(Some(&remaining(9)), || {
                let _ = minimal::approved(3, || signatures(1));
            })
            .is_err()
        );
    }

    #[test]
    fn fixed_prefix_and_rechecks_share_all_three_axes_without_releasing_on_retry() {
        let prefix = remaining(5);
        let used = prefix.used();
        let run = || {
            signatures(2).unwrap();
            signatures(3).unwrap();
        };
        for _ in 0..2 {
            with_selected_rechecks(Some(&prefix), run).unwrap()
        }
        assert_eq!(prefix.used(), used);
        assert!(
            with_selected_rechecks(Some(&prefix), || {
                run();
                assert!(signatures(1).is_err());
                assert!(signatures(0).is_err());
            })
            .is_err()
        );
        with_selected_rechecks(Some(&prefix), run).unwrap();
        with_selected_rechecks(None, || signatures(usize::MAX)).unwrap().unwrap();
    }

    #[test]
    fn any_single_exhausted_axis_refuses_even_with_two_spare_axes() {
        for axis in 0..3 {
            let mut prefix = remaining(2);
            match axis {
                0 => prefix.used.checks += 1,
                1 => prefix.used.auth_bytes += 1,
                _ => prefix.used.units += 1,
            }
            assert!(with_selected_rechecks(Some(&prefix), || signatures(2)).is_err());
            with_selected_rechecks(Some(&prefix), || signatures(1)).unwrap().unwrap();
        }
        assert!(ReservedGrant(Some(1)).consume(2).is_err());
        ReservedGrant(Some(1)).consume(1).unwrap();
    }

    #[test]
    fn nested_fold_cannot_replace_the_outer_budget_or_reuse_a_leaked_guard() {
        let prefix = remaining(1);
        assert!(
            with_selected_rechecks(Some(&prefix), || {
                assert!(with_selected_rechecks(Some(&Block::default()), || ()).is_err());
            })
            .is_err()
        );
        assert!(std::panic::catch_unwind(|| with_selected_rechecks(Some(&prefix), || panic!("discard trial"))).is_err());
        with_selected_rechecks(Some(&prefix), || signatures(1)).unwrap().unwrap();
    }
}
