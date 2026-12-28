//! Process-wide work slots. Only leaf verifiers take a slot, never a cache,
//! a signing operation, an AND wrapper or a batch awaiting child work.
//! A permit waits for local capacity and cannot change a consensus result.
use std::sync::{Condvar, Mutex};

pub const MAX_PARALLEL: usize = 4;
pub const MAX_SCRATCH: usize = 16 << 20;

#[derive(Clone, Copy)]
pub(super) enum Verifier {
    Falcon,
    Ml,
    Slh,
}
impl Verifier {
    fn bytes(self) -> usize {
        match self {
            Self::Falcon => 1 << 20,
            Self::Ml => 2 << 20,
            Self::Slh => 4 << 20,
        }
    }
}

#[derive(Default)]
struct Used {
    calls: usize,
    bytes: usize,
}
impl Used {
    fn take(&mut self, bytes: usize) -> bool {
        if self.calls == MAX_PARALLEL || bytes > MAX_SCRATCH - self.bytes {
            return false;
        }
        self.calls += 1;
        self.bytes += bytes;
        true
    }
    fn release(&mut self, bytes: usize) {
        self.bytes -= bytes;
        self.calls -= 1;
    }
}

static USED: Mutex<Used> = Mutex::new(Used { calls: 0, bytes: 0 });
static AVAILABLE: Condvar = Condvar::new();

struct Permit(usize);
impl Drop for Permit {
    fn drop(&mut self) {
        USED.lock().unwrap_or_else(|e| e.into_inner()).release(self.0);
        AVAILABLE.notify_one();
    }
}

#[inline(never)]
pub(super) fn with_slot(v: Verifier, verify: impl FnOnce() -> bool) -> bool {
    let bytes = v.bytes();
    let mut used = USED.lock().unwrap_or_else(|e| e.into_inner());
    while !used.take(bytes) {
        used = AVAILABLE.wait(used).unwrap_or_else(|e| e.into_inner());
    }
    drop(used);
    let _permit = Permit(bytes);
    verify()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_leaf_verifiers_share_both_inclusive_local_bounds() {
        let mut used = Used::default();
        for _ in 0..4 {
            assert!(used.take(Verifier::Slh.bytes()));
        }
        assert_eq!(used.bytes, MAX_SCRATCH);
        assert!(!used.take(Verifier::Falcon.bytes()));
        used.release(Verifier::Slh.bytes());
        assert!(!used.take(Verifier::Slh.bytes() + 1));
        assert!(used.take(Verifier::Ml.bytes()));
        assert!(!used.take(Verifier::Falcon.bytes()));
        assert_eq!(used.bytes, 14 << 20);
        assert_eq!(used.calls, 4);
    }
}
