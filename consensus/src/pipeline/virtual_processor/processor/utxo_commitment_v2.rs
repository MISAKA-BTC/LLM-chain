//! Versioned UTXO commitment migration. Rehash only when the accepting
//! context crosses the mapping boundary, using its exact selected-parent view.
use super::*;
use crate::model::stores::utxo_set::DbUtxoSetStore;
use kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1;
use kaspa_muhash::MuHashScheme;

/// Shared by incoming chunks and the independent scan of persisted rows.
/// Call from the existing consensus pool. Reuse one accumulator per fold
/// rather than allocating another multiset for every row.
pub(super) fn import_commitment<E: std::borrow::Borrow<UtxoEntry> + Sync>(
    rows: &[(TransactionOutpoint, E)],
    scheme: MuHashScheme,
) -> MuHash {
    let empty = || MuHash::new_with_scheme(scheme);
    rows.par_iter()
        .fold(empty, |mut sum, (point, entry)| {
            sum.add_utxo(point, entry.borrow());
            sum
        })
        .reduce_with(|mut left, right| {
            left.try_combine(&right).expect("one import mapping");
            left
        })
        .unwrap_or_else(empty)
}

impl VirtualStateProcessor {
    pub(in crate::pipeline::virtual_processor) fn utxo_commitment_scheme_at(&self, daa_score: u64) -> MuHashScheme {
        kaspa_consensus_core::config::params::utxo_commitment_scheme_at(self.utxo_commitment_v2, daa_score)
    }

