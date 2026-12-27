//! Parity against the real persisted codec; no synthetic substitute codec.
use super::*;
use kaspa_consensus_core::{
    subnets::SubnetworkId,
    tx::{ScriptPublicKey, TransactionOutpoint},
};
use kaspa_database::{create_temp_db, prelude::ConnBuilder};

fn transaction(seed: u64, long: bool) -> Transaction {
    let mut tx = Transaction::new_with_mass(
        0x1234,
        vec![TransactionInput::new(
            TransactionOutpoint::new(BlockHash::from_u64_word(seed), 123),
            vec![7; if long { 7226 } else { 0 }],
            0xfedcba9876543210,
            251,
        )],
        vec![TransactionOutput::new(0xabcde, ScriptPublicKey::from_vec(0x1234, vec![3; if long { 8192 } else { 69 }]))],
        0x123456789abcdef0,
        SubnetworkId::from_byte(0xab),
        12345,
        vec![11; if long { 4 << 20 } else { 3 }],
        0x123456,
    );
    // The old getter serves the stored cached ID, even if a local test/body
    // writer deliberately made it stale. Projection must not recompute it.
    tx.payload.push(9);
    assert!(!tx.id_is_current());
    tx
}

#[test]
fn stored_codec_projection_matches_empty_long_nested_and_stale_cached_ids() {
    for txs in [vec![], vec![transaction(1, true)], vec![transaction(2, false), transaction(3, true), transaction(4, false)]] {
        let encoded = bincode::serialize(&BlockBody(txs.clone().into())).unwrap();
        let decoded: BlockBody = bincode::deserialize(&encoded).unwrap();
        let mut ids = Vec::new();
        assert_eq!(tx_id_projection::scan_ids(&encoded, |raw| ids.push(BlockHash::from_bytes(*raw))).unwrap(), txs.len());
        assert_eq!(ids, decoded.0.iter().map(Transaction::id).collect::<Vec<_>>());
        for n in [0, 1, encoded.len() / 2, encoded.len() - 1] {
            assert!(tx_id_projection::scan_ids(&encoded[..n], |_| {}).is_err());
        }
    }
}

#[test]
fn cold_projection_does_not_populate_body_cache_and_warm_ids_are_identical() {
    let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
    let cold = DbBlockTransactionsStore::new(db.clone(), CachePolicy::Count(0));
    let warm = DbBlockTransactionsStore::new(db, CachePolicy::Count(4));
    let hash = BlockHash::from_u64_word(999);
    let transactions = vec![transaction(1, true), transaction(2, false)];
    let expected = transactions.iter().map(Transaction::id).collect::<Vec<_>>();
    cold.insert(hash, transactions.into()).unwrap();
    assert!(cold.access.read_from_cache(hash).is_none());
    let projected = cold.rpc_transaction_ids_v1(hash).unwrap();
    assert_eq!(projected.ids, expected);
    assert!(projected.memory.is_some());
    assert!(cold.access.read_from_cache(hash).is_none(), "ID projection must not materialize/cache the cold UTXO body");
    let full = warm.get(hash).unwrap();
    assert!(warm.access.read_from_cache(hash).is_some());
    assert_eq!(warm.rpc_transaction_ids_v1(hash).unwrap().ids, projected.ids);
    assert_eq!(full.iter().map(Transaction::id).collect::<Vec<_>>(), expected);
}

#[test]
fn malformed_row_is_a_store_error_and_missing_is_not_an_empty_body() {
    let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
    let store = DbBlockTransactionsStore::new(db.clone(), CachePolicy::Count(0));
    let hash = BlockHash::from_u64_word(123);
    assert!(matches!(store.rpc_transaction_ids_v1(hash), Err(StoreError::KeyNotFound(_))));
    let prefix: Vec<u8> = DatabaseStorePrefixes::BlockTransactions.into();
    let key = kaspa_database::prelude::DbKey::new(&prefix, hash);
    db.put(key, u64::MAX.to_le_bytes()).unwrap();
    assert!(matches!(store.rpc_transaction_ids_v1(hash), Err(StoreError::DataInconsistency(_))));
}

