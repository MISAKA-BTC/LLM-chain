//! Physical representation only. Nothing outside this store sees compressed
//! bytes, in particular neither paid replay metering nor the ID projection.
use super::*;
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1;
use kaspa_database::prelude::{DbKey, StoreResult};
use sha3::{Digest, Sha3_512};
use std::ops::Deref;

const TAG: &[u8; 8] = b"MSKBDY01";
const PREFIX: usize = 8 + 4 + 64;
const MIN: usize = 512;
pub(crate) const MAX: usize = 256 << 10;
const PER_PASS: usize = 4;
const GAIN: usize = 128;

fn bad() -> StoreError {
    StoreError::DataInconsistency("GC2 stored body frame or original digest mismatch".into())
}

fn digest(block: BlockHash, bytes: &[u8]) -> [u8; 64] {
    let mut h = Sha3_512::new();
    h.update(TAG);
    h.update(block.as_byte_slice());
    h.update((bytes.len() as u32).to_le_bytes());
    h.update(bytes);
    h.finalize().into()
}

pub(super) enum BodyBytes<'a> {
    Raw(&'a [u8]),
    Expanded(Vec<u8>, Option<NativeDemandLeaseV1>),
}
impl Deref for BodyBytes<'_> {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Self::Raw(bytes) => bytes,
            Self::Expanded(bytes, _lease) => bytes,
        }
    }
}

fn reserve_body(bytes: u64) -> StoreResult<Option<NativeDemandLeaseV1>> {
    reserve_native_pending_requests_v1(bytes).map_err(|e| StoreError::LocalResourceUnavailable(e.to_string()))
}

pub(super) fn decode(block: BlockHash, raw: &[u8]) -> StoreResult<BodyBytes<'_>> {
    decode_with(block, raw, reserve_body)
}

fn decode_with(
    block: BlockHash, raw: &[u8], reserve: impl FnOnce(u64) -> StoreResult<Option<NativeDemandLeaseV1>>,
) -> StoreResult<BodyBytes<'_>> {
    decode_capped(block, raw, u64::MAX, reserve)
}

pub(super) fn decode_charged<'a>(block: BlockHash, raw: &'a [u8], remaining: &mut u64) -> StoreResult<BodyBytes<'a>> {
    let body = decode_capped(block, raw, *remaining, reserve_body)?;
    // Valid packed rows are strictly smaller than the original. Account
    // for the entire original before decoding its transaction vectors.
    *remaining -= body.len() as u64;
    Ok(body)
}

fn decode_capped(
    block: BlockHash, raw: &[u8], maximum: u64, reserve: impl FnOnce(u64) -> StoreResult<Option<NativeDemandLeaseV1>>,
) -> StoreResult<BodyBytes<'_>> {
    let oversized = || StoreError::LocalResourceUnavailable("GC2 acceptance source exceeds remaining read budget".into());
    if raw.len() as u64 > maximum {
        return Err(oversized());
    }
    if !raw.starts_with(TAG) {
        return Ok(BodyBytes::Raw(raw));
    }
    if raw.len() <= PREFIX || raw.len() > MAX {
        return Err(bad());
    }
    let len = u32::from_le_bytes(raw[8..12].try_into().unwrap()) as usize;
    if !(MIN..=MAX).contains(&len) || raw.len() + GAIN > len {
        return Err(bad());
    }
    if len as u64 > maximum {
        return Err(oversized());
    }
    let lease = reserve((len + 1 + (256 << 10)) as u64)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len + 1).map_err(|e| StoreError::LocalResourceUnavailable(e.to_string()))?;
    bytes.resize(len + 1, 0);
    let mut decoder = Decompress::new(true);
    let status = decoder.decompress(&raw[PREFIX..], &mut bytes, FlushDecompress::Finish).map_err(|_| bad())?;
    if status != Status::StreamEnd || decoder.total_in() as usize != raw.len() - PREFIX || decoder.total_out() as usize != len {
        return Err(bad());
    }
    bytes.truncate(len);
    if digest(block, &bytes).as_slice() != &raw[12..PREFIX] {
        return Err(bad());
    }
    if let Some(owner) = &lease {
        owner.materialized_v1();
    }
    Ok(BodyBytes::Expanded(bytes, lease))
}

pub(super) fn pack(block: BlockHash, bytes: &[u8]) -> Option<Vec<u8>> {
    // The ordinary append can always preserve the original bytes. A later
    // sweep retries a deferred compression under its own reservation.
    pack_checked(block, bytes).ok().flatten()
}

