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
    admission: Option<minimal::Reservation>,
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
    run_selected(block, fold).map(|(result, _)| result)
}

/// The ordered fold has several independent operation limits. Carry its
/// actual block usage into the later maturity sweep, without copying an
/// operation or granting another block allowance on the same candidate.
pub fn with_selected_fold<T>(reserved: Option<&mut Block>, fold: impl FnOnce() -> T) -> io::Result<T> {
    let Some(block) = reserved else { return Ok(fold()) };
    let (result, next) = run_selected(block, fold)?;
    *block = next;
    Ok(result)
}

fn run_selected<T>(block: &Block, fold: impl FnOnce() -> T) -> io::Result<(T, Block)> {
    FOLD.with(|state| {
        let mut slot = state.borrow_mut();
        if let Some(active) = slot.as_mut() {
            active.exceeded = true;
            return Err(invalid());
        }
        *slot = Some(Budget { block: block.clone(), operation: None, review: None, admission: None, exceeded: false });
        Ok(())
    })?;
    let _guard = Guard;
    let result = fold();
    let active = FOLD.with(|state| state.take()).ok_or_else(invalid)?;
    if active.exceeded || active.review.is_some() || active.operation.is_some() {
        return Err(invalid());
    }
    Ok((result, active.block))
}

/// A swallowed refusal must be noticed before changing the external
/// candidate UTXO journal, even if the caller will reject the fold later.
pub(crate) fn check_before_debit() -> io::Result<()> {
    FOLD.with(|state| {
        let mut slot = state.borrow_mut();
        let Some(active) = slot.as_mut() else { return Ok(()) };
        if active.exceeded || active.review.is_some() || active.operation.is_none() {
            active.exceeded = true;
            return Err(invalid());
        }
        Ok(())
    })
}

/// A scan may publish only the last completely verified local position.
pub(crate) fn advance_verdict(after: &mut Option<[u8; 64]>, marker: [u8; 64]) -> io::Result<()> {
    check_before_debit()?;
    *after = Some(marker);
    Ok(())
}

/// Preparation and execution consume the same ordered block budget. Publish
/// the preparation debit even if its caller decides to hold or skip a marker.
/// On a capacity error the whole candidate is refused and retried from source.
pub fn with_selected_preparation<T>(reserved: Option<&mut Block>, prepare: impl FnOnce() -> T) -> io::Result<T> {
    let Some(block) = reserved else { return Ok(prepare()) };
    // A marker-only Verdict also reopens the public window. No Final
    // transaction is needed for these checks to consume the block.
    let admission = block.review_source;
    let subtotal = admission.map(|(usage, _)| usage).or(block.court_source).or(block.material_source).unwrap_or_default();
    prepare_from(block, subtotal, admission.map(|(_, plan)| plan), prepare)
}

/// Admission and replay inherit the same already-reserved MOE3 transaction.
pub fn with_award_preparation<T>(reserved: Option<&mut Block>, prepare: impl FnOnce() -> T) -> io::Result<T> {
    let Some(block) = reserved else { return Ok(prepare()) };
    let subtotal = block.award_source.unwrap_or_default();
    prepare_from(block, subtotal, None, prepare)
}

/// A source declaration is an independent system operation on its own
/// block. A quote outside a candidate uses a disposable block; nested
/// calls in a candidate always retain the caller's operation and meter.
pub fn with_source_preparation<T>(reserved: Option<&mut Block>, prepare: impl FnOnce() -> T) -> io::Result<T> {
    if FOLD.with(|slot| slot.borrow().is_some()) {
        return Ok(prepare());
    }
    let Some(block) = reserved else { return Ok(prepare()) };
    prepare_from(block, Usage::default(), None, prepare)
}