#[test]
fn trailing_bytes_match_real_default_bincode_and_both_store_paths() {
    let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
    let txs = vec![transaction(7, false), transaction(8, false)];
    let mut bytes = bincode::serialize(&BlockBody(txs.into())).unwrap();
    bytes.extend([0xff; 1024]);
    // This is the actual configuration CachedDbAccess::read uses, rather
    // than DefaultOptions::new(), whose trailing-byte policy is different.
    let decoded: BlockBody = bincode::deserialize(&bytes).unwrap();
    let expected = decoded.0.iter().map(Transaction::id).collect::<Vec<_>>();
    let hash = BlockHash::from_u64_word(456);
    let prefix: Vec<u8> = DatabaseStorePrefixes::BlockTransactions.into();
    db.put(kaspa_database::prelude::DbKey::new(&prefix, hash), &bytes).unwrap();
    let cold = DbBlockTransactionsStore::new(db.clone(), CachePolicy::Count(0));
    let warm = DbBlockTransactionsStore::new(db, CachePolicy::Count(4));
    assert_eq!(cold.rpc_transaction_ids_v1(hash).unwrap().ids, expected);
    assert_eq!(warm.get(hash).unwrap().iter().map(Transaction::id).collect::<Vec<_>>(), expected);
    assert_eq!(warm.rpc_transaction_ids_v1(hash).unwrap().ids, expected);
}

#[test]
fn packed_inventory_row_recovers_after_refusal_but_never_accepts_bad_digest() {
    use crate::model::stores::gc2_bootstrap::recovery::availability::{Wait, completed};
    let block = BlockHash::from_u64_word(405);
    let key = kaspa_database::prelude::DbKey::new(&[DatabaseStorePrefixes::BlockTransactions as u8], block);
    let txs = (1..=30).map(|n| transaction(n, false)).collect::<Vec<_>>();
    let original = bincode::serialize(&BlockBody(txs.into())).unwrap();
    verify_body_row(key.as_ref(), &original, false).unwrap();
    let mut packed = cold::pack(block, &original).unwrap();
    let denied = cold::verify_body_with(key.as_ref(), &packed, true, |n| {
        assert!(n > original.len() as u64);
        Err(StoreError::LocalResourceUnavailable("held".into()))
    }).map_err(completed).unwrap_err();
    assert_eq!(Wait::classify(&denied), Some(Wait::Memory));
    let verify = |bytes: &[u8]| verify_body_row(key.as_ref(), bytes, true).map_err(completed);
    verify(&packed).unwrap();
    packed[12] ^= 1;
    for _ in 0..2 {
        let error = verify(&packed).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(Wait::classify(&error), None);
    }
}

#[test]
fn retained_body_reopens_with_exact_projection_and_original_replay_meter() {
    let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
    let writer = DbBlockTransactionsStore::new(db.clone(), CachePolicy::Count(2)).with_body_packing(true);
    let reader = DbBlockTransactionsStore::new(db.clone(), CachePolicy::Empty);
    let block = BlockHash::from_u64_word(404);
    let txs = (1..=30).map(|n| transaction(n, false)).collect::<Vec<_>>();
    let original = bincode::serialize(&BlockBody(txs.clone().into())).unwrap();
    let ids = txs.iter().map(Transaction::id).collect::<Vec<_>>();
    let mut batch = WriteBatch::default();
    writer.insert_batch(&mut batch, block, txs.into()).unwrap();
    db.write(batch).unwrap();
    let key = kaspa_database::prelude::DbKey::new(&[DatabaseStorePrefixes::BlockTransactions as u8], block);
    let packed = db.get(&key).unwrap().unwrap();
    assert!(packed.len() + 128 <= original.len());
    assert!(verify_body_row(key.as_ref(), &packed, false).is_err());
    verify_body_row(key.as_ref(), &packed, true).unwrap();
    assert_eq!(reader.rpc_transaction_ids_v1(block).unwrap().ids, ids);
    assert_eq!(writer.rpc_transaction_ids_v1(block).unwrap().ids, ids);
    assert_eq!(bincode::serialize(&BlockBody(reader.get(block).unwrap())).unwrap(), original);
    assert!(reader.archive_transaction_with_limits_v2(block, 0, packed.len() as u64, u64::MAX).unwrap().is_err());
    assert!(cold::decode(BlockHash::from_u64_word(405), &packed).is_err());
    for position in [8, 12, packed.len()-1] {
        let mut changed = packed.clone();
        changed[position] ^= 1;
        assert!(cold::decode(block, &changed).is_err());
    }
    let mut trailing = packed.clone();
    trailing.extend_from_slice(&packed);
    assert!(cold::decode(block, &trailing).is_err());
    assert!(cold::decode(block, &packed[..packed.len()-1]).is_err());
    assert!(cold::pack(block, &vec![1; cold::MAX+1]).is_none());
}