fn pack_checked(block: BlockHash, bytes: &[u8]) -> StoreResult<Option<Vec<u8>>> {
    if !(MIN..=MAX).contains(&bytes.len()) || bytes.starts_with(TAG) {
        return Ok(None);
    }
    let _lease = reserve_native_pending_requests_v1((MAX + (1 << 20)) as u64)
        .map_err(|e| StoreError::LocalResourceUnavailable(e.to_string()))?;
    let mut out = Vec::new();
    out.try_reserve_exact(bytes.len() - GAIN).map_err(|e| StoreError::LocalResourceUnavailable(e.to_string()))?;
    out.resize(bytes.len() - GAIN, 0);
    let mut encoder = Compress::new(Compression::fast(), true);
    let status = encoder.compress(bytes, &mut out[PREFIX..], FlushCompress::Finish)
        .map_err(|e| StoreError::LocalResourceUnavailable(format!("body compression failed: {e}")))?;
    if status != Status::StreamEnd || encoder.total_in() as usize != bytes.len() {
        return Ok(None);
    }
    out.truncate(PREFIX + encoder.total_out() as usize);
    out[..8].copy_from_slice(TAG);
    out[8..12].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    out[12..PREFIX].copy_from_slice(&digest(block, bytes));
    if &*decode(block, &out)? != bytes {
        return Err(bad());
    }
    Ok(Some(out))
}

pub(crate) fn verify_body_row(k: &[u8], raw: &[u8], enabled: bool) -> StoreResult<()> {
    verify_body_with(k, raw, enabled, reserve_body)
}

pub(super) fn verify_body_with(
    k: &[u8], raw: &[u8], enabled: bool, reserve: impl FnOnce(u64) -> StoreResult<Option<NativeDemandLeaseV1>>,
) -> StoreResult<()> {
    if k.len() != 65 || k[0] != DatabaseStorePrefixes::BlockTransactions as u8 || (!enabled && raw.starts_with(TAG)) {
        return Err(bad());
    }
    let bytes = decode_with(BlockHash::from_bytes(k[1..].try_into().unwrap()), raw, reserve)?;
    tx_id_projection::scan_ids(&bytes, |_| {}).map_err(|_| bad())?;
    Ok(())
}

#[derive(Clone, Copy, Default)]
pub(crate) struct BodySweep {
    after: Option<BlockHash>,
    started_at: Option<kaspa_consensus_core::api::ChainHistoryScopeV1>,
    // The sequence is only a scheduling hint. It never authenticates a
    // row or replaces an import epoch, an adoption, or the compare on write.
    scan_sequence: Option<u64>,
    finished: Option<std::time::Instant>,
    pub hold: Option<kaspa_consensus_core::errors::consensus::HistoryReadV1>,
    pub passes: u64,
    pub complete: bool,
    pub rewritten: u64,
    pub saved: u64,
}

impl BodySweep {
    /// A new import may replace every key. A moving pruning point in the
    /// same import must not keep sending a long scan back to the first key.
    pub(crate) fn begin_page(&mut self, scope: kaspa_consensus_core::api::ChainHistoryScopeV1) {
        if self.started_at.is_none_or(|old| old.import_epoch != scope.import_epoch || (self.complete && old != scope)) {
            self.after = None;
            self.complete = false;
            self.started_at = Some(scope);
            self.scan_sequence = None;
            self.finished = None;
        }
    }

    /// An accepted link can commit *after* its raw body, behind the scan
    /// cursor, even without a new pruning point. Capture the DB sequence
    /// before the first page, not on completion. Coalesce concurrent writes
    /// and never restart a live pass when a new row arrives.
    pub(crate) fn revisit(&mut self, sequence: u64, now: std::time::Instant, idle: std::time::Duration) {
        if self.complete {
            if self.scan_sequence == Some(sequence)
                || self.finished.is_some_and(|at| now.saturating_duration_since(at) < idle)
            {
                return;
            }
            self.complete = false;
            self.after = None;
            self.scan_sequence = None;
            self.finished = None;
        }
        self.scan_sequence.get_or_insert(sequence);
    }
}

