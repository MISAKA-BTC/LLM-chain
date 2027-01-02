//! Account allocation uses the virtual UTXO set under its existing guard and the
//! exact diff from that set to the selected parent. A sibling's lock cannot
//! create or remove a right on the candidate branch.
use super::*;
use crate::model::stores::utxo_set::DbUtxoSetStore;
use kaspa_consensus_core::{
    constants::EVM_HEADER_VERSION, evm::{EVM_CHAIN_ID, EvmExecutionHeader, EvmStateSnapshot}, palw_native_resource_v1::NativeCoverageV1, palw_state_v2::PalwChainStateV2,
    pq_accounts::registration_address, tx::TransactionOutpoint, utxo::utxo_view::ComposedUtxoView,
};
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub(super) type SelectedUtxos<'a, D> = ComposedUtxoView<&'a DbUtxoSetStore, D>;

pub(super) fn requested(ctx: &UtxoProcessingContext<'_>, state: &PalwChainStateV2) -> BTreeSet<[u8; 20]> {
    let Some(route) = state.kernel_route() else { return Default::default() };
    let network = BlockHash::from_bytes(route.header.policy.network_domain);
    ctx.pq_authority_carriers.iter().filter_map(|body| registration_address(network, body)).collect()
}

pub(super) fn exclude_accounts(vacant: &mut BTreeSet<[u8; 20]>, snapshot: &EvmStateSnapshot) {
    if vacant.is_empty() {
        return;
    }
    for account in &snapshot.accounts {
        vacant.remove(&account.address.as_bytes());
        if vacant.is_empty() {
            break;
        }
    }
}

#[derive(Default)]
pub(super) struct DepositOwners(BTreeMap<[u8; 20], HashSet<TransactionOutpoint>>);

impl DepositOwners {
    fn add(&mut self, outpoint: TransactionOutpoint, entry: &UtxoEntry) {
        if let Some(lock) = deposit_lock_record(entry) {
            self.0.entry(lock.evm_address.as_bytes()).or_default().insert(outpoint);
        }
    }

    pub(super) fn apply(&mut self, diff: &impl ImmutableUtxoDiff) {
        for (outpoint, entry) in diff.removed() {
            if let Some(lock) = deposit_lock_record(entry) {
                let address = lock.evm_address.as_bytes();
                if let Some(locks) = self.0.get_mut(&address) {
                    locks.remove(outpoint);
                    if locks.is_empty() {
                        self.0.remove(&address);
                    }
                }
            }
        }
        for (outpoint, entry) in diff.added() {
            self.add(*outpoint, entry);
        }
    }

    fn exclude(&self, vacant: &mut BTreeSet<[u8; 20]>, parent: &impl ImmutableUtxoDiff, accepting: &impl ImmutableUtxoDiff) {
        vacant.retain(|addr| {
            !self
                .0
                .get(addr)
                .is_some_and(|locks| locks.iter().any(|id| !parent.removed().contains_key(id) && !parent.added().contains_key(id)))
        });
        for entry in parent.added().values().chain(accepting.added().values()) {
            if let Some(lock) = deposit_lock_record(entry) {
                vacant.remove(&lock.evm_address.as_bytes());
            }
        }
    }
}

// A row with a matching block key alone does not authenticate absence.
// The header version must actually commit to the selected execution.
fn check_occupancy_source(
    tip: BlockHash,
    daa: u64,
    header: &Header,
    execution: &EvmExecutionHeader,
) -> std::io::Result<()> {
    super::gc2_history_checked_v1::check_history_header_v1(header, tip)?;
    if header.version < EVM_HEADER_VERSION
        || header.daa_score != daa
        || execution.evm_chain_id != EVM_CHAIN_ID
        || header.evm_commitment_root != execution.commitment_root()
    {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "PQ occupancy differs from the selected execution"));
    }
    Ok(())
}

