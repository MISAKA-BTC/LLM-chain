//! Immutable local originals selected by the native closure. The ordinary
//! journal key is 66 bytes. An extension names the exact accepted event,
//! so an obsolete branch cannot replace the selected branch's bytes. No
//! network opcode, journal ordinal or consensus row is allocated here.
use super::*;
use kaspa_consensus_core::{
    BlockHash,
    palw_native_resource_v1::reserve_native_pending_requests_v1,
    palw_positive_assignment_material_v2::AssignmentTerminalEstimateV2,
    palw_state_v2::{AssignmentControlBoundaryV2, NativeAssignmentFullHistoryV2, PalwChainStateV2},
};
use misaka_palw_positive_contract::rows::AcceptedOrigin;
use std::io::{self, Write};

const KEY_BYTES: usize = AssignmentTerminalEstimateV2::IMAGE_KEY_BYTES;
type Key = [u8; KEY_BYTES];

fn location(head: Digest, at: AcceptedOrigin) -> Key {
    let mut out = [0; KEY_BYTES];
    out[..66].copy_from_slice(&key(head));
    out[66..130].copy_from_slice(&at.accepting_block.0);
    out[130..134].copy_from_slice(&at.accepted_tx_ordinal.to_be_bytes());
    out[134..].copy_from_slice(&at.event_ordinal.to_be_bytes());
    out
}

// Supplied separately from ordinary journal space. A staging estimate
// cannot add funding rights or create capacity on an existing r1 Open.
#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub reserved_bytes: u64,
    pub heap: u64,
    pub work: u64,
    pub batch: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Quote {
    pub bytes: u64,
    pub reserved: u64,
    pub work: u64,
    pub heap: u64,
    pub added: u64,
}

trait Images {
    fn reservation(&self) -> Option<(usize, u64)>;
    fn count(&self) -> usize;
    fn key(&self, index: usize) -> Option<Key>;
    fn write<W: Write>(&self, index: usize, writer: &mut W) -> io::Result<()>;
}

impl Images for NativeAssignmentFullHistoryV2<'_> {
    fn reservation(&self) -> Option<(usize, u64)> {
        self.native_posted_reservation_v2()
    }
    fn count(&self) -> usize {
        self.native_slot_count_v2()
    }
    fn key(&self, index: usize) -> Option<Key> {
        let (head, origin) = self.native_slot_location_v2(index)?;
        Some(location(head, origin))
    }
    fn write<W: Write>(&self, index: usize, writer: &mut W) -> io::Result<()> {
        self.write_native_slot_v2(index, writer)
    }
}

