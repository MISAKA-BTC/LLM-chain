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
        evidence::{
            Capacity, MAX_ORIGINAL_BYTES, Reference,
            batch::{CustodyBatch, MAX_BATCH},
            payment::plan::Plan,
        },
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
fn reservation_key(grant: &Capacity, replica: Replica) -> StoreResult<Vec<u8>> {
    key(b'G', &(replica, grant.parent, grant.root, grant.obligation))
}
fn manifest_key(grant: &Capacity, replica: Replica, id: Hash64) -> StoreResult<Vec<u8>> {
    key(b'B', &(reservation_key(grant, replica)?, id))
}
fn reference_key(grant: &Capacity, replica: Replica, source: Hash64) -> StoreResult<Vec<u8>> {
    key(b'R', &(reservation_key(grant, replica)?, source))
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
        reservation_key(&self.grant, self.replica)
    }
    fn reference(&self) -> StoreResult<Vec<u8>> {
        reference_key(&self.grant, self.replica, self.reference.source)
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

impl Allocation {
    fn pending(grant: Capacity, replica: Replica) -> StoreResult<Self> {
        if replica.generation == Hash64::default() || grant.owners.get(usize::from(replica.seat)) != Some(&replica.owner) {
            return Err(bad());
        }
        let mut a = Self { grant, replica, count: 0, charged: 0 };
        let size =
            encode(&a)?.len() + reservation_key(&grant, replica)?.len() + BASE.len() + 1 + encode(&Totals::default())?.len() + 64;
        a.charged = u64::try_from(size).map_err(|_| bad())?;
        if a.charged > grant.max_bytes || grant.max_records == 0 {
            return Err(bad());
        }
        Ok(a)
    }

    // Only the selected batch reader may resolve a pre-opening reservation.
    // Every field except the formerly unknown opening must still match.
    fn bind(mut self, grant: Capacity, replica: Replica, batch: bool) -> StoreResult<Self> {
        if self.count == 0 {
            if !batch || self != Self::pending(self.grant, replica)? {
                return Err(bad());
            }
            if self.grant.opening == Hash64::default() {
                self.grant.opening = grant.opening;
            }
        }
        if self.grant != grant
            || grant.opening == Hash64::default()
            || self.replica != replica
            || self.count > grant.max_records
            || self.charged > grant.max_bytes
        {
            return Err(bad());
        }
        Ok(self)
    }
}

impl DbPalwStateV2Store {
    fn market_item<T: BorshDeserialize>(&self, k: &[u8]) -> StoreResult<Option<T>> {
        self.db.get_pinned(k)?.map(|raw| borsh::from_slice(&raw).map_err(|_| bad())).transpose()
    }
    fn market_quota(&self, size: u64, unfilled: u64) -> StoreResult<()> {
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
        Ok(())
    }

    fn market_flush(&self, batch: WriteBatch, unfilled: u64) -> StoreResult<()> {
        self.market_quota(batch.size_in_bytes() as u64, unfilled)?;
        let mut options = rocksdb::WriteOptions::default();
        options.set_sync(true);
        self.db.write_opt(batch, &options)?;
        Ok(())
    }

    // The zero-count allocation uses the existing reservation key and
    // budget. Restarting a holder never buys the same bytes a second time.
    fn reserve_market_space(&self, grant: Capacity, replica: Replica, room: MarketHeadroom) -> StoreResult<()> {
        let _guard = WRITER.lock();
        let _ticket = reserve_native_requests_v1(WORKSPACE).map_err(|e| unavailable(&e.to_string()))?;
        let gk = reservation_key(&grant, replica)?;
        let tk = [&BASE[..], b"S"].concat();
        let pending = Allocation::pending(grant, replica)?;
        let mut totals = self.market_item::<Totals>(&tk)?.unwrap_or_default();
        if let Some(old) = self.market_item::<Allocation>(&gk)? {
            if old != pending || totals.reserved < grant.max_bytes || totals.slots < grant.max_records {
                return Err(bad());
            }
            room.admit(totals)?;
            return self.market_quota(0, totals.reserved.checked_sub(totals.original_bytes).ok_or_else(bad)?);
        }
        totals.reserved = add(totals.reserved, grant.max_bytes)?;
        totals.slots = add(totals.slots, grant.max_records)?;
        room.admit(totals)?;
        let mut batch = WriteBatch::default();
        batch.put(&gk, encode(&pending)?);
        batch.put(&tk, encode(&totals)?);
        self.market_flush(batch, totals.reserved.checked_sub(totals.original_bytes).ok_or_else(bad)?)?;
        if self.market_item::<Allocation>(&gk)? != Some(pending) || self.market_item::<Totals>(&tk)? != Some(totals) {
            return Err(bad());
        }
        Ok(())
    }

    /// Prepare the exact role signing message, never a signature. The
    /// caller supplies its own tested endpoint and holds quota admission.
    /// A transfer requires this replica's durable prior reservation, a
    /// synchronous original write and successful selected-state reread.
    pub fn prepare_market_consent(
        &self,
        plan: &Plan<'_>,
        replica: Replica,
        endpoint: Hash64,
        room: MarketHeadroom,
    ) -> StoreResult<(&'static [u8], Hash64)> {
        let message = plan.holder_message(replica.seat, replica.owner, endpoint).map_err(|_| bad())?;
        let grant = plan.grant();
        if let Some(batch) = plan.batch() {
            let reserved = self
                .market_item::<Allocation>(&reservation_key(grant, replica)?)?
                .ok_or_else(|| unavailable("holder reservation missing"))?;
            reserved.bind(*grant, replica, true)?;
            let id = self.retain_market_batch(plan.parent(), grant, replica, batch, room)?;
            if id != message.1 || self.reopen_market_batch(plan.parent(), grant, replica, id)? != *batch {
                return Err(bad());
            }
        } else {
            self.reserve_market_space(*grant, replica, room)?;
        }
        Ok(message)
    }

    fn put_original(&self, entry: Entry, raw: &[u8], room: MarketHeadroom) -> StoreResult<()> {
        self.put_originals(&[(entry, raw)], room)
    }

    fn put_originals(&self, items: &[(Entry, &[u8])], room: MarketHeadroom) -> StoreResult<()> {
        self.put_group(items, room, None)
    }

    /// The batch is homogeneous in storage owner, generation and grant.
    /// Keep uncommitted claims in memory, so a failed last record never
    /// leaves a partially acknowledged set or leaked reservation.
    fn put_group(&self, items: &[(Entry, &[u8])], room: MarketHeadroom, manifest: Option<&CustodyBatch>) -> StoreResult<()> {
        let first = items.first().filter(|_| items.len() <= MAX_BATCH).ok_or_else(bad)?.0;
        first.validate()?;
        let gk = first.reservation()?;
        let tk = [&BASE[..], b"S"].concat();
        let allocation =
            self.market_item::<Allocation>(&gk)?.map(|a| a.bind(first.grant, first.replica, manifest.is_some())).transpose()?;
        let counts = self.market_item::<Totals>(&tk)?;
        if allocation.is_some_and(|a| {
            counts.is_none_or(|t| t.references < a.count || t.reserved < a.grant.max_bytes || t.slots < a.grant.max_records)
        }) {
            return Err(bad());
        }
        let mut t = counts.unwrap_or_default();
        let mut a = if let Some(a) = allocation {
            a
        } else {
            t.reserved = add(t.reserved, first.grant.max_bytes)?;
            t.slots = add(t.slots, first.grant.max_records)?;
            Allocation::pending(first.grant, first.replica)?
        };
        let mut batch = WriteBatch::default();
        // An already charged object missing after interruption is restored
        // without counting a second physical body. Under a new reference
        // to a common original, still charge the logical obligation in full.
        let mut missing = std::collections::BTreeMap::<Vec<u8>, (&[u8], bool)>::new();
        let mut seen = std::collections::BTreeSet::new();
        for &(entry, raw) in items {
            entry.validate()?;
            if entry.grant != first.grant
                || entry.replica != first.replica
                || raw.len() != entry.reference.length as usize
                || !seen.insert(entry.reference.source)
            {
                return Err(bad());
            }
            let rk = entry.reference()?;
            let ok = entry.original()?;
            let old = self.market_item::<Reference>(&rk)?;
            let bytes = self.db.get_pinned(&ok)?;
            if old.is_some_and(|existing| existing != entry.reference || allocation.is_none_or(|a| a.count == 0))
                || bytes.as_ref().is_some_and(|v| v.as_ref() != raw || counts.is_none())
            {
                return Err(bad());
            }
            if bytes.is_none() {
                let (prior, charged) = missing.entry(ok.clone()).or_insert((raw, false));
                if *prior != raw {
                    return Err(bad());
                }
                *charged |= old.is_some();
            }
            if old.is_some() {
                if counts.is_none_or(|n| n.references == 0 || n.originals == 0) {
                    return Err(bad());
                }
                continue;
            }
            let metadata = encode(&entry.reference)?;
            a.charged = add(a.charged, (metadata.len() + raw.len() + rk.len() + ok.len() + 64) as u64)?;
            a.count = add(a.count, 1)?;
            if a.charged > entry.grant.max_bytes || a.count > entry.grant.max_records {
                return Err(unavailable("grant exhausted"));
            }
            t.references = add(t.references, 1)?;
            batch.put(rk, metadata);
        }
        for (ok, (raw, charged)) in missing {
            if !charged {
                t.originals = add(t.originals, 1)?;
                t.original_bytes = add(t.original_bytes, raw.len() as u64)?;
            }
            batch.put(ok, raw);
        }
        if let Some(terms) = manifest {
            let refs: Vec<_> = items.iter().map(|(e, _)| e.reference).collect();
            terms.check_references(&first.grant, &refs).map_err(|_| bad())?;
            let mk = manifest_key(&first.grant, first.replica, terms.id())?;
            match self.market_item::<CustodyBatch>(&mk)? {
                Some(old) if old != *terms || allocation.is_none() => return Err(bad()),
                Some(_) => {}
                None => {
                    let meta = encode(terms)?;
                    a.charged = add(a.charged, (mk.len() + meta.len() + 32) as u64)?;
                    if a.charged > first.grant.max_bytes {
                        return Err(unavailable("batch manifest exceeds grant"));
                    }
                    batch.put(mk, meta);
                }
            }
        }
        room.admit(t)?;
        if batch.is_empty() {
            return self.market_quota(0, t.reserved.checked_sub(t.original_bytes).ok_or_else(bad)?);
        }
        batch.put(gk, encode(&a)?);
        batch.put(tk, encode(&t)?);
        self.market_flush(batch, t.reserved.checked_sub(t.original_bytes).ok_or_else(bad)?)
    }

    /// Materialize and synchronously commit every original before a holder
    /// can return this signing digest. The compact wire terms are always
    /// rebuilt against the selected source before and after the commit.
    pub fn retain_market_batch(
        &self,
        state: &PalwChainStateV2,
        grant: &Capacity,
        replica: Replica,
        terms: &CustodyBatch,
        room: MarketHeadroom,
    ) -> StoreResult<Hash64> {
        let _guard = WRITER.lock();
        let _ticket = reserve_native_requests_v1(WORKSPACE).map_err(|e| unavailable(&e.to_string()))?;
        let selected = terms.originals(state, grant).map_err(|e| unavailable(&e.to_string()))?;
        let items: Vec<_> =
            selected.iter().map(|item| (Entry { replica, grant: *grant, reference: item.reference }, item.raw)).collect();
        self.put_group(&items, room, Some(terms))?;
        let durable = self.manifest(grant, replica, terms.id())?;
        if durable != *terms {
            return Err(bad());
        }
        self.read_batch(state, grant, replica, &durable)?;
        Ok(terms.id())
    }

    fn manifest(&self, grant: &Capacity, replica: Replica, id: Hash64) -> StoreResult<CustodyBatch> {
        let terms = self
            .market_item::<CustodyBatch>(&manifest_key(grant, replica, id)?)?
            .ok_or_else(|| unavailable("batch manifest needs replay"))?;
        if terms.id() != id || terms.grant != grant.id() {
            return Err(bad());
        }
        Ok(terms)
    }

    /// A crash between durable commit and signing leaves a recoverable
    /// manifest. Only return it after verifying each stored packet against
    /// the supplied selected state. An ID alone is never a receipt.
    pub fn reopen_market_batch(
        &self,
        state: &PalwChainStateV2,
        grant: &Capacity,
        replica: Replica,
        id: Hash64,
    ) -> StoreResult<CustodyBatch> {
        let _guard = WRITER.lock();
        let _ticket = reserve_native_requests_v1(WORKSPACE).map_err(|e| unavailable(&e.to_string()))?;
        let terms = self.manifest(grant, replica, id)?;
        self.read_batch(state, grant, replica, &terms)?;
        Ok(terms)
    }

    /// A batch remains a list of independent references. After a restart
    /// or service-side GC recover each immutable reference using its original
    /// key and the selected handoff, without consulting tentative rows.
    pub fn restore_market_batch(
        &self,
        state: &PalwChainStateV2,
        grant: &Capacity,
        replica: Replica,
        terms: &CustodyBatch,
    ) -> StoreResult<Vec<Reference>> {
        let _guard = WRITER.lock();
        let _ticket = reserve_native_requests_v1(WORKSPACE).map_err(|e| unavailable(&e.to_string()))?;
        self.read_batch(state, grant, replica, terms)
    }

    fn read_batch(
        &self,
        state: &PalwChainStateV2,
        grant: &Capacity,
        replica: Replica,
        terms: &CustodyBatch,
    ) -> StoreResult<Vec<Reference>> {
        let mut rows = Vec::with_capacity(MAX_BATCH);
        for source in terms.sources().map_err(|_| bad())? {
            let rk = reference_key(grant, replica, Reference::source_id(&source))?;
            let reference = self.market_item::<Reference>(&rk)?.ok_or_else(|| unavailable("reference needs replay"))?;
            let entry = Entry { replica, grant: *grant, reference };
            let bytes = self.reread_original(entry)?;
            if !reference.matches(&source, &bytes)
                || Reference::selected(state, grant, &source, &bytes).map_err(|_| unavailable("selected history needs replay"))?
                    != reference
            {
                return Err(bad());
            }
            rows.push(reference);
        }
        terms.check_references(grant, &rows).map_err(|_| bad())?;
        Ok(rows)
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
    fn batch_is_atomic_on_late_conflict_and_restores_shared_body_once() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let open = || {
            DbPalwStateV2Store::new(
                ConnBuilder::default().with_files_limit(10).with_db_path(dir.path().to_owned()).build().unwrap(),
                CachePolicy::Empty,
            )
        };
        let a = fixture(32);
        let mut shared = a;
        shared.reference.source = h(40);
        let mut other = a;
        other.reference.source = h(41);
        other.reference.original = h(42);
        let db = open();
        assert!(db.put_originals(&[(a, b"bytes"), (shared, b"other")], room()).is_err());
        assert!(db.put_originals(&[(a, b"bytes"), (a, b"bytes")], room()).is_err());
        assert!(db.reread_original(a).is_err());
        assert!(db.market_item::<Allocation>(&a.reservation().unwrap()).unwrap().is_none());
        assert!(db.market_item::<Totals>(&[&BASE[..], b"S"].concat()).unwrap().is_none());
        let rows = [(a, &b"bytes"[..]), (shared, &b"bytes"[..]), (other, &b"other"[..])];
        db.put_originals(&rows, room()).unwrap();
        let t = counts(&db);
        assert_eq!((t.references, t.originals, t.original_bytes, t.reserved), (3, 2, 10, a.grant.max_bytes));
        drop(db);
        let db = open();
        for (entry, bytes) in rows {
            assert_eq!(db.reread_original(entry).unwrap(), bytes)
        }
        db.db.delete(a.original().unwrap()).unwrap();
        assert!(db.reread_original(shared).is_err());
        db.put_originals(&rows, room()).unwrap();
        assert_eq!(db.reread_original(shared).unwrap(), b"bytes");
        assert_eq!(counts(&db), t);
        let mut new = other;
        new.reference.source = h(43);
        let mut stale = shared;
        stale.reference.accepted.daa_score += 1;
        assert!(db.put_originals(&[(new, b"other"), (stale, b"bytes")], room()).is_err());
        assert!(db.reread_original(new).is_err());
        assert_eq!(counts(&db), t);
    }
    #[test]
    fn maximum_batch_fits_existing_write_ceiling_and_rejects_overflow() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let db = DbPalwStateV2Store::new(
            ConnBuilder::default().with_files_limit(10).with_db_path(dir.path().to_owned()).build().unwrap(),
            CachePolicy::Empty,
        );
        let bodies: Vec<_> = (0..MAX_BATCH + 1).map(|i| vec![i as u8; MAX_ORIGINAL_BYTES]).collect();
        let rows: Vec<_> = bodies
            .iter()
            .enumerate()
            .map(|(i, body)| {
                let mut entry = fixture(35);
                entry.reference.length = body.len() as u32;
                let source =
                    [&b"FastVss/v1/ready/"[..], entry.reference.round.as_byte_slice(), &[(i / 4) as u8, (i % 4) as u8]].concat();
                entry.reference.source = Reference::source_id(&source);
                entry.reference.original = h(60 + i as u8);
                (entry, body.as_slice())
            })
            .collect();
        assert!(db.put_originals(&rows, room()).is_err());
        assert!(db.put_originals(&[], room()).is_err());
        let mut limited = rows[..MAX_BATCH].to_vec();
        for (entry, _) in &mut limited {
            entry.grant.max_records = MAX_BATCH as u64 - 1;
            entry.reference.grant = entry.grant.id();
        }
        assert!(db.put_originals(&limited, room()).is_err());
        assert!(db.reread_original(limited[0].0).is_err());
        // Assemble the compact Borsh fixture independently of the
        // production path. No selected admission is provided by a DB row.
        let first = rows[0].0;
        let slots: [[u8; 4]; MAX_BATCH] = std::array::from_fn(|i| [3, (i / 4) as u8, (i % 4) as u8, 0]);
        let references: Vec<_> = rows[..MAX_BATCH].iter().map(|(entry, _)| entry.reference).collect();
        let root = kaspa_hashes::blake2b_512_keyed(b"MISAKA/TB1/market-custody-reference-list/v1", &encode(&references).unwrap());
        let frame = encode(&(
            first.reference.lease,
            first.grant.model,
            first.grant.opening,
            first.grant.lane,
            first.grant.id(),
            first.reference.round,
            MAX_BATCH as u8,
            slots,
            root,
        ))
        .unwrap();
        let terms: CustodyBatch = borsh::from_slice(&frame).unwrap();
        let pending = Capacity { opening: Hash64::default(), ..first.grant };
        db.reserve_market_space(pending, first.replica, room()).unwrap();
        assert!(db.put_originals(&rows[..MAX_BATCH], room()).is_err());
        db.put_group(&rows[..MAX_BATCH], room(), Some(&terms)).unwrap();
        assert_eq!(counts(&db).reserved, first.grant.max_bytes);
        assert!(db.reserve_market_space(pending, first.replica, room()).is_err());
        let key = first.reservation().unwrap();
        let charged = db.market_item::<Allocation>(&key).unwrap().unwrap().charged;
        drop(db);
        let db = DbPalwStateV2Store::new(
            ConnBuilder::default().with_files_limit(10).with_db_path(dir.path().to_owned()).build().unwrap(),
            CachePolicy::Empty,
        );
        assert_eq!(db.manifest(&first.grant, first.replica, terms.id()).unwrap(), terms);
        assert!(db.reopen_market_batch(&PalwChainStateV2::genesis(), &first.grant, first.replica, terms.id()).is_err());
        db.put_group(&rows[..MAX_BATCH], room(), Some(&terms)).unwrap();
        assert_eq!(db.market_item::<Allocation>(&key).unwrap().unwrap().charged, charged);
        assert_eq!(counts(&db).references, MAX_BATCH as u64);
        for &(entry, raw) in &rows[..MAX_BATCH] {
            assert_eq!(db.reread_original(entry).unwrap(), raw)
        }
    }

    #[test]
    fn w12_market_holder_reservation_survives_restart_and_fails_closed_on_replacement() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let open = || {
            DbPalwStateV2Store::new(
                ConnBuilder::default().with_files_limit(10).with_db_path(dir.path().to_owned()).build().unwrap(),
                CachePolicy::Empty,
            )
        };
        let sample = fixture(36);
        let grant = Capacity { opening: Hash64::default(), ..sample.grant };
        let replica = sample.replica;
        let db = open();
        let full = MarketHeadroom { other_disk_and_temporary: LIMITS.max_disk_bytes, ..room() };
        assert!(db.reserve_market_space(grant, replica, full).is_err());
        assert!(db.reserve_market_space(grant, Replica { seat: 1, ..replica }, room()).is_err());
        assert!(db.market_item::<Allocation>(&sample.reservation().unwrap()).unwrap().is_none());
        db.reserve_market_space(grant, replica, room()).unwrap();
        drop(db);
        let db = open();
        db.reserve_market_space(grant, replica, room()).unwrap();
        assert!(db.reserve_market_space(grant, replica, full).is_err());
        for changed in [Capacity { funding: h(95), ..grant }, Capacity { until_daa: grant.until_daa + 1, ..grant }, sample.grant] {
            assert!(db.reserve_market_space(changed, replica, room()).is_err());
        }
        assert_eq!(counts(&db), Totals { reserved: grant.max_bytes, slots: grant.max_records, ..Default::default() });
        assert!(db.reread_original(sample).is_err());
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