    /// A legacy accumulator cannot be converted into the new mapping from
    /// its lanes alone. Stream the full composed set, including old unspent
    /// outputs. The caller holds the virtual guard that fixes `base` and `diff`.
    /// This also supports a reorg back across the boundary: neither direction
    /// changes an already committed parent's accumulator or header.
    pub(super) fn multiset_for_utxo_view_v2(
        &self,
        original: MuHash,
        base: &DbUtxoSetStore,
        diff: &impl ImmutableUtxoDiff,
        accepting_daa: u64,
    ) -> Result<MuHash, NativeCoverageV1> {
        let scheme = self.utxo_commitment_scheme_at(accepting_daa);
        if original.scheme() == scheme {
            return Ok(original);
        }
        let unavailable = |why: &str| NativeCoverageV1::unsupported::<Self>("UTXO commitment mapping transition", why);
        let mut rebuilt = MuHash::new_with_scheme(scheme);
        let mut source_check = original.empty_like();
        for row in base.iterator() {
            if self.is_consensus_exiting.load(Ordering::Relaxed) {
                return Err(unavailable("shutdown during full UTXO rehash"));
            }
            let (outpoint, entry) = row.map_err(|why| unavailable(&why.to_string()))?;
            // Added entries replace the base even when the diff also removes
            // that key, exactly like ComposedUtxoView::get.
            if diff.removed().contains_key(&outpoint) || diff.added().contains_key(&outpoint) {
                continue;
            }
            rebuilt.add_utxo(&outpoint, &entry);
            source_check.add_utxo(&outpoint, &entry);
        }
        for (outpoint, entry) in diff.added().iter() {
            if self.is_consensus_exiting.load(Ordering::Relaxed) {
                return Err(unavailable("shutdown during full UTXO rehash"));
            }
            rebuilt.add_utxo(outpoint, entry);
            source_check.add_utxo(outpoint, entry);
        }
        if source_check.finalize() != original.clone().finalize() {
            return Err(unavailable("selected-parent UTXO view does not reproduce its stored commitment"));
        }
        Ok(rebuilt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consensus::test_consensus::TestConsensus;
    use crate::model::stores::{
        utxo_multisets::{DbUtxoMultisetsStore, UtxoMultisetsStore, UtxoMultisetsStoreReader},
        utxo_set::UtxoSetStore,
    };
    use kaspa_consensus_core::{
        config::{
            ConfigBuilder,
            params::{ForkActivation, MAINNET_PARAMS},
        },
        mldsa87_primitives::p2pkh_mldsa87_spk,
        tx::{TransactionOutpoint, UtxoEntry},
    };
    use kaspa_database::{
        create_temp_db,
        prelude::{CachePolicy, ConnBuilder},
    };
    use kaspa_muhash::MuHashScheme::{LegacyV1, Shake256V2};

    fn row(id: u8, amount: u64, daa: u64) -> (TransactionOutpoint, UtxoEntry) {
        (
            TransactionOutpoint::new(kaspa_hashes::Hash64::from_bytes([id; 64]), 0),
            UtxoEntry::new(amount, p2pkh_mldsa87_spk(&[id; 64]), daa, false),
        )
    }

    fn commitment(rows: &[(TransactionOutpoint, UtxoEntry)], scheme: MuHashScheme) -> MuHash {
        let mut accumulator = MuHash::new_with_scheme(scheme);
        for (outpoint, entry) in rows {
            accumulator.add_utxo(outpoint, entry);
        }
        accumulator
    }

    #[test]
    fn import_commitment_matches_serial_across_persisted_chunk_boundaries() {
        let mut rows: Vec<_> = (0..=250u8).map(|n| row(n, 1000 + u64::from(n), 7)).collect();
        for scheme in [LegacyV1, Shake256V2] {
            let expected = commitment(&rows, scheme).finalize();
            for threads in [1, 2, 4] {
                let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
                let mut wire = MuHash::new_with_scheme(scheme);
                for part in rows.chunks(63) {
                    wire.combine(&pool.install(|| import_commitment(part, scheme)));
                }
                assert_eq!(wire.finalize(), expected);
                rows.reverse();
                let staged: Vec<_> = rows.iter().map(|(p, v)| (*p, Arc::new(v.clone()))).collect();
                assert_eq!(pool.install(|| import_commitment(&staged, scheme)).finalize(), expected);
            }
        }
    }

    #[test]
    fn utxo_commitment_v2_rehashes_old_unspent_rows_and_composed_reorg_views() {
        let config = ConfigBuilder::new(MAINNET_PARAMS)
            .edit_consensus_params(|params| params.utxo_commitment_v2 = Some(ForkActivation::new(10)))
            .build();
        let consensus = TestConsensus::new(&config);
        let processor = consensus.virtual_processor();
        let (_lifetime, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
        let mut base = DbUtxoSetStore::new(db.clone(), CachePolicy::Empty, b"utxo-v2-test".to_vec());
        let original_rows = vec![row(1, 11, 1), row(2, 22, 2), row(3, 33, 3)];
        base.write_many(&original_rows).unwrap();
        let replacement = row(3, 333, 4);
        let added = row(4, 44, 4);
        let diff = UtxoDiff::new(
            [replacement.clone(), added.clone()].into_iter().collect(),
            [original_rows[1].clone(), original_rows[2].clone()].into_iter().collect(),
        );
        let parent_rows = vec![original_rows[0].clone(), replacement, added];
        let parent_legacy = commitment(&parent_rows, LegacyV1);
        let legacy_bytes = parent_legacy.serialize_versioned();
        let before = processor.multiset_for_utxo_view_v2(parent_legacy.clone(), &base, &diff, 9).unwrap();
        assert_eq!(before.serialize_versioned(), legacy_bytes);

        let migrated = processor.multiset_for_utxo_view_v2(parent_legacy.clone(), &base, &diff, 10).unwrap();
        assert_eq!(migrated.scheme(), Shake256V2);
        assert_eq!(migrated.clone().finalize(), commitment(&parent_rows, Shake256V2).finalize());
        assert_ne!(migrated.clone().finalize(), parent_legacy.clone().finalize());
        assert_eq!(parent_legacy.serialize_versioned(), legacy_bytes, "the historical parent was not retagged or rewritten");

        // This is the reorg view: the live base has moved forward, but the
        // selected parent is reconstructed by reversing its UTXO delta.
        base.write_diff(&diff).unwrap();
        let old_parent = commitment(&original_rows, LegacyV1);
        let rebuilt = processor.multiset_for_utxo_view_v2(old_parent.clone(), &base, &diff.as_reversed(), 10).unwrap();
        assert_eq!(rebuilt.clone().finalize(), commitment(&original_rows, Shake256V2).finalize());
        let mut rolled_back = processor.multiset_for_utxo_view_v2(rebuilt, &base, &diff.as_reversed(), 9).unwrap();
        assert_eq!(rolled_back.scheme(), LegacyV1);
        assert_eq!(rolled_back.finalize(), old_parent.clone().finalize());

        // Read both formats back without an accumulator cache. The legacy
        // row and its commitment survive beside a new tagged row.
        let store = DbUtxoMultisetsStore::new(db, CachePolicy::Count(2));
        let old_key = kaspa_hashes::Hash64::from_bytes([7; 64]);
        let new_key = kaspa_hashes::Hash64::from_bytes([8; 64]);
        store.insert(old_key, old_parent.clone()).unwrap();
        store.insert(new_key, migrated.clone()).unwrap();
        let cold = store.clone_with_new_cache(CachePolicy::Empty);
        assert_eq!(cold.get(old_key).unwrap().serialize_versioned(), old_parent.serialize_versioned());
        assert_eq!(cold.get(new_key).unwrap().scheme(), Shake256V2);
        assert_eq!(cold.get(new_key).unwrap().finalize(), migrated.clone().finalize());

        // Missing local rows must stop migration before any committed state
        // changes; they must not produce a plausible partial V2 accumulator.
        base.clear().unwrap();
        assert!(processor.multiset_for_utxo_view_v2(parent_legacy, &base, &UtxoDiff::default(), 10).is_err());
    }
}
