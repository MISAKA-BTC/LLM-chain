//! The same immutable Final can be inspected first as a public window,
//! then as a full approval. Keep the owner and one current confirmer per view.
//! No address is dereferenced. The closure borrows the route for the full
//! lifetime of its slot, including unwind. A write requires leaving the scope.
use super::*;
use crate::pq_accounts::auth_limits::rechecks;
use std::cell::RefCell;

enum Evidence {
    Pair(MinimalProvisionalApprovalV1, [MinimalAllocationV1; 2]),
    Full(VerifiedMinimalApprovalV1),
}

impl Evidence {
    fn receipt(&self) -> &MinimalProvisionalApprovalV1 {
        match self {
            Self::Pair(receipt, _) => receipt,
            Self::Full(row) => row.receipt(),
        }
    }
}

struct Slot {
    route: *const PalwKernelRouteStateV1,
    evidence: Option<Evidence>,
    confirmer: Option<Evidence>,
}

// A confirmation may compare the parent and the current candidate. Each
// view gets its own evidence, including when the state roots happen to match.
thread_local! {
    static CURRENT: RefCell<[Option<Slot>; 2]> = const { RefCell::new([None, None]) };
}

struct Guard(usize);
impl Drop for Guard {
    fn drop(&mut self) {
        CURRENT.with(|slots| {
            slots.borrow_mut()[self.0] = None;
        });
    }
}

impl PalwChainStateV2 {
    /// Run one synchronous operation against this immutable selected state.
    /// Nested readers share its ceiling. A different state misses the slot.
    pub fn with_final_reads<T>(&self, read: impl FnOnce() -> T) -> T {
        let _operation = rechecks::operation();
        let Some(route) = self.kernel_route.as_ref() else { return read() };
        with_route_reads(route, read)
    }
}

/// Route-only settlement readers can share a checked pair and its window
/// only while borrowing the exact same route. Deeper views run uncached.
pub(in crate::palw_state_v2) fn with_route_reads<T>(route: &PalwKernelRouteStateV1, read: impl FnOnce() -> T) -> T {
    if !rechecks::in_operation() {
        return read();
    }
    let _guard = CURRENT.with(|slots| {
        let mut slots = slots.borrow_mut();
        if slots.iter().flatten().any(|slot| std::ptr::eq(slot.route, route)) {
            return None;
        }
        let index = slots.iter().position(Option::is_none)?;
        slots[index] = Some(Slot { route, evidence: None, confirmer: None });
        Some(Guard(index))
    });
    read()
}

fn access<T>(route: &PalwKernelRouteStateV1, claim: Hash64, f: impl FnOnce(&mut Option<Evidence>) -> Option<T>) -> Option<T> {
    if !rechecks::in_operation() {
        return None;
    }
    CURRENT.with(|slots| {
        let mut slots = slots.borrow_mut();
        let slot = slots.iter_mut().flatten().find(|slot| std::ptr::eq(slot.route, route))?;
        if slot.evidence.as_ref().is_none_or(|e| e.receipt().claim == claim) {
            return f(&mut slot.evidence);
        }
        // A confirmation list reopens the pair for the owner and its
        // public window. Advancing to a new confirmer retires its slot.
        if slot.confirmer.as_ref().is_some_and(|e| e.receipt().claim != claim) {
            slot.confirmer = None;
        }
        f(&mut slot.confirmer)
    })
}

pub(super) fn receipt(route: &PalwKernelRouteStateV1, claim: Hash64) -> Option<MinimalProvisionalApprovalV1> {
    access(route, claim, |slot| slot.as_ref().map(|row| *row.receipt()))
}

pub(super) fn verified(route: &PalwKernelRouteStateV1, claim: Hash64) -> Option<VerifiedMinimalApprovalV1> {
    access(route, claim, |slot| match slot.as_ref()? {
        Evidence::Full(verified) => Some(verified.clone()),
        Evidence::Pair(..) => None,
    })
}

pub(super) fn remember_pair(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
    receipt: MinimalProvisionalApprovalV1,
    allocations: [MinimalAllocationV1; 2],
) {
    if receipt.claim != claim {
        return;
    }
    let _ = access(route, claim, |slot| {
        if slot.is_none() {
            *slot = Some(Evidence::Pair(receipt, allocations));
        }
        Some(())
    });
}

pub(super) fn take_pair(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
    expected: &MinimalProvisionalApprovalV1,
) -> Option<[MinimalAllocationV1; 2]> {
    access(route, claim, |slot| {
        if !matches!(slot.as_ref(), Some(Evidence::Pair(receipt, _)) if receipt == expected) {
            return None;
        }
        let Evidence::Pair(_, allocations) = slot.take()? else { return None };
        Some(allocations)
    })
}

pub(super) fn remember_verified(route: &PalwKernelRouteStateV1, claim: Hash64, verified: &VerifiedMinimalApprovalV1) {
    if verified.receipt().claim != claim {
        return;
    }
    let _ = access(route, claim, |slot| {
        *slot = Some(Evidence::Full(verified.clone()));
        Some(())
    });
}
