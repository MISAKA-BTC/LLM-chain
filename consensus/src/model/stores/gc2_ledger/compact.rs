//! Reversible storage of the executed GC2 link. Its six identities are
//! already in the locally checked header and profile. Keep the original
//! parent opening and a digest of the *entire* fixed v2 row, including
//! padding, versions and block key. This digest grants no execution credit.
use super::*;
use kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1;

const TAG: &[u8; 8] = b"MSKGCL03";
const PREFIX: usize = 8 + 64 + 64 + 8 + 8;
const MAX_SCAN: usize = 256;
const MAX_REWRITE: usize = 8;

/// Reject unsupported layouts during candidate export and before a
/// restored DB reaches the checking phase. Authentication still belongs
/// to the ordinary accepted-fold reader.
pub(crate) fn check_link_extent(key: &[u8], value: &[u8], maximum: u16) -> StoreResult<()> {
    if key.len() != 65
        || key[0] != DatabaseStorePrefixes::Gc2AcceptedLinksV1 as u8
        || !matches!(maximum, 2 | 3)
        || key[1..].iter().all(|b| *b == 0)
    {
        return Err(invalid("GC2 link key or declared schema mismatch"));
    }
    if value.starts_with(LINK_MAGIC) {
        decode_link(value, BlockHash::from_bytes(key[1..].try_into().unwrap()))?;
    } else if maximum != 3 || !value.starts_with(TAG) || !(PREFIX..=PREFIX + PARENT_LEAF_CAP).contains(&value.len()) {
        return Err(invalid("GC2 link layout exceeds recovery manifest"));
    }
    Ok(())
}

fn digest(bytes: &[u8]) -> [u8; 64] {
    let mut h = Sha3_512::new();
    h.update(b"LLMarket/GC2/local/accepted-link/v3\0");
    h.update(bytes);
    h.finalize().into()
}

pub(super) fn encode(row: &Gc2StoredLinkV2) -> StoreResult<Vec<u8>> {
    let fixed: [u8; GC2_LINK_BYTES] = encode_fixed(LINK_MAGIC, row)?;
    decode_link(&fixed, row.record.block)?;
    let mut out = Vec::with_capacity(PREFIX + row.leaf_len as usize);
    out.extend_from_slice(TAG);
    out.extend_from_slice(&digest(&fixed));
    out.extend_from_slice(row.parent_inner_root.as_byte_slice());
    out.extend_from_slice(&row.parent_daa.to_le_bytes());
    out.extend_from_slice(&row.parent_blue.to_le_bytes());
    out.extend_from_slice(&row.leaf[..row.leaf_len as usize]);
    Ok(out)
}