#[test]
fn body_sweep_stops_before_replacement_and_resumes_across_mixed_rows() {
    use kaspa_database::prelude::DbKey;
    let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
    let plain = DbBlockTransactionsStore::new(db.clone(), CachePolicy::Empty);
    let packed = plain.clone_with_new_cache(CachePolicy::Empty).with_body_packing(true);
    let id = |i| BlockHash::from_bytes([i; 64]);
    let key = |i| DbKey::new(&[DatabaseStorePrefixes::BlockTransactions as u8], id(i));
    for i in 1..=6 {
        let txs = (1..=20).map(|n| transaction(n, false)).collect::<Vec<_>>();
        plain.insert(id(i), txs.into()).unwrap();
        db.put(DbKey::new(&[DatabaseStorePrefixes::Gc2AcceptedLinksV1 as u8], id(i)), [1]).unwrap();
    }
    let before = db.get(key(1)).unwrap().unwrap();
    let mut sweep = BodySweep::default();
    let mut checks = 0;
    assert!(packed.compact_bodies(&mut sweep, || {
        checks += 1;
        if checks == 6 { Err(StoreError::LocalResourceUnavailable("import changed".to_string())) } else { Ok(()) }
    }).is_err());
    assert_eq!(sweep.rewritten, 0);
    assert_eq!(db.get(key(1)).unwrap().unwrap(), before);
    packed.compact_bodies(&mut sweep, || Ok(())).unwrap();
    assert_eq!(sweep.rewritten, 4);
    assert!(!sweep.complete);
    let mut restart = BodySweep::default();
    packed.compact_bodies(&mut restart, || Ok(())).unwrap();
    packed.compact_bodies(&mut restart, || Ok(())).unwrap();
    assert!(restart.complete);
    assert_eq!(restart.rewritten, 2);
    for i in 1..=6 {
        assert_eq!(bincode::serialize(&BlockBody(plain.get(id(i)).unwrap())).unwrap(), before);
    }
}

#[test]
fn body_sweep_revisits_deferred_appends_without_starving_late_keys() {
    use kaspa_consensus_core::api::ChainHistoryScopeV1;
    use kaspa_database::prelude::DbKey;
    let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
    let raw = DbBlockTransactionsStore::new(db.clone(), CachePolicy::Empty);
    let packed = raw.clone_with_new_cache(CachePolicy::Empty).with_body_packing(true);
    let id = |i| BlockHash::from_bytes([i; 64]);
    let scope = |epoch, point| ChainHistoryScopeV1 { import_epoch: epoch, pruning_point: id(point) };
    let append = |i| {
        raw.insert(id(i), (1..=20).map(|n| transaction(n, false)).collect::<Vec<_>>().into()).unwrap();
        db.put(DbKey::new(&[DatabaseStorePrefixes::Gc2AcceptedLinksV1 as u8], id(i)), [1]).unwrap();
    };
    for i in 2..=7 { append(i); }
    let mut cursor = BodySweep::default();
    cursor.begin_page(scope(2, 2));
    packed.compact_bodies(&mut cursor, || Ok(())).unwrap();
    append(1);
    cursor.begin_page(scope(2, 3));
    packed.compact_bodies(&mut cursor, || Ok(())).unwrap();
    assert_eq!((cursor.complete, cursor.passes, cursor.rewritten), (true, 1, 6));
    cursor.begin_page(scope(2, 3));
    assert!(!cursor.complete);
    let busy = || Err(StoreError::LocalResourceUnavailable("capacity".into()));
    assert!(packed.compact_bodies(&mut cursor, busy).is_err());
    assert_eq!((cursor.passes, cursor.rewritten), (1, 6));
    packed.compact_bodies(&mut cursor, || Ok(())).unwrap();
    assert_eq!(cursor.rewritten, 7);
    cursor.begin_page(scope(3, 3));
    packed.compact_bodies(&mut cursor, || Ok(())).unwrap();
    assert!(!cursor.complete);
    packed.compact_bodies(&mut cursor, || Ok(())).unwrap();
    cursor.begin_page(scope(3, 3));
    assert_eq!((cursor.complete, cursor.passes, cursor.rewritten), (true, 2, 7));
}
