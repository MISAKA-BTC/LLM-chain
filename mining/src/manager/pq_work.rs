//! Local PQ admission only. RPC and relay share one non-blocking set of
//! workers. No second waiting queue and no consensus or fee rule here.
use crate::evm_mempool::{EVM_MEMPOOL_MAX_TOTAL_BYTES, EVM_MEMPOOL_MAX_TXS, EvmMempoolError};
use kaspa_consensus_core::pq_accounts::{
    SpendContext,
    auth_limits::{MAX_PARALLEL, MAX_SCRATCH, Scheme},
};
use parking_lot::Mutex;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Checks {
    Ml,
    MlAndSlh,
    Falcon,
}

impl Checks {
    // The verifier checks both suites sequentially; reserve the larger
    // scratch allowance for the entire lease. These are caps, not fees.
    fn scratch(self) -> usize {
        match self {
            Self::Ml => Scheme::MlDsa87.scratch(),
            Self::MlAndSlh => Scheme::SlhShake256s.scratch().max(Scheme::MlDsa87.scratch()),
            Self::Falcon => Scheme::Falcon512.scratch(),
        }
    }

    fn for_context(context: &SpendContext) -> Self {
        if context.policy.require_both_for_spend {
            Self::MlAndSlh
        } else if context.falcon.is_some_and(|s| context.daa >= s.spend_from) {
            Self::Falcon
        } else {
            Self::Ml
        }
    }

    // Keep an ML, SLH and Falcon reservation separately. These count calls,
    // not equivalent verification time, gas, or a new resource table.
    fn units(self) -> [usize; 3] {
        match self {
            Self::Ml => [1, 0, 0],
            Self::MlAndSlh => [1, 1, 0],
            Self::Falcon => [0, 0, 1],
        }
    }
}

type Sender = [u8; 20];

#[derive(Default)]
struct Active {
    senders: HashMap<Sender, (Checks, usize)>,
    units: [usize; 3],
    scratch: usize,
    bytes: usize,
}

pub(super) struct Work {
    active: Mutex<Active>,
    workers: usize,
}

impl Default for Work {
    fn default() -> Self {
        Self::new(std::thread::available_parallelism().map_or(1, |size| size.get()))
    }
}

impl Work {
    fn new(workers: usize) -> Self {
        Self { active: Mutex::default(), workers: workers.clamp(1, EVM_MEMPOOL_MAX_TXS.min(MAX_PARALLEL)) }
    }

    pub(super) fn begin(&self, context: &SpendContext, bytes: usize) -> Result<Lease<'_>, EvmMempoolError> {
        self.reserve(context.sender, Checks::for_context(context), bytes)
    }

    fn reserve(&self, sender: Sender, checks: Checks, bytes: usize) -> Result<Lease<'_>, EvmMempoolError> {
        let mut active = self.active.lock();
        let cost = checks.units();
        if active.senders.contains_key(&sender)
            || active.senders.len() >= self.workers
            || checks.scratch() > MAX_SCRATCH - active.scratch
            || bytes > EVM_MEMPOOL_MAX_TOTAL_BYTES - active.bytes
            || active.units.iter().zip(cost).any(|(n, need)| *n + need > self.workers)
        {
            return Err(EvmMempoolError::StateUnavailable("local PQ verification capacity busy".into()));
        }
        active.senders.insert(sender, (checks, bytes));
        active.bytes += bytes;
        active.scratch += checks.scratch();
        for (n, need) in active.units.iter_mut().zip(cost) {
            *n += need;
        }
        Ok(Lease { work: self, sender })
    }
}

// A failed signature, changed view, duplicate or pool refusal releases the
// same reservation. The lock is never held across verification or insertion.
pub(super) struct Lease<'a> {
    work: &'a Work,
    sender: Sender,
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let mut active = self.work.active.lock();
        let (checks, bytes) = active.senders.remove(&self.sender).expect("one live lease per PQ sender");
        active.bytes -= bytes;
        active.scratch -= checks.scratch();
        for (n, need) in active.units.iter_mut().zip(checks.units()) {
            *n -= need;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_heavy_local_verifications_fill_the_scratch_limit_without_adding_a_queue() {
        let work = Work::new(usize::MAX);
        let leases = [1, 2, 3, 4].map(|n| work.reserve([n; 20], Checks::MlAndSlh, 1).unwrap());
        assert_eq!(work.active.lock().scratch, 16 << 20);
        assert!(matches!(work.reserve([5; 20], Checks::Falcon, 1), Err(EvmMempoolError::StateUnavailable(_))));
        drop(leases);
        assert_eq!(work.active.lock().scratch, 0);
        assert!(work.reserve([5; 20], Checks::Falcon, 1).is_ok());
    }

    #[test]
    fn sender_and_global_work_are_reserved_before_checks_and_released_on_error() {
        let work = Work::new(2);
        let first = work.reserve([1; 20], Checks::MlAndSlh, 100).unwrap();
        assert!(matches!(work.reserve([1; 20], Checks::Ml, 1), Err(EvmMempoolError::StateUnavailable(_))));
        assert!(work.reserve([2; 20], Checks::Falcon, EVM_MEMPOOL_MAX_TOTAL_BYTES - 99).is_err());
        let second = work.reserve([2; 20], Checks::Falcon, 10).unwrap();
        assert_eq!(work.active.lock().units, [1, 1, 1]);
        assert!(work.reserve([3; 20], Checks::Ml, 1).is_err());
        drop(first);
        let refuse = || {
            let _lease = work.reserve([3; 20], Checks::Ml, 1)?;
            Err::<(), _>(EvmMempoolError::Inadmissible("refused".into()))
        };
        assert!(refuse().is_err());
        assert_eq!(work.active.lock().units, [0, 0, 1]);
        drop(second);
        assert_eq!(work.active.lock().bytes, 0);
        let _retry = work.reserve([3; 20], Checks::Ml, 1).unwrap();
    }
}
