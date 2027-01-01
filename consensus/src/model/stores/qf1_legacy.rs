//! Older receipts commit to the Original hash. The accepted Original names
//! the EXEC. Persist the two preimages once per hash, never a peer's summary,
//! derived permission, or a mutable copy of the contract's deadline.
//! Pre-native clocked fallback bodies use the same immutable physical keys.
//! They cannot replace an extent required by native consensus state.
use super::{DB, gc2_bootstrap::recovery::availability};
use kaspa_consensus_core::{
    BlockHash, BlockHashSet,
    block::{Block, BlockTransactionsV3},
    palw_native_resource_v1::{NativeDecodeErrorV1, reserve_native_pending_requests_v1},
    palw_tb1::verify_accepted_body,
    tx::Transaction,
};
use kaspa_database::registry::DatabaseStorePrefixes;
use rocksdb::{WriteBatch, WriteOptions};
use std::io;

const PREFIX: u8 = DatabaseStorePrefixes::Qf1LegacySourceV1 as u8;
// Preserve the old 4096 Original slots and allow a distinct EXEC for
// every one. A row must fit one framed recovery page, including its key.
pub(crate) const MAX_ROWS: usize = 8192;
const MAX_ROW: usize = (128 << 20) - 65 - 8;
const MAX_BYTES: u64 = 30_000_000_000;

fn bad(s: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s.to_string())
}
fn hold(s: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, s.to_string())
}
fn key(hash: BlockHash) -> [u8; 65] {
    let mut k = [PREFIX; 65];
    k[1..].copy_from_slice(hash.as_byte_slice());
    k
}
pub(crate) fn parse_key(k: &[u8]) -> io::Result<BlockHash> {
    let raw = k.strip_prefix(&[PREFIX]).ok_or_else(|| bad("foreign legacy Court key"))?;
    BlockHash::try_from_slice(raw).map_err(|_| bad("invalid legacy Court key"))
}
// Stored transaction IDs determine payment outpoints but are outside the
// header Merkle preimage. A damaged local record is not a missing source
// and must never be repaired silently while reopening accepted history.
pub(crate) fn verify_stored_body(block: &Block, expected: BlockHash) -> io::Result<()> {
    if block.is_header_only() || !block.transactions.iter().all(Transaction::id_is_current) {
        return Err(bad("empty stored body or stale transaction identifier"));
    }
    verify_accepted_body(block, expected).map_err(|e| match e {
        NativeDecodeErrorV1::Decode(()) => bad("stored body commitment mismatch"),
        NativeDecodeErrorV1::Resource(why) => availability::native(why),
    })
}

pub(crate) fn read(db: &DB, expected: BlockHash) -> io::Result<Option<Block>> {
    let Some(bytes) = db.get_pinned(key(expected)).map_err(availability::database)? else { return Ok(None) };
    if bytes.is_empty() || bytes.len() > MAX_ROW {
        return Err(bad("invalid legacy Court source length"));
    }
    BlockTransactionsV3::decode_court_source_v1(&bytes, expected).map(Some)
}

// All writes for one database, including pruning, hold the processor's
// inventory mutex. A crash or uncertain write requires a fresh physical scan.
#[derive(Default)]
pub(crate) struct Inventory(Option<(usize, u64)>, Option<u64>);
fn charge((rows, bytes): (usize, u64), len: usize) -> io::Result<(usize, u64)> {
    if len == 0 || len > MAX_ROW || rows >= MAX_ROWS {
        return Err(hold("legacy Court row capacity"));
    }
    let used = bytes.checked_add(65 + len as u64).filter(|n| *n <= MAX_BYTES).ok_or_else(|| hold("legacy Court byte capacity"))?;
    Ok((rows + 1, used))
}
fn scan(db: &DB, mut visit: impl FnMut(BlockHash, &[u8], &[u8]) -> io::Result<()>) -> io::Result<(usize, u64)> {
    let mut used = (0, 0);
    let mut iter = db.raw_iterator();
    iter.seek([PREFIX]);
    while let Some((k, v)) = iter.item() {
        if !k.starts_with(&[PREFIX]) {
            break;
        }
        let hash = parse_key(k)?;
        used = charge(used, v.len())?;
        visit(hash, k, v)?;
        iter.next();
    }
    iter.status().map_err(availability::database)?;
    Ok(used)
}
pub(crate) fn audit(db: &DB) -> io::Result<()> {
    scan(db, |_, _, _| Ok(())).map(|_| ())
}

