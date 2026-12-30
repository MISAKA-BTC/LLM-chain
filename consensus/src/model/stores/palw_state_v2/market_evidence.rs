//! RFC-0018 market original store. A local write is provisional, never a
//! selected receipt. The holder must reauthenticate the selected source after
//! reading the durable bytes. Missing data pauses that holder, not consensus.
use super::{
    DatabaseStorePrefixes, DbPalwStateV2Store, Hash64, PalwChainStateV2, StoreError, StoreResult, WriteBatch,
    native_writer_is_strict_v1,
};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    palw_native_resource_v1::{actual_hard_database_quota_v1, reserve_native_requests_v1},
    palw_state_v2::moe3_order::{
        evidence::{Capacity, MAX_ORIGINAL_BYTES, Reference},
        provisional::MarketLimitsV1,
    },
};
use parking_lot::Mutex;

// Serialize read/modify/write across handles to the same PALW store.
static WRITER: Mutex<()> = Mutex::new(());
const BASE: [u8; 2] = [DatabaseStorePrefixes::PalwStateV2Tip as u8, 0x4f];
const LIMITS: MarketLimitsV1 = MarketLimitsV1::T13_MARKET_1;
const WORKSPACE: u64 = 256 * 1024;
fn unavailable(why: &str) -> StoreError {
    StoreError::LocalResourceUnavailable(format!("TB1 market evidence: {why}"))
}
fn bad() -> StoreError {
    StoreError::DataInconsistency("TB1 market evidence differs from selected original".into())
}
fn encode<T: BorshSerialize>(v: &T) -> StoreResult<Vec<u8>> {
    borsh::to_vec(v).map_err(|_| bad())
}
fn key<T: BorshSerialize>(kind: u8, id: &T) -> StoreResult<Vec<u8>> {
    let mut k = [&BASE[..], &[kind]].concat();
    k.extend_from_slice(kaspa_hashes::blake2b_512_keyed(b"MISAKA/TB1/market-local/v1", &encode(id)?).as_byte_slice());
    Ok(k)
}
fn add(a: u64, b: u64) -> StoreResult<u64> {
    a.checked_add(b).ok_or_else(bad)
}