struct Size(u64);
impl Write for Size {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self.0.checked_add(bytes.len() as u64).ok_or_else(|| io::Error::other("Assignment terminal bytes"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn measure(images: &impl Images, index: usize) -> StoreResult<u64> {
    let mut size = Size(0);
    images.write(index, &mut size).map_err(|_| corrupt("terminal original extent"))?;
    if size.0 == 0 {
        return Err(corrupt("empty terminal original"));
    }
    bound(size.0, u32::MAX as u64)
}

fn put_size(bytes: u64) -> StoreResult<u64> {
    AssignmentTerminalEstimateV2::image_put_bytes_v2(bytes).ok_or_else(|| capacity("terminal put size"))
}

type Pending = (Key, Vec<u8>);

fn estimate(
    images: &impl Images,
    limits: Limits,
    batch: Option<usize>,
    mut exists: impl FnMut(Key) -> StoreResult<bool>,
) -> StoreResult<Quote> {
    if images.count() == 0
        || [limits.reserved_bytes, limits.heap, limits.work, limits.batch].into_iter().any(|x| x == 0 || x == u64::MAX)
    {
        return Err(capacity("terminal reservation missing or unbounded"));
    }
    let (accounts, payments) = images.reservation().ok_or_else(|| capacity("terminal payment extent"))?;
    if accounts == 0 || payments == 0 || images.count() - 1 > accounts {
        return Err(corrupt("terminal payment count exceeds inventory"));
    }
    let mut reserved = payments;
    let mut bytes = 0;
    let mut added = 0;
    for i in 0..images.count() {
        let n = measure(images, i)?;
        if i == 0 {
            reserved = bound(add(reserved, n)?, limits.reserved_bytes)?;
        }
        bytes = bound(add(bytes, n)?, reserved)?;
        if batch.is_some() && !exists(images.key(i).ok_or_else(|| corrupt("terminal original position"))?)? {
            added = add(added, put_size(n)?)?;
        }
    }
    let total = bound(add(batch.unwrap_or(0) as u64, added)?, limits.batch)?;
    let (heap, work) = AssignmentTerminalEstimateV2::image_store_resources_v2(images.count() as u64, bytes, total)
        .ok_or_else(|| capacity("terminal store resources"))?;
    bound(work, limits.work)?;
    bound(heap, limits.heap)?;
    Ok(Quote { bytes, reserved, work, heap, added })
}

impl Quote {
    fn disk_headroom(self, missing: usize, current_batch: u64) -> StoreResult<u64> {
        // Include the current batch and the WAL/DB image of all future
        // slots, with keys and their longest possible size varints.
        let overhead = put_size(u32::MAX as u64)? - u32::MAX as u64;
        let later = add(
            self.reserved.checked_sub(self.bytes).ok_or_else(|| corrupt("terminal reservation"))?,
            mul(missing as u64, overhead)?,
        )?;
        mul(add(add(current_batch, self.added)?, later)?, 2)
    }
}

impl Limits {
    fn for_open(self, history: &NativeAssignmentFullHistoryV2<'_>) -> StoreResult<Self> {
        let cap = history.native_terminal_headroom_v2().ok_or_else(|| capacity("original assignment storage headroom"))?;
        if self.reserved_bytes > cap {
            return Err(capacity("terminal reservation exceeds original headroom"));
        }
        Ok(self)
    }
}

fn checkpoint(raw: &[u8], origin: AcceptedOrigin, expected_bytes: u64) -> StoreResult<(AssignmentControlBoundaryV2, u64)> {
    use misaka_palw_positive_contract::assignment::control_material::ASSIGNMENT_CONTROL_BOUNDARY_BYTES_V2 as N;
    if expected_bytes > u32::MAX as u64 || raw.len() as u64 != expected_bytes || raw.len() <= N + size_of::<u64>() {
        return Err(corrupt("terminal checkpoint extent"));
    }
    let boundary = AssignmentControlBoundaryV2::decode(&raw[..N]).map_err(|_| corrupt("terminal checkpoint boundary"))?;
    let end = u64::from_le_bytes(raw[N..N + size_of::<u64>()].try_into().map_err(|_| corrupt("terminal checkpoint end"))?);
    if boundary.origin != origin || origin.event_ordinal != 0 || end <= boundary.before_delta_end {
        return Err(corrupt("terminal checkpoint belongs to another debit"));
    }
    Ok((boundary, end))
}

impl DbPalwStateV2Store {
    /// The key and exact byte count come from the selected account, not
    /// a scan or the stored vector lengths. No DB slice escapes its pin.
    pub(crate) fn read_assignment_terminal_checkpoint_v2(
        &self,
        head: Digest,
        origin: AcceptedOrigin,
        expected_bytes: u64,
    ) -> StoreResult<(AssignmentControlBoundaryV2, u64)> {
        let key = location(head, origin);
        let saved = self.db.get_pinned(key)?.ok_or_else(|| StoreError::KeyNotFound(DbKey::new(&key[..2], &key[2..])))?;
        checkpoint(saved.as_ref(), origin, expected_bytes)
    }

    /// The PALW store write lock and returned ticket must outlive the
    /// surrounding native batch. Only a completely rechecked selection can
    /// enter the writer. A partial import never publishes a subset.
    pub(crate) fn stage_assignment_terminal_v2(
        &mut self,
        batch: &mut WriteBatch,
        parent: BlockHash,
        selected: &PalwChainStateV2,
        history: &NativeAssignmentFullHistoryV2<'_>,
        limits: Limits,
    ) -> StoreResult<(Quote, NativeStoreWriteTicketV1)> {
        if !history.ready_to_stage_v2(parent, selected) {
            return Err(corrupt("terminal archive not reopened on selected state"));
        }
        self.terminal_images(history, limits.for_open(history)?, Some(batch))
    }

    /// Read pinned values selected by authenticated original positions.
    /// Never decode an untrusted vector length or accept a DB verdict.
    pub(crate) fn check_assignment_terminal_v2(
        &self,
        history: &NativeAssignmentFullHistoryV2<'_>,
        limits: Limits,
    ) -> StoreResult<Quote> {
        self.terminal_images(history, limits.for_open(history)?, None).map(|(quote, _)| quote)
    }

    fn terminal_images(
        &self,
        images: &impl Images,
        limits: Limits,
        batch: Option<&mut WriteBatch>,
    ) -> StoreResult<(Quote, NativeStoreWriteTicketV1)> {
        let initial = batch.as_ref().map(|b| b.size_in_bytes());
        let quote = estimate(images, limits, initial, |k| Ok(self.db.get_pinned(k)?.is_some()))?;
        if native_writer_is_strict_v1()
            && let Some(current) = initial
        {
            let path = self.db.native_single_directory_quota_path_v1().ok_or_else(|| capacity("terminal quota provenance"))?;
            let quota = actual_hard_database_quota_v1(path).map_err(|e| capacity(&e.to_string()))?;
            let missing = images.reservation().ok_or_else(|| capacity("terminal slot extent"))?.0 - (images.count() - 1);
            bound(quote.disk_headroom(missing, current as u64)?, quota.headroom_bytes())?;
        }
        let lease = reserve_native_pending_requests_v1(quote.heap)
            .map_err(|e| capacity(&e.to_string()))?
            .ok_or_else(|| capacity("terminal process memory lease"))?;
        let mut prepared: Vec<Pending> = Vec::new();
        prepared.try_reserve_exact(images.count()).map_err(|_| capacity("terminal index allocation"))?;
        if prepared.capacity() > images.count() {
            return Err(capacity("terminal index exceeds quote"));
        }
        let mut remaining = quote.bytes;
        let mut to_put = quote.added;
        for i in 0..images.count() {
            let k = images.key(i).ok_or_else(|| corrupt("terminal original position"))?;
            let n = measure(images, i)?;
            remaining = remaining.checked_sub(n).ok_or_else(|| corrupt("terminal extent changed"))?;
            let n = usize::try_from(n).map_err(|_| capacity("terminal extent address space"))?;
            let mut bytes = Vec::new();
            bytes.try_reserve_exact(n).map_err(|_| capacity("terminal original allocation"))?;
            if bytes.capacity() > n {
                return Err(capacity("terminal original exceeds quote"));
            }
            bytes.resize(n, 0);
            let mut writer = bytes.as_mut_slice();
            images.write(i, &mut writer).map_err(|_| corrupt("terminal original encoding"))?;
            if !writer.is_empty() {
                return Err(corrupt("terminal original shorter than quote"));
            }
            match self.db.get_pinned(k)? {
                Some(saved) if saved.as_ref() != bytes.as_slice() => {
                    return Err(corrupt("terminal original differs at same position"));
                }
                None if batch.is_none() => return Err(StoreError::KeyNotFound(DbKey::new(&k[..2], &k[2..]))),
                Some(_) => bytes.clear(),
                None => {
                    to_put = to_put.checked_sub(put_size(n as u64)?).ok_or_else(|| corrupt("terminal key changed during read"))?;
                }
            }
            prepared.push((k, bytes));
        }
        prepared.sort_unstable_by_key(|(k, _)| *k);
        if remaining != 0 || to_put != 0 || prepared.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(corrupt("terminal originals repeat or differ in extent"));
        }
        if let Some(batch) = batch {
            // All fallible work precedes the first put.
            for (k, bytes) in prepared {
                if !bytes.is_empty() {
                    batch.put(k, bytes);
                }
            }
            debug_assert_eq!(Some(batch.size_in_bytes() as u64), initial.map(|n| n as u64 + quote.added));
        }
        lease.materialized_v1();
        Ok((quote, NativeStoreWriteTicketV1 { _lease: Some(lease) }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_database::{create_temp_db, prelude::*};
    use misaka_palw_positive_contract::rows::NativeHash64;

    struct Fixture {
        branch: u8,
        rows: &'static [&'static [u8]],
        duplicate: bool,
    }
    impl Images for Fixture {
        fn reservation(&self) -> Option<(usize, u64)> {
            Some((2, 12))
        }
        fn count(&self) -> usize {
            self.rows.len()
        }
        fn key(&self, i: usize) -> Option<Key> {
            let origin = AcceptedOrigin {
                accepting_block: NativeHash64([self.branch; 64]),
                carrier_block: NativeHash64([2; 64]),
                carrier_transaction: NativeHash64([3; 64]),
                accepted_tx_ordinal: if self.duplicate { 0 } else { i as u32 },
                event_ordinal: 0,
                accepted_daa: 3,
                accepted_blue_score: 4,
            };
            Some(location(Digest([4; 64]), origin))
        }
        fn write<W: Write>(&self, index: usize, writer: &mut W) -> io::Result<()> {
            writer.write_all(self.rows[index])
        }
    }
    const LIMITS: Limits = Limits { reserved_bytes: 18, heap: 10000, work: 10000, batch: 10000 };

    fn estimate_new(images: &impl Images, limits: Limits, batch: Option<usize>) -> StoreResult<Quote> {
        estimate(images, limits, batch, |_| Ok(false))
    }

    #[test]
    fn cold_terminal_uses_the_selected_key_and_fixed_checkpoint_before_comparing_the_whole_image() {
        use misaka_palw_positive_contract::assignment::AssignmentId;
        let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
        let store = DbPalwStateV2Store::new(db.clone(), CachePolicy::Count(0));
        let head = Digest([4; 64]);
        let origin = AcceptedOrigin {
            accepting_block: NativeHash64([1; 64]),
            carrier_block: NativeHash64([2; 64]),
            carrier_transaction: NativeHash64([3; 64]),
            accepted_tx_ordinal: 1,
            event_ordinal: 0,
            accepted_daa: 3,
            accepted_blue_score: 4,
        };
        let boundary = AssignmentControlBoundaryV2 {
            version: 2,
            revision: 1,
            assignment: AssignmentId(Digest([8; 64])),
            origin,
            selected_parent: NativeHash64([9; 64]),
            pre_event_root: Digest([10; 64]),
            before_delta_end: 7,
            populated_inputs: Digest([11; 64]),
            input_count: 2,
            fee: 10,
        };
        let mut bytes = boundary.canonical_bytes().unwrap().to_vec();
        let n = bytes.len();
        bytes.extend_from_slice(&11u64.to_le_bytes());
        // A poisoned payload length must never reach a vector decoder.
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        let len = bytes.len() as u64;
        let key = location(head, origin);
        let read = |who, size| store.read_assignment_terminal_checkpoint_v2(head, who, size);
        assert!(matches!(read(origin, len), Err(StoreError::KeyNotFound(_))));
        db.put(key, &bytes).unwrap();
        assert_eq!(read(origin, len).unwrap(), (boundary, 11));
        assert!(read(origin, len - 1).is_err());
        assert!(read(origin, len + 1).is_err());
        let fork = AcceptedOrigin { accepting_block: NativeHash64([2; 64]), ..origin };
        assert!(matches!(read(fork, len), Err(StoreError::KeyNotFound(_))));
        db.put(location(head, fork), &bytes).unwrap();
        assert!(matches!(read(fork, len), Err(StoreError::DataInconsistency(_))));
        struct Expected<'a> {
            key: Key,
            closure: Key,
            canonical: &'a [u8],
        }
        impl Images for Expected<'_> {
            fn reservation(&self) -> Option<(usize, u64)> {
                Some((1, self.canonical.len() as u64))
            }
            fn count(&self) -> usize {
                2
            }
            fn key(&self, index: usize) -> Option<Key> {
                Some(if index == 0 { self.closure } else { self.key })
            }
            fn write<W: Write>(&self, index: usize, writer: &mut W) -> io::Result<()> {
                writer.write_all(if index == 0 { b"closed" } else { self.canonical })
            }
        }
        let mut canonical = bytes.clone();
        canonical[n + 8..].copy_from_slice(&0u32.to_le_bytes());
        let expected =
            Expected { key, closure: location(head, AcceptedOrigin { accepted_tx_ordinal: 0, ..origin }), canonical: &canonical };
        let limits = Limits { reserved_bytes: len + 6, ..LIMITS };
        db.put(expected.closure, b"closed").unwrap();
        assert!(store.terminal_images(&expected, limits, None).is_err());
        db.put(key, &canonical).unwrap();
        assert!(store.terminal_images(&expected, limits, None).is_ok());
        let mut altered = bytes.clone();
        altered[n..n + 8].copy_from_slice(&7u64.to_le_bytes());
        db.put(key, &altered).unwrap();
        assert!(read(origin, len).is_err());
        db.put(key, &bytes[..n + 8]).unwrap();
        assert!(read(origin, (n + 8) as u64).is_err());
        db.put(key, &bytes).unwrap();
        assert_eq!(read(origin, len).unwrap(), (boundary, 11));
    }

    #[test]
    fn terminal_image_preflight_prices_the_same_index_and_only_fresh_batch_bytes() {
        for n in [1, 127, 128, 16_383, 16_384, u32::MAX as u64] {
            let key = KEY_BYTES as u64;
            assert_eq!(put_size(n).unwrap(), 1 + varint(key) + key + varint(n) + n);
        }
        let full = Fixture { branch: 1, rows: &[b"closed", b"paid-A", b"paid-B"], duplicate: false };
        let all = estimate_new(&full, LIMITS, Some(24)).unwrap();
        let cold = estimate_new(&full, LIMITS, None).unwrap();
        let seen = estimate(&full, LIMITS, Some(24), |_| Ok(true)).unwrap();
        let index = 3 * size_of::<Pending>() as u64;
        assert_eq!(all.added, 3 * put_size(6).unwrap());
        assert_eq!(seen.added, 0);
        assert_eq!(cold.heap, 2 * cold.bytes + index);
        assert_eq!(seen.heap, cold.heap + 24);
        assert_eq!(all.heap, seen.heap + all.added);
        assert_eq!(all.work, 5 * all.bytes + 3 * index);
        assert_eq!((seen.work, cold.work), (all.work, all.work));
        assert!(AssignmentTerminalEstimateV2::image_store_resources_v2(0, 1, 0).is_none());
        assert!(AssignmentTerminalEstimateV2::image_store_resources_v2(1, 1, u64::MAX).is_none());
    }

    #[test]
    fn terminal_reserves_pending_slots_before_the_first_debit_and_bounds_the_whole_batch() {
        let closed = Fixture { branch: 1, rows: &[b"closed"], duplicate: false };
        let quote = estimate_new(&closed, LIMITS, Some(24)).unwrap();
        assert_eq!((quote.bytes, quote.reserved), (6, 18));
        let quota = quote.disk_headroom(2, 24).unwrap();
        assert!(quota > 2 * (24 + quote.added + 12));
        assert!(bound(quota, quota).is_ok());
        assert!(bound(quota, quota - 1).is_err());
        assert!(quote.disk_headroom(2, u64::MAX).is_err());
        let exact = Limits { heap: quote.heap, work: quote.work, batch: 24 + quote.added, ..LIMITS };
        assert!(estimate_new(&closed, exact, Some(24)).is_ok());
        for short in [
            Limits { reserved_bytes: 17, ..exact },
            Limits { heap: exact.heap - 1, ..exact },
            Limits { work: exact.work - 1, ..exact },
            Limits { batch: exact.batch - 1, ..exact },
            Limits { reserved_bytes: u64::MAX, ..exact },
        ] {
            assert!(estimate_new(&closed, short, Some(24)).is_err());
        }
        let excess = Fixture { rows: &[b"closed", b"paid-A", b"paid-B", b"extra"], ..closed };
        assert!(estimate_new(&excess, LIMITS, None).is_err());
        assert!(estimate_new(&closed, LIMITS, Some(usize::MAX)).is_err());
    }

    #[test]
    fn terminal_undo_and_redo_select_exact_paid_prefix_without_releasing_pending_slots() {
        let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
        let store = DbPalwStateV2Store::new(db.clone(), CachePolicy::Count(0));
        static ROWS: &[&[u8]] = &[b"closed", b"paid-A", b"paid-B"];
        let view = |n: usize| Fixture { branch: 1, rows: &ROWS[..n], duplicate: false };
        for count in 1..=3 {
            assert!(store.terminal_images(&view(count), LIMITS, None).is_err());
            let mut batch = WriteBatch::default();
            let (quote, ticket) = store.terminal_images(&view(count), LIMITS, Some(&mut batch)).unwrap();
            assert_eq!((quote.reserved, quote.added), (18, put_size(6).unwrap()));
            db.write(batch).unwrap();
            drop(ticket);
        }
        // Detached originals stay immutable and do not grant the shorter
        // selection a payment or free the remainder of its reservation.
        for count in [3, 2, 1, 2, 3] {
            let (cold, _) = store.terminal_images(&view(count), LIMITS, None).unwrap();
            assert_eq!((cold.bytes, cold.reserved), (6 * count as u64, 18));
            let mut batch = WriteBatch::default();
            let before = batch.size_in_bytes();
            let (replay, _) = store.terminal_images(&view(count), LIMITS, Some(&mut batch)).unwrap();
            assert_eq!((replay.added, batch.size_in_bytes()), (0, before));
        }
        db.delete(view(3).key(1).unwrap()).unwrap();
        assert!(store.terminal_images(&view(1), LIMITS, None).is_ok());
        assert!(store.terminal_images(&view(3), LIMITS, None).is_err());
        // IBD may recover the earlier original only after the last one
        // compares byte for byte. A stale tail cannot stage a partial repair.
        let changed = Fixture { rows: &[b"closed", b"paid-A", b"paid-X"], ..view(3) };
        let mut batch = WriteBatch::default();
        let before = batch.size_in_bytes();
        assert!(store.terminal_images(&changed, LIMITS, Some(&mut batch)).is_err());
        assert_eq!(batch.size_in_bytes(), before);
        let (repair, ticket) = store.terminal_images(&view(3), LIMITS, Some(&mut batch)).unwrap();
        assert_eq!(repair.added, put_size(6).unwrap());
        db.write(batch).unwrap();
        drop(ticket);
        assert!(store.terminal_images(&view(3), LIMITS, None).is_ok());
    }

    #[test]
    fn terminal_reopen_switches_forks_without_replacing_or_partly_appending_originals() {
        let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
        let path = db.path().to_path_buf();
        let store = DbPalwStateV2Store::new(db.clone(), CachePolicy::Count(4));
        let left = Fixture { branch: 1, rows: &[b"closed", b"paid-A", b"paid-B"], duplicate: false };
        let right = Fixture { branch: 2, rows: &[b"closed", b"paid-B", b"paid-A"], duplicate: false };
        let mut batch = WriteBatch::default();
        batch.put(b"native-root", b"selected");
        let before = batch.size_in_bytes();
        let repeat = Fixture { duplicate: true, ..left };
        assert!(store.terminal_images(&repeat, LIMITS, Some(&mut batch)).is_err());
        assert_eq!(batch.size_in_bytes(), before);
        let (quote, ticket) = store.terminal_images(&left, LIMITS, Some(&mut batch)).unwrap();
        assert_eq!(batch.size_in_bytes(), before + quote.added as usize);
        assert!(store.terminal_images(&left, LIMITS, None).is_err());
        db.write(batch).unwrap();
        drop(ticket);
        drop(store);
        drop(db);
        let db = ConnBuilder::default().with_db_path(path).with_files_limit(10).build().unwrap();
        let store = DbPalwStateV2Store::new(db.clone(), CachePolicy::Count(4));
        let mut batch = WriteBatch::default();
        let before = batch.size_in_bytes();
        let exact = Limits { batch: before as u64, ..LIMITS };
        let (reapplied, ticket) = store.terminal_images(&left, exact, Some(&mut batch)).unwrap();
        assert_eq!(reapplied.added, 0);
        assert_eq!(batch.size_in_bytes(), before);
        drop(ticket);
        let changed = Fixture { rows: &[b"closed", b"paid-A", b"paid-X"], ..left };
        assert!(store.terminal_images(&changed, LIMITS, Some(&mut batch)).is_err());
        assert_eq!(batch.size_in_bytes(), before);
        assert!(store.terminal_images(&right, LIMITS, None).is_err());
        let (_, ticket) = store.terminal_images(&right, LIMITS, Some(&mut batch)).unwrap();
        db.write(batch).unwrap();
        drop(ticket);
        for branch in [&left, &right, &left] {
            let (quote, _) = store.terminal_images(branch, LIMITS, None).unwrap();
            assert_eq!((quote.bytes, quote.reserved, quote.added), (18, 18, 0));
        }
        db.delete(left.key(2).unwrap()).unwrap();
        assert!(store.terminal_images(&left, LIMITS, None).is_err());
        assert!(store.terminal_images(&right, LIMITS, None).is_ok());
    }
}
