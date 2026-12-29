//! Synchronous PALW fold only. UTXO trials and EVM declarations were
//! reserved before the walk. The fold can independently revisit a retained
//! registration even on a quiet block, with no new transaction to charge.
//! The guard never spans an await or worker dispatch. A replay or candidate
//! retry starts with its own copy of the same ordered source reservations.
use super::{Block, Declaration, Scheme, invalid};
use std::{cell::RefCell, io};

mod assignment;

struct Budget {
    block: Block,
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
        *slot = Some(Budget { block: block.clone(), exceeded: false });
        Ok(())
    })?;
    let _guard = Guard;
    let result = fold();
    if FOLD.with(|state| state.borrow().as_ref().is_none_or(|b| b.exceeded)) {
        return Err(invalid());
    }
    Ok(result)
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
        active.block.reserve(cost, Declaration::default())?.finish()?;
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
    use crate::pq_accounts::auth_limits::{BLOCK_MAX, Usage};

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