impl VirtualStateProcessor {
    pub(crate) fn pq_occupancy_source(&self, tip: BlockHash, daa: u64) -> std::io::Result<EvmExecutionHeader> {
        use crate::consensus::reader_store_io_error;
        if self.evm_activation_daa_score == u64::MAX || daa < self.evm_activation_daa_score {
            return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "PQ occupancy view is inactive"));
        }
        let header = self.headers_store.get_header(tip).map_err(reader_store_io_error)?;
        let execution = self.evm_header_store.get(tip).map_err(reader_store_io_error)?;
        check_occupancy_source(tip, daa, &header, &execution)?;
        Ok(execution)
    }

    /// Inspect both the selected UTXO set and newly merged virtual locks.
    /// The same live index and read guard as the candidate path bind the diff.
    pub(crate) fn paid_pq_deposit_locked(
        &self,
        stores: &VirtualStores,
        state: &VirtualState,
        address: [u8; 20],
        allow_cold_scan: bool,
    ) -> std::io::Result<bool> {
        let mut vacant = BTreeSet::from([address]);
        let selected = (&stores.utxo_set).compose(state.utxo_diff.as_reversed());
        if !allow_cold_scan {
            // An external account query must not initiate a full UTXO scan.
            let cache = self.pq_deposit_owners.lock();
            let index = cache.as_ref().ok_or_else(|| std::io::Error::other("PQ deposit index unavailable"))?;
            let (_, parent) = selected.parts();
            index.exclude(&mut vacant, parent, &state.utxo_diff);
            return Ok(vacant.is_empty());
        }
        self.exclude_pq_deposits(&mut vacant, &selected, &state.utxo_diff)
            .map_err(|e| std::io::Error::other(format!("PQ deposit read unavailable: {e:?}")))?;
        Ok(vacant.is_empty())
    }

    pub(super) fn exclude_pq_deposits<D: ImmutableUtxoDiff>(
        &self,
        vacant: &mut BTreeSet<[u8; 20]>,
        view: &SelectedUtxos<'_, D>,
        accepting: &UtxoDiff,
    ) -> Result<(), NativeCoverageV1> {
        let (base, parent) = view.parts();
        let mut cache = self.pq_deposit_owners.lock();
        if cache.is_none() {
            let mut owners = DepositOwners::default();
            for row in base.iterator() {
                if self.is_consensus_exiting.load(Ordering::Relaxed) {
                    return Err(NativeCoverageV1::unsupported::<Self>("PQ deposit rights", "shutdown during UTXO scan"));
                }
                let (outpoint, entry) =
                    row.map_err(|why| NativeCoverageV1::unsupported::<Self>("PQ deposit rights", &why.to_string()))?;
                owners.add(outpoint, &entry);
            }
            *cache = Some(owners);
        }
        cache.as_ref().unwrap().exclude(vacant, parent, accepting);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        evm::{EvmAccountSnapshot, EvmAddress},
        mldsa87_primitives::p2pkh_mldsa87_spk,
    };

    fn lock(id: u8, recipient: u8) -> (TransactionOutpoint, UtxoEntry) {
        let refund = p2pkh_mldsa87_spk(&[id; 64]);
        let script = kaspa_txscript::script_class::evm_deposit_lock_script([recipient; 20], 1234, 1, refund.script());
        (TransactionOutpoint::new(BlockHash::from_bytes([id; 64]), 0), UtxoEntry::new(10, script, 12, false))
    }

    #[test]
    fn pq_occupancy_requires_a_committing_header_and_the_selected_execution() {
        let execution = EvmExecutionHeader { evm_chain_id: EVM_CHAIN_ID, ..Default::default() };
        let mut header = Header::from_precomputed_hash(BlockHash::default(), vec![BlockHash::from_u64_word(1)]);
        header.daa_score = 7;
        header = header.with_evm_commitment(execution.commitment_root());
        assert!(check_occupancy_source(header.hash, 7, &header, &execution).is_err());
        header.version = EVM_HEADER_VERSION;
        header.finalize();
        let tip = header.hash;
        check_occupancy_source(tip, 7, &header, &execution).unwrap();
        assert!(check_occupancy_source(tip, 8, &header, &execution).is_err());
        let mut other = execution.clone();
        other.evm_number += 1;
        assert!(check_occupancy_source(tip, 7, &header, &other).is_err());
        let sibling = header.clone().with_evm_commitment(other.commitment_root());
        assert!(check_occupancy_source(tip, 7, &sibling, &other).is_err());
        other.evm_chain_id += 1;
        let foreign = header.with_evm_commitment(other.commitment_root());
        assert!(check_occupancy_source(foreign.hash, 7, &foreign, &other).is_err());
    }

    #[test]
    fn branch_overlay_preserves_other_locks_and_observes_replacements() {
        let mut owners = DepositOwners::default();
        let base = UtxoDiff::new([lock(1, 7), lock(2, 7), lock(3, 8)].into(), Default::default());
        owners.apply(&base);
        // The sibling removes both old locks at 7, replacing one of them with a lock at 9.
        let branch = UtxoDiff::new([lock(2, 9)].into(), [lock(1, 7), lock(2, 7)].into());
        let accepting = UtxoDiff::new([lock(4, 10)].into(), [lock(3, 8)].into());
        let candidates = BTreeSet::from([[7; 20], [8; 20], [9; 20], [10; 20], [11; 20]]);
        let mut vacant = candidates.clone();
        owners.exclude(&mut vacant, &branch, &accepting);
        assert_eq!(vacant, BTreeSet::from([[7; 20], [11; 20]]));
        // On the original branch spending only the first lock cannot vacate 7.
        let mut sibling = candidates.clone();
        owners.exclude(&mut sibling, &UtxoDiff::new(Default::default(), [lock(1, 7)].into()), &UtxoDiff::default());
        assert!(!sibling.contains(&[7; 20]));
        // Advancing the base and rolling back recover the same occupied set.
        owners.apply(&branch);
        owners.apply(&branch.as_reversed());
        let mut original = candidates;
        let empty = UtxoDiff::default();
        owners.exclude(&mut original, &empty, &empty);
        assert_eq!(original, BTreeSet::from([[9; 20], [10; 20], [11; 20]]));
    }

    #[test]
    fn empty_balance_accounts_and_distinct_parent_child_snapshots_still_reserve_addresses() {
        let snapshot = |ids: &[u8]| EvmStateSnapshot {
            accounts: ids
                .iter()
                .map(|id| EvmAccountSnapshot { address: EvmAddress::from_bytes([*id; 20]), ..Default::default() })
                .collect(),
        };
        let mut vacant = BTreeSet::from([[1; 20], [2; 20], [3; 20], [4; 20]]);
        exclude_accounts(&mut vacant, &snapshot(&[3, 1]));
        exclude_accounts(&mut vacant, &snapshot(&[2, 3]));
        assert_eq!(vacant, BTreeSet::from([[4; 20]]));
    }
}