pub(super) fn decode(bytes: &[u8], expected: Gc2LinkRecord) -> StoreResult<Gc2StoredLinkV2> {
    if bytes.starts_with(LINK_MAGIC) {
        let row = decode_link(bytes, expected.block)?;
        if row.record != expected {
            return Err(invalid("GC2 fixed link disagrees with its pinned header"));
        }
        return Ok(row);
    }
    if !bytes.starts_with(TAG) || !(PREFIX..=PREFIX + PARENT_LEAF_CAP).contains(&bytes.len()) {
        return Err(invalid("GC2 stored link has unknown tag or extent"));
    }
    let mut leaf = [0; PARENT_LEAF_CAP];
    let n = bytes.len() - PREFIX;
    leaf[..n].copy_from_slice(&bytes[PREFIX..]);
    let row = Gc2StoredLinkV2 {
        version: 2,
        record: expected,
        parent_inner_root: Hash64::from_bytes(bytes[72..136].try_into().unwrap()),
        parent_daa: u64::from_le_bytes(bytes[136..144].try_into().unwrap()),
        parent_blue: u64::from_le_bytes(bytes[144..152].try_into().unwrap()),
        leaf_len: n as u16,
        leaf,
    };
    let fixed: [u8; GC2_LINK_BYTES] = encode_fixed(LINK_MAGIC, &row)?;
    if digest(&fixed).as_slice() != &bytes[8..72] {
        return Err(invalid("GC2 expanded link differs from the executed record"));
    }
    decode_link(&fixed, expected.block)
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Sweep {
    epoch: Option<u64>,
    pub after: Option<BlockHash>,
    pub hold: Option<kaspa_consensus_core::errors::consensus::HistoryReadV1>,
    pub complete: bool,
    pub rewritten: u64,
    pub saved: u64,
}

impl Sweep {
    pub(crate) fn begin_import(&mut self, epoch: u64) {
        if self.epoch != Some(epoch) {
            self.epoch = Some(epoch);
            self.after = None;
            self.complete = false;
        }
    }
}

#[cfg(test)]
#[test]
fn link_sweep_reopens_only_for_a_new_import_and_keeps_instance_totals() {
    let mut sweep = Sweep::default();
    sweep.begin_import(0);
    sweep.complete = true;
    sweep.after = Some(BlockHash::from_u64_word(4));
    sweep.rewritten = 1;
    sweep.begin_import(0);
    assert!(sweep.complete && sweep.after.is_some());
    sweep.begin_import(1);
    assert!(!sweep.complete && sweep.after.is_none());
    assert_eq!(sweep.rewritten, 1);
}

impl DbGc2LedgerStore {
    /// The only writer of existing keys is the serial pruning worker.
    /// Ordinary block commits are insert-only and must match an existing
    /// logical row. Drop the iterator before reading any execution state.
    pub(crate) fn compact_links(
        &self,
        cursor: &mut Sweep,
        mut checked: impl FnMut(BlockHash) -> StoreResult<Gc2LinkRecord>,
        mut still_current: impl FnMut() -> StoreResult<()>,
    ) -> StoreResult<()> {
        if cursor.complete {
            return Ok(());
        }
        let _lease = reserve_native_pending_requests_v1(128 << 10).map_err(|e| unavailable(e.to_string()))?;
        let prefix = [DatabaseStorePrefixes::Gc2AcceptedLinksV1 as u8];
        let mut after = cursor.after;
        let mut rows = Vec::with_capacity(MAX_REWRITE);
        let mut iter = self.db.raw_iterator();
        if let Some(block) = after {
            let key = link_key(block);
            iter.seek(key);
            if iter.key() == Some(key.as_slice()) {
                iter.next();
            }
        } else {
            iter.seek(prefix);
        }
        for _ in 0..MAX_SCAN {
            let Some(key) = iter.key().filter(|k| k.starts_with(&prefix)) else { break };
            let block = BlockHash::from_bytes(key[1..].try_into().map_err(|_| invalid("GC2 accepted link key width"))?);
            let raw = iter.value().ok_or_else(|| invalid("missing GC2 accepted link"))?;
            if !raw.starts_with(TAG) {
                rows.push((block, decode_link(raw, block)?));
            }
            after = Some(block);
            iter.next();
            if rows.len() == MAX_REWRITE {
                break;
            }
        }
        iter.status()?;
        let complete = iter.key().is_none_or(|k| !k.starts_with(&prefix));
        drop(iter);
        let mut batch = WriteBatch::default();
        let mut saved = 0;
        for (block, row) in &rows {
            still_current()?;
            let expected = checked(*block)?;
            let bytes = encode(row)?;
            if expected != row.record || decode(&bytes, expected)? != *row {
                return Err(invalid("GC2 link changed while compacting its checked history"));
            }
            saved += (GC2_LINK_BYTES - bytes.len()) as u64;
            batch.put(link_key(*block), bytes);
        }
        if !rows.is_empty() {
            for (block, old) in &rows {
                let current = self.db.get_pinned(link_key(*block))?.ok_or_else(|| unavailable("GC2 link absent before rewrite"))?;
                if decode_link(&current, *block)? != *old {
                    return Err(invalid("GC2 link replaced before rewrite"));
                }
            }
            still_current()?;
            self.db.write(batch)?;
        }
        // An interruption loses at most a cursor. Both representations are
        // fully readable and an already converted row is never rewritten.
        cursor.after = after;
        cursor.complete = complete;
        cursor.rewritten = cursor.rewritten.saturating_add(rows.len() as u64);
        cursor.saved = cursor.saved.saturating_add(saved);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(n: u64) -> Gc2StoredLinkV2 {
        let h = BlockHash::from_u64_word;
        Gc2StoredLinkV2 {
            version: 2,
            record: Gc2LinkRecord {
                version: 1,
                profile: h(1),
                block: h(n),
                parent: h(3),
                parent_palw_commitment: h(4),
                utxo_commitment: h(5),
                ordered_acceptance_root: h(6),
            },
            parent_inner_root: h(7),
            parent_daa: 8,
            parent_blue: 9,
            leaf_len: 0,
            leaf: [0; PARENT_LEAF_CAP],
        }
    }
    #[test]
    fn compact_link_reconstructs_every_fixed_byte_and_refuses_substitution() {
        for n in [0, 1, PARENT_LEAF_CAP] {
            let mut row = sample(2);
            row.leaf_len = n as u16;
            row.leaf[..n].fill(42);
            let compact = encode(&row).unwrap();
            assert_eq!(compact.len(), PREFIX + n);
            let key = link_key(row.record.block);
            assert!(check_link_extent(&key, &compact, 2).is_err());
            check_link_extent(&key, &compact, 3).unwrap();
            assert!(check_link_extent(&key, &compact, 4).is_err());
            let fixed: [u8; GC2_LINK_BYTES] = encode_fixed(LINK_MAGIC, &row).unwrap();
            for wire in [&compact[..], &fixed[..]] {
                assert_eq!(decode(wire, row.record).unwrap(), row);
                for i in [0, 8, 72, 136, 144, wire.len() - 1] {
                    let mut changed = wire.to_vec();
                    changed[i] ^= 1;
                    if wire.len() == compact.len() {
                        assert!(decode(&changed, row.record).is_err());
                    }
                }
                let mut other = row.record;
                other.profile = BlockHash::from_u64_word(88);
                assert!(decode(wire, other).is_err());
                assert!(decode(wire, sample(22).record).is_err());
                assert!(decode(&wire[..wire.len() - 1], row.record).is_err());
            }
        }
    }
    #[test]
    fn interrupted_migration_keeps_exact_rows_and_restarts_over_mixed_formats() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let open = || {
            kaspa_database::prelude::ConnBuilder::default().with_db_path(dir.path().to_owned()).with_files_limit(10).build().unwrap()
        };
        let db = open();
        let ledger = DbGc2LedgerStore::new(db.clone());
        for i in 1..=10 {
            let row = sample(i);
            let fixed: [u8; GC2_LINK_BYTES] = encode_fixed(LINK_MAGIC, &row).unwrap();
            db.put(link_key(row.record.block), fixed).unwrap();
        }
        let records = |h| Ok((1..=10).map(sample).find(|r| r.record.block == h).unwrap().record);
        let mut sweep = Sweep::default();
        let mut remaining = MAX_REWRITE;
        assert!(
            ledger
                .compact_links(&mut sweep, records, || {
                    remaining = remaining.checked_sub(1).ok_or_else(|| unavailable("import"))?;
                    Ok(())
                })
                .is_err()
        );
        assert_eq!(sweep.after, None);
        ledger.compact_links(&mut sweep, records, || Ok(())).unwrap();
        assert_eq!(sweep.rewritten, 8);
        assert!(!sweep.complete);
        drop(ledger);
        drop(db);
        let ledger = DbGc2LedgerStore::new(open());
        let mut again = Sweep::default();
        ledger.compact_links(&mut again, records, || Ok(())).unwrap();
        assert!(again.complete);
        assert_eq!(again.rewritten, 2);
        assert_eq!(again.saved, 2 * (GC2_LINK_BYTES - PREFIX) as u64);
        for row in (1..=10).map(sample) {
            assert_eq!(ledger.accepted_record(row.record).unwrap(), Some(row));
        }
    }
}
