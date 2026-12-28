//! A pinned execution header does not establish local availability of the
//! executor seed. Check both actual serving points before opening a verified
//! owner or retiring its predecessor. Runs with processors still stopped.
use super::Consensus;
use crate::model::stores::gc2_bootstrap::recovery::availability::completed;
use crate::model::stores::{headers::HeaderStoreReader, pruning::PruningStoreReader};
use kaspa_consensus_core::BlockHash;
use std::io;

fn invalid(reason: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.to_string())
}

pub(super) fn check(c: &Consensus) -> io::Result<()> {
    let (generation, tip, _) = c.checked_sink_io_v1()?;
    let served = c.pruning_point_store.read().pruning_point().map_err(completed)?;
    let mut previous = None;
    for block in [tip, served] {
        if previous == Some(block) {
            continue;
        }
        previous = Some(block);
        let header = c.storage.headers_store.get_header(block).map_err(completed)?;
        if header.hash != block || kaspa_consensus_core::hashing::header::hash(&header) != block {
            return Err(invalid("GC2 recovery executable point header mismatch"));
        }
        // Genesis is the pre-execution anchor, including a DAA-zero activation.
        if block != c.config.params.genesis.hash && c.config.params.is_evm_active(header.daa_score) {
            #[cfg(not(feature = "evm"))]
            return Err(io::Error::new(io::ErrorKind::Unsupported, "GC2 recovery requires the active EVM executor"));
            #[cfg(feature = "evm")]
            active::verify(c, block, header.evm_commitment_root)?;
        }
    }
    if c.lkg_virtual_state.load_versioned().0 != generation || c.pruning_point_store.read().pruning_point().map_err(completed)? != served
    {
        return Err(crate::model::stores::gc2_bootstrap::recovery::availability::generation_changed(
            "GC2 executable state changed during verification",
        ));
    }
    Ok(())
}

#[cfg(feature = "evm")]
mod active {
    use super::*;
    use crate::model::stores::evm::{
        EvmCodeStoreReader, EvmHeaderStoreReader, EvmStateCheckpointStoreReader, EvmStateDiffStoreReader, EvmStateStoreReader,
    };
    use kaspa_consensus_core::evm::{EVM_EMPTY_CODE_HASH, EvmAccountSnapshot, EvmStateSnapshot};
    use kaspa_core::memory_budget::{MemoryClass, MemoryLease, global_memory_budget};
    use kaspa_database::prelude::StoreResultExt;
    use kaspa_hashes::EvmH256;
    use kaspa_utils::mem_size::MemSizeEstimator;
    use std::{cell::RefCell, mem::size_of};

