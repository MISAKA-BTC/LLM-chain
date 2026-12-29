//! A retained minimal review is one system operation. Reserve the entire
//! signature set before reopening its first operator. Admission outside
//! the selected fold retains its independent transaction reservation.
use super::{FOLD, invalid, reserve};
use crate::palw_minimal_review_v1::ReviewRoleV1;
use std::io;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Enrollments(usize),
    Miner,
    Approval(ReviewRoleV1),
}

impl Step {
    fn checks(self) -> io::Result<u64> {
        match self {
            Self::Enrollments(n) => u64::try_from(n).ok().and_then(|v| v.checked_mul(2)).ok_or_else(invalid),
            Self::Miner | Self::Approval(_) => Ok(1),
        }
    }

    fn charge(self) -> io::Result<()> {
        let prepaid = FOLD.with(|state| -> io::Result<bool> {
            let mut slot = state.borrow_mut();
            let Some(active) = slot.as_mut() else { return Ok(false) };
            if active.exceeded {
                return Err(invalid());
            }
            let Some(plan) = active.review.as_mut() else {
                return Ok(active.admission.as_mut().is_some_and(|paid| paid.take(&[self])));
            };
            if plan.steps.next() != Some(self) {
                active.exceeded = true;
                return Err(invalid());
            }
            Ok(true)
        })?;
        // Standalone readers (e.g. a fee check) still pay every time.
        if prepaid { Ok(()) } else { reserve(|| self.checks()) }
    }
}

/// The selected admission prepays its own ordered signer checks, never
/// the separate public-window review that can run in the middle of a fault.
/// The finder ALL and transaction inputs cannot be spent as signer credits.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Admission {
    pub candidates: usize,
    pub attribute_miner: bool,
    pub roles: [bool; 2],
}

impl Admission {
    pub(super) fn reservation(self) -> Reservation {
        let [g14, gate_c] = self.roles;
        let steps = [
            Some(Step::Enrollments(self.candidates)),
            Some(Step::Miner),
            self.attribute_miner.then_some(Step::Miner),
            g14.then_some(Step::Approval(ReviewRoleV1::G14)),
            gate_c.then_some(Step::Approval(ReviewRoleV1::GateC)),
        ]
        .into_iter()
        .flatten();
        Reservation { steps }
    }
}

impl Reservation {
    fn take(&mut self, expected: &[Step]) -> bool {
        let mut trial = self.steps.clone();
        if expected.iter().any(|&step| trial.next() != Some(step)) {
            return false;
        }
        self.steps = trial;
        true
    }
}

pub(super) struct Reservation {
    steps: std::iter::Flatten<std::array::IntoIter<Option<Step>, 5>>,
}

struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        FOLD.with(|state| {
            if let Some(active) = state.borrow_mut().as_mut() {
                // Drop the permission, never refund the block reservation.
                active.review = None;
                active.exceeded |= std::thread::panicking();
            }
        });
    }
}

fn retained<T>(
    count: usize,
    attribute_miner: bool,
    roles: impl FnOnce() -> [bool; 2],
    verify: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let active = FOLD.with(|state| -> io::Result<bool> {
        let mut slot = state.borrow_mut();
        let Some(active) = slot.as_mut() else { return Ok(false) };
        if active.review.is_some() || active.exceeded {
            active.exceeded = true;
            return Err(invalid());
        }
        Ok(true)
    })?;
    if !active {
        return verify();
    }
    let roles = roles();
    let plan = Admission { candidates: count, attribute_miner, roles }.reservation();
    // Only validate_work opens this exact pair during admission. A
    // complete saved approval or fault always needs a fresh reservation.
    let prepaid = !attribute_miner && roles == [false; 2] && FOLD.with(|state| {
        state.borrow_mut().as_mut().and_then(|s| s.admission.as_mut())
            .is_some_and(|paid| paid.take(&[Step::Enrollments(count), Step::Miner]))
    });
    if !prepaid {
        reserve(|| plan.steps.clone().try_fold(0u64, |n, step| n.checked_add(step.checks()?).ok_or_else(invalid)))?;
    }
    let _guard = Guard;
    FOLD.with(|state| {
        let mut slot = state.borrow_mut();
        let active = slot.as_mut().ok_or_else(invalid)?;
        active.review = Some(plan);
        Ok::<_, io::Error>(())
    })?;
    let result = verify()?;
    FOLD.with(|state| {
        let mut slot = state.borrow_mut();
        let active = slot.as_mut().ok_or_else(invalid)?;
        if active.exceeded || active.review.as_mut().is_none_or(|plan| plan.steps.next().is_some()) {
            active.exceeded = true;
            return Err(invalid());
        }
        Ok(result)
    })
}

pub(crate) fn work<T>(count: usize, verify: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    retained(count, false, || [false; 2], verify)
}

pub(crate) fn approved<T>(count: usize, verify: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    retained(count, false, || [true; 2], verify)
}

pub(crate) fn fault<T>(
    count: usize,
    signed_roles: impl FnOnce() -> [bool; 2],
    verify: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    retained(count, true, signed_roles, verify)
}

pub(crate) fn enrollments(count: usize) -> io::Result<()> {
    Step::Enrollments(count).charge()
}

pub(crate) fn miner() -> io::Result<()> {
    Step::Miner.charge()
}

pub(crate) fn approval(role: ReviewRoleV1) -> io::Result<()> {
    Step::Approval(role).charge()
}