/// The holder funds either reservation version with exactly one ML-DSA-87
/// input. Before the coin is selected, price that input in the same operation
/// as all enrollment attempts. This disposable preview never reserves a real
/// coin or changes the later source and accepting block reservations.
pub fn with_schedule_opening_preview<T>(meter: Option<Block>, packet: &[u8], preview: impl FnOnce() -> T) -> io::Result<T> {
    use crate::palw_state_v2::exec_carrier::control::{RESERVE, RESERVE_V2};
    let Some(mut block) = meter else { return Ok(preview()) };
    if !matches!(packet.first_chunk::<8>(), Some(RESERVE | RESERVE_V2)) {
        return Err(invalid());
    }
    let paid = super::palw::price(packet)?.add_checked(Scheme::MlDsa87.cost())?;
    block.reserve(paid, Declaration::default())?.finish()?;
    prepare_from(&mut block, paid, None, preview)
}

/// The accepting mergeset already reserved every physical input. Carry
/// that cost into the operation ceiling without debiting the block again.
pub(super) fn with_paid_control<T>(block: &mut Block, tx: &crate::tx::Transaction, admit: impl FnOnce() -> T) -> io::Result<T> {
    if !crate::palw_state_v2::exec_carrier::control::is_control(tx) {
        return Err(invalid());
    }
    prepare_from(block, super::native_static(tx)?, None, admit)
}

fn prepare_from<T>(
    block: &mut Block,
    subtotal: Usage,
    admission: Option<minimal::Admission>,
    prepare: impl FnOnce() -> T,
) -> io::Result<T> {
    with_selected_fold(Some(block), || {
        let _operation = operation();
        // The trigger, overlapping ALL and Original have already debited
        // the block; only a new dynamic read advances that counter.
        FOLD.with(|slot| {
            if let Some(active) = slot.borrow_mut().as_mut() {
                active.operation = Some(subtotal);
                if let Some(plan) = admission {
                    active.block.review_source = None;
                    active.admission = Some(plan.reservation());
                }
            }
        });
        prepare()
    })
}

/// A subtotal may include the already-paid source. Only the delta is
/// replayable, so cached pages never re-debit the transaction itself.
#[derive(Clone, Copy, Debug)]
pub struct ReadMark(Usage);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadCost(Usage);

impl ReadMark {
    pub fn current() -> Option<Self> {
        FOLD.with(|slot| slot.borrow().as_ref()?.operation.map(Self))
    }

    pub fn since(self) -> io::Result<ReadCost> {
        if !in_operation() {
            return Err(invalid());
        }
        let now = Self::current().ok_or_else(invalid)?.0;
        let count = now.checks.checked_sub(self.0.checks).ok_or_else(invalid)?;
        let extra = Scheme::MlDsa87.cost().times(count)?;
        if self.0.add_checked(extra)? != now {
            return Err(invalid());
        }
        Ok(ReadCost(extra))
    }
}

impl ReadCost {
    /// Only an independently repeated enrollment scan shares the child
    /// operation with Ready. Never include the freeze transaction's payer.
    pub(crate) fn schedule_ready_fits(repeated: Option<Self>, ready: u64) -> bool {
        Scheme::MlDsa87.cost().times(ready)
            .and_then(|rows| repeated.map(|read| read.0).unwrap_or_default().add_checked(rows))
            .is_ok_and(|total| total.fits(TX_MAX))
    }

    pub fn replay(self) -> io::Result<()> {
        if ReadMark::current().is_none() {
            return Err(invalid());
        }
        reserve(|| Ok(self.0.checks))
    }
}

/// Undo of an older committed block is local reconstruction, separate
/// from verification of its opened Final on the current candidate. A
/// cold store gets its own bounded budget and cannot spend or refund
/// the candidate's allowance. Restore that allowance even on unwind.
pub fn with_history_restore<T>(read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    if ReadMark::current().is_none() {
        return read();
    }
    if !in_operation() {
        return Err(invalid());
    }
    struct Restore(Option<Budget>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(mut prior) = self.0.take() {
                prior.exceeded |= std::thread::panicking();
                FOLD.with(|slot| {
                    let _ = slot.replace(Some(prior));
                });
            }
        }
    }
    let _restore = Restore(FOLD.with(|slot| slot.take()));
    with_selected_rechecks(Some(&Block::default()), read)
        .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "historical restoration exceeds its local authorization budget"))?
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
    operation_from(Usage::default())
}