    // Same numeric ceiling as the snapshot transport, applied here to
    // decoded inputs too. Resource exhaustion is a local recovery hold.
    const LIMIT: usize = 256 << 20;
    const STEP: usize = 1 << 20;
    #[derive(Default)]
    struct Budget {
        used: usize,
        leases: Vec<MemoryLease>,
    }
    impl Budget {
        fn charge(&mut self, bytes: usize) -> io::Result<()> {
            let total = self.used.checked_add(bytes).filter(|v| *v <= LIMIT)
                .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "GC2 EVM recovery exceeds snapshot ceiling"))?;
            while self.leases.len() * STEP < total {
                // Include native execution, trie and reconstruction scratch.
                self.leases.push(
                    global_memory_budget()
                        .try_reserve(MemoryClass::Snapshot, (12 * STEP) as u64)
                        .map_err(|e| io::Error::new(io::ErrorKind::OutOfMemory, e.to_string()))?,
                );
            }
            self.used = total;
            Ok(())
        }
    }
    fn verify_root(snapshot: &EvmStateSnapshot, expected: EvmH256) -> io::Result<()> {
        let db = kaspa_evm::snapshot::seed_cachedb(snapshot).map_err(invalid)?;
        if EvmH256::from_bytes(kaspa_evm::state::state_root(&db).0) != expected {
            return Err(invalid("GC2 EVM execution seed differs from committed root"));
        }
        Ok(())
    }

    pub(super) fn verify(c: &Consensus, block: BlockHash, commitment: BlockHash) -> io::Result<()> {
        let s = &c.storage;
        let execution = s.evm_header_store.get(block).map_err(completed)?;
        if execution.commitment_root() != commitment {
            return Err(invalid("GC2 EVM header differs from L1"));
        }
        let expected = execution.state_root;
        // Bound the one in-flight DB row and its decoding before the
        // incremental leases for retained inputs. Recovery pages limit an
        // individual value to 128 MiB. No all-history vector of snapshots.
        let _read = global_memory_budget()
            .try_reserve(MemoryClass::Snapshot, 384 << 20)
            .map_err(|e| io::Error::new(io::ErrorKind::OutOfMemory, e.to_string()))?;
        let mut found = false;
        {
            let mut budget = Budget::default();
            if let Some(snapshot) = s.evm_state_store.get(block).optional().map_err(completed)? {
                budget.charge(snapshot.estimate_mem_bytes())?;
                verify_root(&snapshot, expected)?;
                found = true;
            }
        }
        // Verify a matching flat seed even if an intact 206 row shadows it.
        if let Some(ptr) = s.evm_latest_state_ptr_store.read().get().map_err(completed)?
            && ptr.canonical_head == block
        {
            if ptr.state_root != expected || s.evm_block_state_root_store.get(block).map_err(completed)? != Some(expected) {
                return Err(invalid("GC2 EVM flat head root mismatch"));
            }
            let mut budget = Budget::default();
            let mut accounts = Vec::new();
            for item in s.evm_flat_account_store.iter() {
                let (addr, account) = item.map_err(completed)?;
                let code = if account.core.code_hash == EVM_EMPTY_CODE_HASH {
                    Vec::new()
                } else {
                    s.evm_code_store
                        .get(account.core.code_hash)
                        .map_err(completed)?
                        .ok_or_else(|| invalid("GC2 EVM flat account code absent"))?
                };
                budget.charge(
                    account.estimate_mem_bytes().saturating_add(code.capacity()).saturating_add(size_of::<EvmAccountSnapshot>()),
                )?;
                accounts.try_reserve(1).map_err(|e| io::Error::new(io::ErrorKind::OutOfMemory, e))?;
                accounts.push(account.to_snapshot(addr, code));
            }
            verify_root(&EvmStateSnapshot { accounts }, expected)?;
            found = true;
        }
        if found {
            return Ok(());
        }
        // The retired-206 backend uses the ordinary bounded parent walk.
        // Charge the entire retained diff set and every resolved code copy.
        let budget = RefCell::new(Budget::default());
        // The shared reconstruction walker formats backend errors. Keep
        // the typed input failure here so admission denial stays retryable.
        let failure = RefCell::new(None);
        let remember = |error: io::Error| {
            let kind = error.kind();
            failure.replace(Some(error));
            io::Error::from(kind)
        };
        let (seed, diffs) = crate::processes::evm::gather_reconstruction_inputs::<io::Error>(
            block,
            |id| (|| {
                let cp = s.evm_state_checkpoint_store.get(id).map_err(completed)?;
                if let Some(row) = &cp {
                    let head = s.evm_header_store.get(id).map_err(completed)?;
                    if row.block != id || row.state_root != head.state_root || row.evm_number != head.evm_number {
                        return Err(invalid("GC2 EVM checkpoint identity mismatch"));
                    }
                    budget.borrow_mut().charge(row.estimate_mem_bytes())?;
                }
                Ok(cp)
            })().map_err(&remember),
            |id| (|| {
                let diff = s.evm_state_diff_store.get(id).map_err(completed)?;
                if let Some(row) = &diff {
                    if row.block != id || row.parent == id {
                        return Err(invalid("GC2 EVM diff identity mismatch"));
                    }
                    budget.borrow_mut().charge(row.estimate_mem_bytes())?;
                }
                Ok(diff)
            })().map_err(&remember),
            |id| s.headers_store.get_compact_header_data(id)
                .map(|header| !c.config.params.is_evm_active(header.daa_score))
                .map_err(completed).map_err(&remember),
        )
        .map_err(|e| failure.take().unwrap_or_else(|| invalid(e)))?;
        let mut fault = None;
        let reconstructed = kaspa_evm::reconstruct::reconstruct_evm_state(
            &seed,
            &diffs,
            |key| {
                if fault.is_some() {
                    return None;
                }
                match s.evm_code_store.get(*key).map_err(completed).and_then(|code| {
                    if let Some(bytes) = &code {
                        budget.borrow_mut().charge(bytes.capacity())?;
                    }
                    Ok(code)
                }) {
                    Ok(code) => code,
                    Err(error) => {
                        fault = Some(error);
                        None
                    }
                }
            },
            expected,
        );
        if let Some(e) = fault {
            return Err(e);
        }
        reconstructed.map_err(invalid)?;
        Ok(())
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn executable_state_is_checked_even_with_a_valid_execution_header() {
            let snapshot = EvmStateSnapshot::default();
            let db = kaspa_evm::snapshot::seed_cachedb(&snapshot).unwrap();
            let mut root = kaspa_evm::state::state_root(&db).0;
            verify_root(&snapshot, EvmH256::from_bytes(root)).unwrap();
            root[4] ^= 1;
            assert!(verify_root(&snapshot, EvmH256::from_bytes(root)).is_err());
        }
        #[test]
        fn decoded_state_and_replay_share_a_checked_limit() {
            let mut budget = Budget::default();
            assert!(budget.charge(LIMIT + 1).is_err());
            assert_eq!(budget.used, 0);
            budget.used = 1;
            assert!(budget.charge(usize::MAX).is_err());
            assert!(budget.leases.is_empty());
        }
    }
}