/// Measured or reserved *other* usage under the same host's market limits,
/// including temporary files, protected old branches and replay reservations.
/// The caller must hold its quota admission ticket through synchronous commit.
#[derive(Clone, Copy, Debug)]
pub struct MarketHeadroom {
    pub other_disk_and_temporary: u64,
    pub other_peak_ram: u64,
    pub other_replay_io: u64,
    pub other_replay_ops: u64,
    pub other_replay_ms: u64,
    pub custody_replay_ms: u64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Totals {
    // Sum of full uncompressed reservations. Realization replaces its own
    // reservation only. No prospective savings are credited to admission.
    reserved: u64,
    slots: u64,
    references: u64,
    originals: u64,
    original_bytes: u64,
}
impl MarketHeadroom {
    fn admit(&self, t: Totals) -> StoreResult<()> {
        if self.custody_replay_ms == 0
            || add(self.other_peak_ram, WORKSPACE)? > LIMITS.max_ram_bytes
            || add(add(self.other_disk_and_temporary, t.reserved)?, WORKSPACE)? > LIMITS.max_disk_bytes
            || add(self.other_replay_io, t.reserved.checked_mul(2).ok_or_else(bad)?)? > LIMITS.max_io_bytes
            || add(self.other_replay_ops, t.slots.checked_mul(16).ok_or_else(bad)?)? > LIMITS.max_replay_ops
            || add(self.other_replay_ms, self.custody_replay_ms)? > LIMITS.max_replay_millis
            || t.slots > LIMITS.max_changed_keys
            || t.originals > t.references
            || t.references > t.slots
            || t.original_bytes > t.reserved
        {
            return Err(unavailable("shared market budget exhausted"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Replica {
    pub owner: Hash64,
    pub seat: u8,
    /// Distinguish concurrent import generations even at the same tip.
    pub generation: Hash64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Entry {
    replica: Replica,
    grant: Capacity,
    reference: Reference,
}
impl Entry {
    fn validate(&self) -> StoreResult<()> {
        if self.replica.generation == Hash64::default()
            || self.grant.owners.get(usize::from(self.replica.seat)) != Some(&self.replica.owner)
            || self.reference.grant != self.grant.id()
            || Some(self.reference.lease) != self.grant.lease
            || self.reference.length == 0
            || self.reference.length as usize > MAX_ORIGINAL_BYTES
        {
            return Err(bad());
        }
        Ok(())
    }
    fn reservation(&self) -> StoreResult<Vec<u8>> {
        key(b'G', &(self.replica, self.grant.parent, self.grant.root, self.grant.obligation))
    }
    fn reference(&self) -> StoreResult<Vec<u8>> {
        key(b'R', &(self.reservation()?, self.reference.source))
    }
    fn original(&self) -> StoreResult<Vec<u8>> {
        // Across obligations share only after a full byte comparison.
        // Different owners, replicas and physical generations never alias.
        key(b'O', &(self.grant.network, self.grant.genesis, self.replica, self.reference.original))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Allocation {
    grant: Capacity,
    replica: Replica,
    count: u64,
    charged: u64,
}

impl DbPalwStateV2Store {
    fn market_item<T: BorshDeserialize>(&self, k: &[u8]) -> StoreResult<Option<T>> {
        self.db.get_pinned(k)?.map(|raw| borsh::from_slice(&raw).map_err(|_| bad())).transpose()
    }
    fn market_flush(&self, batch: WriteBatch, unfilled: u64) -> StoreResult<()> {
        let size = batch.size_in_bytes() as u64;
        if size > WORKSPACE / 4 {
            return Err(unavailable("oversized batch"));
        }
        // Reservations include their original, index and reference rows.
        // WAL and in-flight temporary space coexist with the committed copy.
        if native_writer_is_strict_v1() {
            let path = self.db.native_single_directory_quota_path_v1().ok_or_else(|| unavailable("database quota provenance"))?;
            let quota = actual_hard_database_quota_v1(path).map_err(|e| unavailable(&e.to_string()))?;
            if add(unfilled, size)? > quota.headroom_bytes() / 2 {
                return Err(unavailable("host quota, pending reservations or WAL"));
            }
        }
        let mut options = rocksdb::WriteOptions::default();
        options.set_sync(true);
        self.db.write_opt(batch, &options)?;
        Ok(())
    }

    fn put_original(&self, entry: Entry, raw: &[u8], room: MarketHeadroom) -> StoreResult<()> {
        entry.validate()?;
        if raw.len() != entry.reference.length as usize {
            return Err(bad());
        }
        let rk = entry.reference()?;
        let ok = entry.original()?;
        let gk = entry.reservation()?;
        let tk = [&BASE[..], b"S"].concat();
        let old = self.market_item::<Reference>(&rk)?;
        let bytes = self.db.get_pinned(&ok)?;
        if bytes.as_ref().is_some_and(|v| v.as_ref() != raw) {
            return Err(bad());
        }
        let mut allocation = self.market_item::<Allocation>(&gk)?;
        let mut counts = self.market_item::<Totals>(&tk)?;
        if allocation.is_some_and(|a| a.grant != entry.grant || a.replica != entry.replica)
            || counts.is_none() && (allocation.is_some() || bytes.is_some())
        {
            return Err(bad());
        }
        if let Some(existing) = old {
            if existing != entry.reference
                || allocation.is_none_or(|a| a.count == 0)
                || counts.is_none_or(|n| n.references == 0 || n.originals == 0)
            {
                return Err(bad());
            }
            if bytes.is_some() {
                return Ok(());
            }
            // Interrupted local recovery or lost physical body. Refill only
            // the same verified original. Do not charge the reference twice.
            let totals = counts.ok_or_else(bad)?;
            room.admit(totals)?;
            let mut batch = WriteBatch::default();
            batch.put(&ok, raw);
            return self.market_flush(batch, totals.reserved.checked_sub(totals.original_bytes).ok_or_else(bad)?);
        }
        let t = counts.get_or_insert_with(Totals::default);
        if allocation.is_none() {
            t.reserved = add(t.reserved, entry.grant.max_bytes)?;
            t.slots = add(t.slots, entry.grant.max_records)?;
            let mut record = Allocation { grant: entry.grant, replica: entry.replica, count: 0, charged: 0 };
            record.charged = (encode(&record)?.len() + gk.len() + tk.len() + encode(t)?.len() + 64) as u64;
            allocation = Some(record);
        }
        let mut a = allocation.ok_or_else(bad)?;
        let metadata = encode(&entry.reference)?;
        // Charge every obligation its uncompressed worst case, even for a
        // physically shared body. Include row keys, framing and write index.
        a.charged = add(a.charged, (metadata.len() + raw.len() + rk.len() + ok.len() + 64) as u64)?;
        a.count = add(a.count, 1)?;
        if a.charged > entry.grant.max_bytes || a.count > entry.grant.max_records {
            return Err(unavailable("grant exhausted"));
        }
        t.references = add(t.references, 1)?;
        let mut batch = WriteBatch::default();
        if bytes.is_none() {
            t.originals = add(t.originals, 1)?;
            t.original_bytes = add(t.original_bytes, raw.len() as u64)?;
            batch.put(&ok, raw);
        }
        room.admit(*t)?;
        batch.put(rk, metadata);
        batch.put(gk, encode(&a)?);
        batch.put(tk, encode(t)?);
        self.market_flush(batch, t.reserved.checked_sub(t.original_bytes).ok_or_else(bad)?)
    }

    fn reread_original(&self, entry: Entry) -> StoreResult<Vec<u8>> {
        entry.validate()?;
        let restored = self.market_item::<Reference>(&entry.reference()?)?.ok_or_else(|| unavailable("reference needs replay"))?;
        let grant = self.market_item::<Allocation>(&entry.reservation()?)?.ok_or_else(|| unavailable("reservation needs replay"))?;
        if restored != entry.reference
            || grant.grant != entry.grant
            || grant.replica != entry.replica
            || grant.count == 0
            || grant.count > entry.grant.max_records
            || grant.charged > entry.grant.max_bytes
        {
            return Err(bad());
        }
        let bytes = self.db.get_pinned(entry.original()?)?.ok_or_else(|| unavailable("original needs reacquisition"))?;
        if bytes.len() != entry.reference.length as usize {
            return Err(bad());
        }
        Ok(bytes.to_vec())
    }

    /// The returned reference can be signed only by the selected owner.
    /// Repeating this operation after restart, reorg or IBD is idempotent
    /// for the same source, obligation and generation. No local release on
    /// expiry: an authenticated release after all holds is required.
    pub fn retain_market_original(
        &self,
        state: &PalwChainStateV2,
        grant: &Capacity,
        replica: Replica,
        source: &[u8],
        raw: &[u8],
        room: MarketHeadroom,
    ) -> StoreResult<Reference> {
        let _guard = WRITER.lock();
        let _ticket = reserve_native_requests_v1(WORKSPACE).map_err(|e| unavailable(&e.to_string()))?;
        let r = Reference::selected(state, grant, source, raw).map_err(|e| unavailable(&e.to_string()))?;
        let entry = Entry { replica, grant: *grant, reference: r };
        self.put_original(entry, raw, room)?;
        let stored = self.reread_original(entry)?;
        if stored != raw || Reference::selected(state, grant, source, &stored).map_err(|_| bad())? != r {
            return Err(bad());
        }
        Ok(r)
    }

    pub fn restore_market_original(
        &self,
        state: &PalwChainStateV2,
        grant: &Capacity,
        replica: Replica,
        source: &[u8],
        reference: Reference,
    ) -> StoreResult<Vec<u8>> {
        let _guard = WRITER.lock();
        let _ticket = reserve_native_requests_v1(WORKSPACE).map_err(|e| unavailable(&e.to_string()))?;
        let bytes = self.reread_original(Entry { replica, grant: *grant, reference })?;
        if !reference.matches(source, &bytes)
            || Reference::selected(state, grant, source, &bytes).map_err(|_| unavailable("selected history needs replay"))?
                != reference
        {
            return Err(bad());
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_state_v2::fast_vss::PhaseCutV1;
    use kaspa_database::prelude::{CachePolicy, ConnBuilder};
    fn h(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }
    fn room() -> MarketHeadroom {
        MarketHeadroom {
            other_peak_ram: 1024,
            other_disk_and_temporary: 1024,
            other_replay_io: 1024,
            other_replay_ops: 1024,
            other_replay_ms: 100,
            custody_replay_ms: 200,
        }
    }
    // DB-only fixture. The public writer additionally requires selected
    // originals signed by the original ROLE keys.
    fn fixture(n: u8) -> Entry {
        let grant = Capacity {
            network: h(1),
            genesis: h(2),
            rules: h(3),
            book: h(4),
            parent: h(5),
            root: h(6),
            model: h(7),
            opening: h(8),
            lane: 0,
            lease: Some(h(9)),
            assignment: h(10),
            owners: [h(11), h(12), h(13), h(14)],
            routes: [h(15), h(16), h(17), h(18)],
            obligation: h(n),
            funding: h(n + 1),
            fee_sompi: 1,
            max_bytes: 270_000_000,
            max_records: 40_000,
            until_daa: 1_000 + n as u64,
            until_ms: 32_000_000,
            fetch_ms: 2_000,
            handover_ms: 3_000,
            replicas: 4,
            tolerated_faults: 1,
        };
        let reference = Reference {
            grant: grant.id(),
            lease: h(9),
            model: h(7),
            opening: h(8),
            lane: 0,
            sequence: 1,
            boundary: 0,
            round: h(21),
            accepted: PhaseCutV1 { block: h(22), blue_score: 4, daa_score: 7, clock_ms: 70_000 },
            source: h(23),
            original: h(24),
            length: 5,
        };
        Entry { grant, reference, replica: Replica { owner: h(11), seat: 0, generation: h(25) } }
    }
    fn counts(store: &DbPalwStateV2Store) -> Totals {
        store.market_item(&[&BASE[..], b"S"].concat()).unwrap().unwrap()
    }
    #[test]
    fn market_original_survives_reopen_replay_and_replica_isolation() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let open = || {
            DbPalwStateV2Store::new(
                ConnBuilder::default().with_files_limit(10).with_db_path(dir.path().to_owned()).build().unwrap(),
                CachePolicy::Empty,
            )
        };
        let a = fixture(31);
        let b = fixture(33);
        let mut c = fixture(35);
        c.replica.seat = 1;
        c.replica.owner = h(12);
        let store = open();
        for entry in [a, a, b, c] {
            store.put_original(entry, b"bytes", room()).unwrap()
        }
        let total = counts(&store);
        assert_eq!((total.references, total.originals, total.original_bytes), (3, 2, 10));
        assert_eq!(total.reserved, 3 * a.grant.max_bytes);
        drop(store);
        let reopened = open();
        assert_eq!(reopened.reread_original(a).unwrap(), b"bytes");
        assert_eq!(reopened.reread_original(b).unwrap(), b"bytes");
        reopened.put_original(a, b"bytes", room()).unwrap();
        assert!(reopened.put_original(a, b"other", room()).is_err());
        let mut stale = a;
        stale.grant.until_daa += 1;
        stale.reference.grant = stale.grant.id();
        assert!(reopened.put_original(stale, b"bytes", room()).is_err());
        assert!(
            reopened
                .put_original(fixture(37), b"bytes", MarketHeadroom { other_disk_and_temporary: LIMITS.max_disk_bytes, ..room() })
                .is_err()
        );
        assert_eq!(counts(&reopened), total);
        assert!(
            reopened.retain_market_original(&PalwChainStateV2::genesis(), &a.grant, a.replica, b"source", b"bytes", room()).is_err()
        );
        reopened.db.delete(a.original().unwrap()).unwrap();
        assert!(reopened.reread_original(a).is_err());
        assert!(reopened.reread_original(b).is_err());
        assert_eq!(reopened.reread_original(c).unwrap(), b"bytes");
        reopened.put_original(a, b"bytes", room()).unwrap();
        assert_eq!(reopened.reread_original(b).unwrap(), b"bytes");
        assert_eq!(counts(&reopened), total);
    }

    #[test]
    fn evidence_cannot_consume_other_market_or_replay_budgets() {
        let t = Totals { reserved: 4_096, slots: 4, ..Totals::default() };
        room().admit(t).unwrap();
        for bad in [
            MarketHeadroom { other_disk_and_temporary: u64::MAX, ..room() },
            MarketHeadroom { other_peak_ram: LIMITS.max_ram_bytes, ..room() },
            MarketHeadroom { other_replay_io: LIMITS.max_io_bytes, ..room() },
            MarketHeadroom { other_replay_ops: LIMITS.max_replay_ops, ..room() },
            MarketHeadroom { other_replay_ms: LIMITS.max_replay_millis, ..room() },
            MarketHeadroom { custody_replay_ms: 0, ..room() },
        ] {
            assert!(bad.admit(t).is_err())
        }
    }
}