fn operation_from(subtotal: Usage) -> Operation {
    let outer = FOLD.with(|state| {
        let mut slot = state.borrow_mut();
        let Some(active) = slot.as_mut() else { return false };
        if active.operation.is_some() {
            return false;
        }
        active.operation = Some(subtotal);
        true
    });
    Operation { outer, local: std::marker::PhantomData }
}

/// A retained SCHEDULE round can have interleaved enrollment copies.
/// Keep only this round's operation subtotal during one checkpoint scan.
/// The enclosing block already paid for each preceding copy. A nested
/// scan remains part of the caller's operation, including its own inputs.
#[derive(Default)]
pub(crate) struct ScheduleEnrollment(Usage);

impl ScheduleEnrollment {
    pub(crate) fn read<T>(&mut self, read: impl FnOnce() -> T) -> io::Result<T> {
        let guard = operation_from(self.0);
        if !guard.outer {
            return Ok(read());
        }
        let result = read();
        if !in_operation() {
            return Err(invalid());
        }
        self.0 = ReadMark::current().ok_or_else(invalid)?.0;
        Ok(result)
    }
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

/// The physical header is already priced. Charge only an actual PXE2
/// verifier callback during selected carrier and spend reconstruction.
pub fn recheck_exec_signature(verify: impl FnOnce() -> bool) -> bool {
    signatures(1).is_ok() && verify()
}

pub(crate) fn signatures(n: usize) -> io::Result<()> {
    reserve(|| u64::try_from(n).map_err(|_| invalid()))
}

/// Fresh selection reserves the input plus the extracted family approvals.
/// An unpaired carrier can repeat both pledges in rent and preparation,
/// plus history at installation. A missing export receipt also needs the
/// original reservation checks. Bound the entire fallback against the same
/// transaction, but debit each actual read just once, including failures.
pub(crate) fn unpaired_family_read(tx: &crate::tx::Transaction, history: bool) -> io::Result<()> {
    unpaired_export_read(tx, history, 0)
}

pub(crate) fn unpaired_export_read(tx: &crate::tx::Transaction, history: bool, exports: usize) -> io::Result<()> {
    reserve(|| {
        let reads = u64::try_from(exports).map_err(|_| invalid())?.checked_add(if history { 5 } else { 2 }).ok_or_else(invalid)?;
        let extra = Scheme::MlDsa87.cost().times(reads)?;
        if !super::native_static(tx)?.add_checked(extra)?.fits(TX_MAX) {
            return Err(invalid());
        }
        Ok(1)
    })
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
    fn exec_carrier_and_spend_replay_pay_each_callback_and_preserve_the_header_debit() {
        let unit = Scheme::MlDsa87.cost();
        let mut prefix = remaining(3);
        prefix.reserve(unit, Declaration::default()).unwrap().finish().unwrap();
        for _ in 0..2 {
            let mut block = prefix.clone();
            with_source_preparation(Some(&mut block), || {
                assert!(recheck_exec_signature(|| true));
                assert!(recheck_exec_signature(|| true));
            }).unwrap();
            assert_eq!(block.used(), BLOCK_MAX);
            assert!(with_source_preparation(Some(&mut block), || {
                recheck_exec_signature(|| panic!("must reserve before verifying"))
            }).is_err());
            assert_eq!(block.used(), BLOCK_MAX);
        }
        // An invalid first callback consumes its own check and stops before spend.
        assert!(!with_source_preparation(Some(&mut prefix), || recheck_exec_signature(|| false)).unwrap());
        assert_eq!(prefix.used(), remaining(1).used());
        assert!(with_source_preparation(None, || recheck_exec_signature(|| true)).unwrap());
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
    fn maturity_inherits_every_fold_operation_and_replays_the_same_anchor_cost() {
        for (available, anchor_checks, accepted) in [(52, 4, true), (51, 4, false), (53, 5, false)] {
            let prefix = remaining(available);
            let mut scratch = Block::default();
            let anchor = with_source_preparation(Some(&mut scratch), || {
                let mark = ReadMark::current().unwrap();
                signatures(anchor_checks).unwrap();
                mark.since().unwrap()
            })
            .unwrap();
            for warm in [false, true] {
                let mut block = prefix.clone();
                with_selected_fold(Some(&mut block), || {
                    for _ in 0..2 {
                        let _operation = operation();
                        saved_review(7).unwrap();
                    }
                })
                .unwrap();
                assert_eq!(block.used(), remaining(available - 34).used());
                let paid = block.used();
                let result = with_source_preparation(Some(&mut block), || {
                    for _ in 0..2 {
                        let _nested = operation();
                        saved_review(2).unwrap();
                    }
                    let _ = if warm { anchor.replay() } else { signatures(anchor_checks) };
                    assert_eq!(check_before_debit().is_ok(), accepted);
                });
                assert_eq!(result.is_ok(), accepted);
                assert_eq!(block.used(), if accepted { BLOCK_MAX } else { paid });
                assert_eq!(prefix.used(), remaining(available).used());
            }
        }
    }

    #[test]
    fn refused_fold_keeps_the_original_prefix_and_unmetered_maturity_stays_legacy() {
        let mut prefix = remaining(1);
        assert!(
            with_selected_fold(Some(&mut prefix), || {
                signatures(1).unwrap();
                let _ = signatures(1);
            })
            .is_err()
        );
        assert_eq!(prefix.used(), remaining(1).used());
        assert!(
            with_selected_fold(Some(&mut prefix), || {
                let _ = check_before_debit();
            })
            .is_err()
        );
        with_selected_fold(None, || signatures(usize::MAX)).unwrap().unwrap();
        with_source_preparation(None, || {
            signatures(usize::MAX).unwrap();
            check_before_debit().unwrap();
        })
        .unwrap();
    }

    #[test]
    fn warm_anchor_and_cold_opening_pay_the_same_three_dimensions() {
        let mut cold = remaining(18);
        let mut warm = cold.clone();
        let debit = with_source_preparation(Some(&mut cold), || {
            saved_review(2).unwrap();
            let start = ReadMark::current().unwrap();
            saved_review(2).unwrap();
            start.since().unwrap()
        })
        .unwrap();
        with_source_preparation(Some(&mut warm), || {
            saved_review(2).unwrap();
            debit.replay().unwrap();
        })
        .unwrap();
        assert_eq!(cold.used(), warm.used());
        assert_eq!(debit.0, Scheme::MlDsa87.cost().times(7).unwrap());
        for mut block in [cold, warm] {
            let before = block.used();
            assert!(
                with_source_preparation(Some(&mut block), || {
                    let _ = debit.replay();
                })
                .is_err()
            );
            assert_eq!(block.used(), before);
        }
        assert!(debit.replay().is_err());
    }

    #[test]
    fn continued_reward_pages_replay_the_full_prefix_and_keep_award_subtotal() {
        let prefix = remaining(28);
        let mut first = prefix.clone();
        let one = with_source_preparation(Some(&mut first), || {
            saved_review(2).unwrap();
            let start = ReadMark::current().unwrap();
            signatures(4).unwrap();
            start.since().unwrap()
        })
        .unwrap();
        let mut second = prefix.clone();
        let two = with_source_preparation(Some(&mut second), || {
            saved_review(2).unwrap();
            let start = ReadMark::current().unwrap();
            one.replay().unwrap();
            signatures(5).unwrap();
            start.since().unwrap()
        })
        .unwrap();
        assert_eq!(two.0, Scheme::MlDsa87.cost().times(9).unwrap());
        for subtotal in [2, 3] {
            let mut pass = prefix.clone();
            pass.award_source = Some(Scheme::MlDsa87.cost().times(subtotal).unwrap());
            let result = with_award_preparation(Some(&mut pass), || {
                saved_review(2).unwrap();
                let _ = two.replay();
            });
            assert_eq!(result.is_ok(), subtotal == 2);
            assert_eq!(pass.used(), if subtotal == 2 { second.used() } else { prefix.used() });
        }
    }

    #[test]
    fn interleaved_schedule_enrollments_resume_only_their_own_paid_subtotal() {
        let cost = Scheme::MlDsa87.cost();
        for _ in 0..2 {
            let mut block = Block::default();
            let mut a = ScheduleEnrollment::default();
            let mut b = ScheduleEnrollment::default();
            with_selected_fold(Some(&mut block), || {
                for _ in 0..3 {
                    a.read(|| signatures(6)).unwrap().unwrap();
                    b.read(|| signatures(6)).unwrap().unwrap();
                }
            }).unwrap();
            assert_eq!(block.used(), cost.times(36).unwrap());
            assert!(with_selected_fold(Some(&mut block), || {
                let _ = a.read(|| signatures(2));
            }).is_err());
            assert_eq!(block.used(), cost.times(36).unwrap());
            assert!(with_source_preparation(Some(&mut block), || {
                signatures(17).unwrap();
                let _ = ScheduleEnrollment::default().read(|| signatures(2));
            }).is_err());
            assert_eq!(block.used(), cost.times(36).unwrap());
        }
    }

    #[test]
    fn detached_restore_does_not_change_candidate_debit_or_clear_refusal() {
        let mut prefix = remaining(7);
        with_source_preparation(Some(&mut prefix), || {
            let start = ReadMark::current().unwrap();
            with_history_restore(|| saved_review(7)).unwrap();
            assert_eq!(start.since().unwrap().0, Usage::default());
            let local = with_history_restore(|| saved_review(8)).unwrap_err();
            assert_eq!(local.kind(), io::ErrorKind::WouldBlock);
            saved_review(2).unwrap();
        })
        .unwrap();
        assert!(
            with_source_preparation(Some(&mut prefix), || {
                let _ = signatures(1);
                assert!(with_history_restore(|| -> io::Result<()> { panic!("entered after refusal") }).is_err());
            })
            .is_err()
        );
    }

    #[test]
    fn metered_minimal_witness_cannot_reset_the_operation_for_a_nested_quote() {
        let mut selected = Block::default();
        let mut local = Block::default();
        let result = with_award_preparation(Some(&mut selected), || {
            saved_review(2).unwrap();
            let _ = with_source_preparation(Some(&mut local), || {
                saved_review(2).unwrap();
                let _ = saved_review(2);
            });
        });
        assert!(result.is_err());
        assert_eq!(selected.used(), Usage::default());
        assert_eq!(local.used(), Usage::default());
        with_award_preparation(None, || {
            for _ in 0..3 {
                saved_review(2).unwrap();
            }
        })
        .unwrap();
    }

    #[test]
    fn verdict_cursor_stops_before_an_exhausted_row_and_retries_at_the_same_position() {
        let mut after = None;
        for left in [0, 1, 2] {
            let mut preview = remaining(2 + left);
            let before = preview.used();
            let scan = with_source_preparation(Some(&mut preview), || {
                signatures(2).unwrap();
                advance_verdict(&mut after, [1; 64]).unwrap();
                let _ = signatures(2);
                advance_verdict(&mut after, [2; 64])
            });
            if left < 2 {
                assert!(scan.is_err());
                assert_eq!(preview.used(), before);
                assert_eq!(after, Some([1; 64]));
                let mut next = remaining(2);
                with_source_preparation(Some(&mut next), || {
                    signatures(2).unwrap();
                    advance_verdict(&mut after, [2; 64])
                }).unwrap().unwrap();
            } else {
                scan.unwrap().unwrap();
                assert_eq!(preview.used(), BLOCK_MAX);
            }
            assert_eq!(after, Some([2; 64]));
            after = None;
        }
        with_source_preparation(None, || advance_verdict(&mut after, [3; 64])).unwrap().unwrap();
        assert_eq!(after, Some([3; 64]));
    }

    #[test]
    fn strict_manifest_and_ordinary_conflict_probes_share_the_later_verdict_budget() {
        use crate::pq_accounts::auth_limits::ChunkBudget;
        for available in [4, 5] {
            let mut source = Some(remaining(available));
            for strict in [false, true] {
                let mut candidate = source.clone();
                if !strict {
                    with_source_preparation(candidate.as_mut(), || signatures(2)).unwrap().unwrap();
                }
                let chunks = ChunkBudget::new(candidate.unwrap());
                chunks.source_preparation(|| signatures(1)).unwrap().unwrap();
                let mut next = Some(chunks.into_meter());
                if strict {
                    std::mem::swap(&mut source, &mut next);
                    with_source_preparation(source.as_mut(), || signatures(2)).unwrap().unwrap();
                    std::mem::swap(&mut source, &mut next);
                }
                assert_eq!(source.as_ref().unwrap().used(), remaining(available).used());
                assert_eq!(next.as_ref().unwrap().used(), remaining(available - 3).used());
                let later = with_selected_preparation(next.as_mut(), || signatures(2));
                assert_eq!(later.is_ok(), available == 5);
                assert_eq!(next.unwrap().used(), if available == 5 { BLOCK_MAX } else { remaining(1).used() });
            }
        }
    }

    #[test]
    fn verdict_without_a_final_carrier_pays_its_public_window_even_on_hold() {
        use crate::palw_minimal_review_v1::ReviewRoleV1::{G14, GateC};
        for available in [1, 2] {
            let prefix = remaining(available);
            for _ in 0..2 {
                let mut selected = prefix.clone();
                let held = with_selected_preparation(Some(&mut selected), || {
                    // reconstruct_replay_receipt authenticates both signatures.
                    minimal::approval(G14).unwrap();
                    let _window = minimal::approval(GateC);
                    None::<()>
                });
                assert_eq!(held.is_ok(), available == 2);
                assert_eq!(selected.used(), if available == 2 { BLOCK_MAX } else { prefix.used() });
            }
        }
        let mut selected = remaining(40);
        let before = selected.used();
        assert!(with_selected_preparation(Some(&mut selected), || {
            saved_review(7).unwrap();
            let _ = signatures(2);
        }).is_err());
        assert_eq!(selected.used(), before);
        with_selected_preparation(None, || saved_review(12)).unwrap().unwrap();
    }

    #[test]
    fn fault_admission_prepays_only_its_own_work_and_actual_roles_once() {
        use crate::palw_minimal_review_v1::ReviewRoleV1::{G14, GateC};
        let cost = Scheme::MlDsa87.cost();
        let plan = minimal::Admission { candidates: 2, attribute_miner: true, roles: [true, false] };
        // One transaction input and one finder ALL, two operators, two
        // Miner reads and a single signed replay. The window is separate.
        for available in [8, 9] {
            let mut prefix = remaining(available);
            prefix.review_source = Some((cost.times(9).unwrap(), plan));
            for _ in 0..2 {
                let mut pass = prefix.clone();
                let checked = with_selected_preparation(Some(&mut pass), || -> io::Result<()> {
                    minimal::work(2, || {
                        minimal::enrollments(2)?;
                        minimal::miner()
                    })?;
                    saved_review(2)?;
                    minimal::miner()?;
                    minimal::approval(GateC)?; // no Gate C signature at the cut
                    minimal::approval(G14)?;
                    minimal::approval(G14) // a repeat is not prepaid
                });
                if available == 9 {
                    checked.unwrap().unwrap();
                    assert_eq!(pass.used(), BLOCK_MAX);
                    assert!(pass.review_source.is_none());
                } else {
                    assert!(checked.is_err());
                    assert_eq!(pass.used(), prefix.used());
                    assert!(pass.review_source.is_some());
                }
            }
        }
    }

    #[test]
    fn replay_approval_admission_cannot_cover_the_other_role_or_a_second_work_read() {
        use crate::palw_minimal_review_v1::ReviewRoleV1::{G14, GateC};
        let mut selected = remaining(6);
        let plan = minimal::Admission { candidates: 2, attribute_miner: false, roles: [false, true] };
        selected.review_source = Some((Scheme::MlDsa87.cost().times(7).unwrap(), plan));
        with_selected_preparation(Some(&mut selected), || -> io::Result<()> {
            for _ in 0..2 {
                minimal::work(2, || {
                    minimal::enrollments(2)?;
                    minimal::miner()
                })?;
            }
            minimal::approval(G14)?;
            minimal::approval(GateC)
        }).unwrap().unwrap();
        assert_eq!(selected.used(), BLOCK_MAX);
        assert!(selected.review_source.is_none());
    }

    #[test]
    fn standalone_miner_checks_never_pay_for_a_changed_snapshot_or_a_later_fold() {
        let cost = Scheme::MlDsa87.cost();
        let mut pass = remaining(3);
        let plan = minimal::Admission { candidates: 2, attribute_miner: false, roles: [false; 2] };
        pass.review_source = Some((cost.times(6).unwrap(), plan));
        with_selected_preparation(Some(&mut pass), || {
            minimal::enrollments(1).unwrap();
            minimal::enrollments(2).unwrap();
            minimal::miner().unwrap();
        }).unwrap();
        assert_eq!(pass.used(), remaining(1).used());
        with_selected_fold(Some(&mut pass), || minimal::miner()).unwrap().unwrap();
        assert_eq!(pass.used(), BLOCK_MAX);
    }

    #[test]
    fn schedule_preview_matches_repeated_publication_and_preserves_prior_search_cost() {
        for rows in [3, 4] {
            let needed = 3 + 2 * (3 + rows);
            for preview in [true, false] {
                let search = || -> io::Result<()> {
                    signatures(3)?;
                    let before = ReadMark::current();
                    signatures(3)?;
                    signatures(rows)?;
                    if preview {
                        before.unwrap().since()?.replay()
                    } else {
                        signatures(3)?;
                        signatures(rows)
                    }
                };
                let mut prefix = remaining(needed as u64 + 1);
                with_source_preparation(Some(&mut prefix), || signatures(1)).unwrap().unwrap();
                let mut short = prefix.clone();
                with_source_preparation(Some(&mut prefix), search).unwrap().unwrap();
                assert_eq!(prefix.used(), BLOCK_MAX);
                with_source_preparation(Some(&mut short), || signatures(1)).unwrap().unwrap();
                let original = short.used();
                assert!(with_source_preparation(Some(&mut short), || search().ok()).is_err());
                assert_eq!(short.used(), original);
            }
        }
    }

    #[test]
    fn heartbeat_marker_cannot_escape_a_swallowed_final_or_material_refusal() {
        let cost = Scheme::MlDsa87.cost();
        for material in [false, true] {
            let mut prefix = remaining(6);
            let subtotal = cost.times(12).unwrap();
            if material {
                prefix.material_source = Some(subtotal);
            } else {
                prefix.court_source = Some(subtotal);
            }
            let derive = |n| {
                let _ = signatures(n);
                Some([7u8; 64])
            };
            for _ in 0..2 {
                let mut trial = prefix.clone();
                assert!(with_selected_preparation(Some(&mut trial), || derive(7)).is_err());
                assert_eq!(trial.used(), prefix.used());
                assert_eq!(with_selected_preparation(Some(&mut trial), || derive(6)).unwrap(), Some([7u8; 64]));
                assert_eq!(trial.used(), BLOCK_MAX);
            }
            assert!(with_selected_preparation(None, || derive(19)).unwrap().is_some());
        }
    }

    #[test]
    fn preparation_inherits_the_source_subtotal_once_and_holds_debits_for_the_fold() {
        let cost = Scheme::MlDsa87.cost();
        let mut prefix = remaining(10);
        prefix.court_source = Some(cost.times(9).unwrap());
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
        prefix.court_source = Some(cost.times(10).unwrap());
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