impl DbBlockTransactionsStore {
    /// Visit immutable GC2 rows only. New bodies already use the writer
    /// above. The single pruning worker cannot concurrently delete these
    /// pinned dependencies. Never overwrite a changed or missing value.
    pub(crate) fn compact_bodies(&self, cursor: &mut BodySweep, mut guard: impl FnMut() -> StoreResult<()>) -> StoreResult<()> {
        if cursor.complete || !self.pack_bodies {
            return Ok(());
        }
        let _lease = reserve_native_pending_requests_v1((MAX * PER_PASS + (128 << 10)) as u64)
            .map_err(|e| StoreError::LocalResourceUnavailable(e.to_string()))?;
        guard()?;
        let prefix = [DatabaseStorePrefixes::Gc2AcceptedLinksV1 as u8];
        let mut iter = self.db.raw_iterator();
        if let Some(id) = cursor.after {
            let key = DbKey::new(&prefix, id);
            iter.seek(&key);
            if iter.key() == Some(key.as_ref()) {
                iter.next();
            }
        } else {
            iter.seek(prefix);
        }
        let mut blocks = Vec::with_capacity(PER_PASS);
        while blocks.len() < PER_PASS {
            let Some(k) = iter.key().filter(|k| k.starts_with(&prefix)) else { break };
            blocks.push(BlockHash::from_bytes(k[1..].try_into().map_err(|_| bad())?));
            iter.next();
        }
        iter.status()?;
        let complete = iter.key().is_none_or(|k| !k.starts_with(&prefix));
        drop(iter);
        let mut next = *cursor;
        let mut batch = WriteBatch::default();
        for block in blocks {
            guard()?;
            next.after = Some(block);
            let k = DbKey::new(&[DatabaseStorePrefixes::BlockTransactions as u8], block);
            let bytes = self.db.get_pinned(&k)?.ok_or_else(bad)?;
            if bytes.starts_with(TAG) {
                verify_body_row(k.as_ref(), &bytes, true)?;
                continue;
            }
            let Some(out) = pack_checked(block, &bytes)? else { continue };
            tx_id_projection::scan_ids(&bytes, |_| {}).map_err(|_| bad())?;
            if self.db.get_pinned(&k)?.as_deref() != Some(&*bytes) {
                return Err(bad());
            }
            next.rewritten = next.rewritten.saturating_add(1);
            next.saved = next.saved.saturating_add((bytes.len() - out.len()) as u64);
            batch.put(k, out);
        }
        if next.rewritten != cursor.rewritten {
            guard()?;
            self.db.write(batch)?;
        }
        next.complete = complete;
        if complete {
            next.passes = next.passes.saturating_add(1);
            next.finished = Some(std::time::Instant::now());
        }
        *cursor = next;
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn deferred_index_behind_body_cursor_reopens_after_idle_without_resetting_live_progress() {
    use std::time::{Duration, Instant};
    let start = Instant::now();
    let idle = Duration::from_secs(60);
    let mut sweep = BodySweep::default();
    sweep.revisit(10, start, idle);
    sweep.after = Some(BlockHash::from_u64_word(8));
    sweep.revisit(11, start + idle, idle);
    assert!(sweep.after.is_some());
    assert_eq!(sweep.scan_sequence, Some(10));
    sweep.complete = true;
    sweep.finished = Some(start + idle);
    sweep.revisit(11, start + idle, idle);
    assert!(sweep.complete);
    sweep.revisit(11, start + idle * 2, idle);
    assert!(!sweep.complete && sweep.after.is_none());
    assert_eq!(sweep.scan_sequence, Some(11));
    sweep.complete = true;
    sweep.finished = Some(start + idle * 2);
    sweep.revisit(11, start + idle * 4, idle);
    assert!(sweep.complete);
}

#[test]
fn acceptance_reopen_charges_every_original_before_decompression_even_on_a_repeat_read() {
    let block = BlockHash::from_u64_word(17);
    let original = vec![7; 4096];
    let packed = pack(block, &original).unwrap();
    for row in [original.as_slice(), packed.as_slice()] {
        let mut left = 2 * original.len() as u64 - 1;
        assert_eq!(&*decode_charged(block, row, &mut left).unwrap(), original.as_slice());
        assert_eq!(left, original.len() as u64 - 1);
        assert!(matches!(decode_capped(block, row, left, |_| panic!("reserved an over-budget body")),
            Err(StoreError::LocalResourceUnavailable(_))));
        assert!(decode_charged(block, row, &mut left).is_err());
        assert_eq!(left, original.len() as u64 - 1);
        left += 1;
        assert!(decode_charged(block, row, &mut left).is_ok());
        assert_eq!(left, 0);
    }
}