impl Inventory {
    pub(crate) fn persist(&mut self, db: &DB, block: &Block, batch: WriteBatch) -> io::Result<()> {
        self.persist_bounded(db, block, batch, None)
    }

    // The old transient map charged the greater of native and encoded
    // length. Rebuild that charge from actual committed bytes on restart.
    // Shared preimages count once, including those held by legacy owners.
    pub(crate) fn persist_bounded(&mut self, db: &DB, block: &Block, mut batch: WriteBatch, stock: Option<u64>) -> io::Result<()> {
        use kaspa_consensus_core::palw_tb1::winner_clock::source_body_size;
        if stock.is_some() && self.1.is_none() {
            let mut total = 0u64;
            let used = scan(db, |id, _, raw| {
                let retained = BlockTransactionsV3::decode_court_source_v1(raw, id)?;
                total = total
                    .checked_add(source_body_size(&retained).ok_or_else(|| bad("invalid Court source size"))?)
                    .ok_or_else(|| hold("Court source stock overflow"))?;
                Ok(())
            })?;
            self.0 = Some(used);
            self.1 = Some(total);
        }
        let hash = block.hash();
        verify_stored_body(block, hash)?;
        let data = (block.header.as_ref(), block.transactions.as_ref());
        let len = borsh::object_length(&data).map_err(bad)?;
        let used = match self.0 {
            Some(u) => u,
            None => scan(db, |_, _, _| Ok(()))?,
        };
        let k = key(hash);
        let existing = db.get_pinned(k).map_err(availability::database)?;
        let next = if existing.is_some() { used } else { charge(used, len)? };
        let logical = if existing.is_some() {
            self.1
        } else {
            self.1
                .map(|prior| {
                    prior
                        .checked_add(source_body_size(block).ok_or_else(|| bad("invalid Court body size"))?)
                        .ok_or_else(|| hold("Court source stock overflow"))
                })
                .transpose()?
        };
        if existing.is_none() && stock.is_some_and(|limit| logical.is_none_or(|n| n > limit)) {
            return Err(hold("retained winner source capacity exhausted"));
        }
        if len > MAX_ROW {
            return Err(hold("oversize legacy Court body"));
        }
        let lease = reserve_native_pending_requests_v1(2 * len as u64 + 4096).map_err(availability::native)?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).map_err(|e| availability::Wait::Memory.error(e))?;
        borsh::to_writer(&mut bytes, &data).map_err(bad)?;
        if bytes.len() != len {
            return Err(bad("legacy Court body length changed"));
        }
        if let Some(old) = existing {
            if old.as_ref() != bytes.as_slice() {
                return Err(bad("conflicting retained legacy source"));
            }
        } else {
            batch.put(k, bytes);
        }
        if let Some(ticket) = &lease {
            ticket.materialized_v1();
        }
        let mut options = WriteOptions::default();
        options.set_sync(true);
        self.0 = None;
        self.1 = None;
        db.write_opt(batch, &options).map_err(availability::database)?;
        self.0 = Some(next);
        self.1 = logical;
        Ok(())
    }

    /// Caller supplies the complete union of both authenticated generations.
    /// No delete is executed if the scan or any preceding pin audit failed.
    pub(crate) fn sweep(&mut self, db: &DB, pins: &BlockHashSet) -> io::Result<()> {
        let mut batch = WriteBatch::default();
        let mut retained = (0, 0u64);
        scan(db, |hash, k, bytes| {
            if pins.contains(&hash) {
                retained.0 += 1;
                retained.1 += 65 + bytes.len() as u64;
            } else {
                batch.delete(k)
            }
            Ok(())
        })?;
        self.0 = None;
        if !batch.is_empty() {
            self.1 = None;
            db.write(batch).map_err(availability::database)?;
        }
        self.0 = Some(retained);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::config::genesis::{GENESIS, SIMNET_GENESIS};
    use kaspa_database::prelude::ConnBuilder;
    #[test]
    fn legacy_sources_reopen_deduplicate_and_require_the_last_owner_to_release() {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let open = || ConnBuilder::default().with_db_path(temp.path().join("sources")).with_files_limit(16).build().unwrap();
        let a = Block::from(&GENESIS);
        let b = Block::from(&SIMNET_GENESIS);
        let db = open();
        let mut inv = Inventory::default();
        for block in [&a, &b, &a] {
            inv.persist(&db, block, WriteBatch::default()).unwrap();
        }
        assert_eq!(inv.0.unwrap().0, 2);
        drop(db);
        let db = open();
        let mut inv = Inventory::default();
        assert_eq!(read(&db, a.hash()).unwrap().unwrap().transactions[0].id(), a.transactions[0].id());
        let mut pins = BlockHashSet::default();
        pins.insert(b.hash());
        inv.sweep(&db, &pins).unwrap();
        assert!(read(&db, a.hash()).unwrap().is_none());
        assert!(read(&db, b.hash()).unwrap().is_some());
        db.put(key(a.hash()), db.get(key(b.hash())).unwrap().unwrap()).unwrap();
        assert!(read(&db, a.hash()).is_err());
        db.put([PREFIX, 0], [1]).unwrap();
        assert!(inv.sweep(&db, &BlockHashSet::default()).is_err());
        assert!(read(&db, b.hash()).unwrap().is_some());
        db.delete([PREFIX, 0]).unwrap();
        inv.sweep(&db, &BlockHashSet::default()).unwrap();
        assert!(read(&db, b.hash()).unwrap().is_none());
    }

    #[test]
    fn reopened_source_stock_counts_shared_preimages_and_rejects_partial_payload_write() {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let open = || ConnBuilder::default().with_db_path(temp.path().join("stock")).with_files_limit(16).build().unwrap();
        let a = Block::from(&GENESIS);
        let b = Block::from(&SIMNET_GENESIS);
        let limit = kaspa_consensus_core::palw_tb1::winner_clock::source_body_size(&a).unwrap();
        let db = open();
        Inventory::default().persist(&db, &a, WriteBatch::default()).unwrap();
        drop(db);
        let db = open();
        let mut inv = Inventory::default();
        inv.persist_bounded(&db, &a, WriteBatch::default(), Some(limit)).unwrap();
        let mut batch = WriteBatch::default();
        batch.put(b"payload-marker", b"present");
        assert_eq!(inv.persist_bounded(&db, &b, batch, Some(limit)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(db.get(b"payload-marker").unwrap().is_none());
        assert!(read(&db, b.hash()).unwrap().is_none());
        assert!(read(&db, a.hash()).unwrap().is_some());
        inv.sweep(&db, &BlockHashSet::default()).unwrap();
        inv.persist_bounded(
            &db,
            &b,
            WriteBatch::default(),
            Some(kaspa_consensus_core::palw_tb1::winner_clock::source_body_size(&b).unwrap()),
        )
        .unwrap();
        assert!(read(&db, b.hash()).unwrap().is_some());
    }

    #[test]
    fn legacy_limits_are_checked_before_allocation() {
        assert!(charge((MAX_ROWS, 0), 1).is_err());
        assert!(charge((0, MAX_BYTES - 65), 1).is_err());
        assert!(charge((0, 0), MAX_ROW + 1).is_err());
        assert!(charge((0, u64::MAX), 1).is_err());
        assert_eq!(charge((MAX_ROWS - 1, MAX_BYTES - 66), 1).unwrap(), (MAX_ROWS, MAX_BYTES));
    }
}

#[cfg(test)]
#[test]
fn restored_payments_reject_stale_outpoints_even_when_the_header_commits_to_the_transaction_bytes() {
    let block = Block::from(&kaspa_consensus_core::config::genesis::SIMNET_GENESIS);
    verify_stored_body(&block, block.hash()).unwrap();
    let mut txs = block.transactions.to_vec();
    txs[0].payload.push(7);
    assert!(!txs[0].id_is_current());
    let mut header = (*block.header).clone();
    header.hash_merkle_root = kaspa_consensus_core::merkle::calc_hash_merkle_root(txs.iter());
    header.finalize();
    let stale = Block::new(header.clone(), txs.clone());
    verify_accepted_body(&stale, stale.hash()).unwrap();
    assert_eq!(verify_stored_body(&stale, stale.hash()).unwrap_err().kind(), io::ErrorKind::InvalidData);
    txs[0].finalize();
    let current = Block::new(header, txs);
    verify_stored_body(&current, stale.hash()).unwrap();
    assert_eq!(verify_stored_body(&current, block.hash()).unwrap_err().kind(), io::ErrorKind::InvalidData);
    let empty = Block::from_header_arc(block.header.clone());
    assert_eq!(verify_stored_body(&empty, block.hash()).unwrap_err().kind(), io::ErrorKind::InvalidData);
}
