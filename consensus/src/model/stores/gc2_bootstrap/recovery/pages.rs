//! Strict, sorted native KV framing. Each page is a whole synchronous batch.
//! Only a reread of the actual prefix permits resumption after interruption.
use super::*;
use super::{availability::{self, Wait}, progress::Stage};
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use kaspa_consensus_core::palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1};
use kaspa_utils::storage_budget::{LocalVolumeHold, VolumeMargin};
use rocksdb::{WriteBatch, WriteOptions};

// Worst case while reading/writing: input, output, an encoder or growing
// local read buffer, and the native batch. Oversize pages are singletons.
fn reserve_page(bytes: usize) -> io::Result<Option<NativeDemandLeaseV1>> {
    if bytes > MAX {
        return Err(invalid("GC2 page allocation exceeds limit"));
    }
    reserve_native_pending_requests_v1(4 * bytes as u64 + (2 << 20)).map_err(availability::native)
}

const TARGET: usize = 4 << 20;
const MAX: usize = 128 << 20;
const MAX_ROWS: usize = 65536;
const MAX_PAGES: usize = 65536;
pub(super) const MANIFEST_MAX: usize = 12 << 20;

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Page {
    bytes: u32,
    rows: u32,
    sha256: String,
}

pub(super) fn validate(pages: &[Page], limit: u64) -> io::Result<u64> {
    if pages.is_empty() || pages.len() > MAX_PAGES {
        return Err(invalid("GC2 page count"));
    }
    pages.iter().try_fold(0u64, |sum, page| {
        if page.rows == 0
            || page.rows as usize > MAX_ROWS
            || page.bytes as usize > MAX
            || (page.bytes as usize > TARGET && page.rows != 1)
            || page.bytes < page.rows * 9
            || page.sha256.len() != 64
            || !page.sha256.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return Err(invalid("GC2 page extent or checksum"));
        }
        sum.checked_add(page.bytes.into()).filter(|n| *n <= limit).ok_or_else(|| unavailable("GC2 generation over operator limit"))
    })
}

fn key_ok(key: &[u8]) -> io::Result<()> {
    // Refuse local safety stops, management, address, wallet and UTXO-index
    // families. Neither export nor import may silently omit an unknown row.
    if key.first() == Some(&(DatabaseStorePrefixes::Qf1LegacySourceV1 as u8)) {
        return crate::model::stores::qf1_legacy::parse_key(key).map(|_| ());
    }
    if key.len() > 65536 || !matches!(key.first().copied(), Some(1..=33 | 40..=43 | 50 | 60..=66 | 195..=254)) {
        return Err(invalid("unrecognized or nonportable GC2 database key"));
    }
    Ok(())
}

fn describe(bytes: &[u8], rows: usize) -> Page {
    Page { bytes: bytes.len() as u32, rows: rows as u32, sha256: faster_hex::hex_string(&Sha256::digest(bytes)) }
}

fn scan(db: &DB, visit: impl FnMut(usize, Page, &[u8]) -> io::Result<()>) -> io::Result<usize> {
    scan_layout(db, None, 3, visit)
}

// A new export starts a fresh page for each store. Insertions in a
// high-churn family must not shift immutable bytes in subsequent stores.
// On import use only the independently pinned row boundaries, including
// existing inventories which span stores. Keep enforcing the byte and
// row ceilings even during repair of a locally changed staging prefix.
fn scan_layout(
    db: &DB,
    inventory: Option<&[Page]>,
    max_link_version: u16,
    visit: impl FnMut(usize, Page, &[u8]) -> io::Result<()>,
) -> io::Result<usize> {
    scan_layout_from(db, inventory, max_link_version, 0, &[], visit)
}

fn scan_layout_from(
    db: &DB, inventory: Option<&[Page]>, max_link_version: u16,
    mut index: usize, after: &[u8],
    mut visit: impl FnMut(usize, Page, &[u8]) -> io::Result<()>,
) -> io::Result<usize> {
    let mut cursor = db.raw_iterator();
    if index == 0 {
        cursor.seek_to_first();
    } else {
        cursor.seek(after);
        cursor.status().map_err(availability::database)?;
        if cursor.key() != Some(after) {
            return Err(invalid("GC2 verified prefix boundary disappeared"));
        }
        cursor.next();
    }
    while cursor.valid() {
        if index >= MAX_PAGES {
            return Err(unavailable("GC2 page inventory full"));
        }
        let mut lease = None;
        let mut page = Vec::new();
        let mut rows = 0;
        let pinned = inventory.and_then(|pages| pages.get(index));
        let row_limit = pinned.map_or(MAX_ROWS, |p| p.rows as usize);
        if !(1..=MAX_ROWS).contains(&row_limit) {
            return Err(invalid("GC2 page row limit"));
        }
        let mut family = None;
        while cursor.valid() && rows < row_limit {
            let (k, v) = cursor.item().ok_or_else(|| unavailable("GC2 inventory row unavailable"))?;
            key_ok(k)?;
            if k.first()==Some(&(DatabaseStorePrefixes::Gc2AcceptedLinksV1 as u8)) {
                crate::model::stores::gc2_ledger::check_link_extent(k,v,max_link_version).map_err(availability::completed)?;
            }
            let len = k
                .len()
                .checked_add(v.len())
                .and_then(|n| n.checked_add(8))
                .filter(|n| *n <= MAX)
                .ok_or_else(|| unavailable("GC2 row exceeds local allocation limit"))?;
            if rows > 0 && (page.len() + len > TARGET || (pinned.is_none() && family != k.first().copied())) {
                break;
            }
            if rows == 0 {
                family = k.first().copied();
                let capacity = TARGET.max(len);
                lease = reserve_page(capacity)?;
                page.try_reserve_exact(capacity).map_err(|e| Wait::Memory.error(e))?;
            }
            page.extend_from_slice(&(k.len() as u32).to_le_bytes());
            page.extend_from_slice(&(v.len() as u32).to_le_bytes());
            page.extend_from_slice(k);
            page.extend_from_slice(v);
            rows += 1;
            cursor.next();
        }
        // A failed iterator can expose a short final page. Classify the
        // underlying read error before comparing the partial page digest.
        cursor.status().map_err(availability::database)?;
        visit(index, describe(&page, rows), &page)?;
        drop(page);
        drop(lease);
        index += 1;
    }
    cursor.status().map_err(availability::database)?;
    Ok(index)
}

// Physical representation is outside the logical digest. Only ordinary
// pages can be compressed. A big singleton never allocates a second copy.
fn pack(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() > TARGET {
        return None;
    }
    let mut packed = Vec::new();
    packed.try_reserve_exact(bytes.len()).ok()?;
    packed.resize(bytes.len(), 0);
    let mut encoder = Compress::new(Compression::fast(), true);
    let status = encoder.compress(bytes, &mut packed, FlushCompress::Finish).ok()?;
    if status != Status::StreamEnd || encoder.total_in() != bytes.len() as u64 || encoder.total_out() >= bytes.len() as u64 {
        return None;
    }
    packed.truncate(encoder.total_out() as usize);
    Some(packed)
}

fn unpack(page: &Page, packed: &[u8]) -> io::Result<Vec<u8>> {
    if page.bytes as usize > TARGET || packed.len() >= page.bytes as usize {
        return Err(invalid("invalid compressed extent"));
    }
    let mut decoder = Decompress::new(true);
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(page.bytes as usize + 1).map_err(|e| Wait::Memory.error(e))?;
    bytes.resize(page.bytes as usize + 1, 0);
    let status = decoder.decompress(packed, &mut bytes, FlushDecompress::Finish).map_err(invalid)?;
    if status != Status::StreamEnd || decoder.total_in() != packed.len() as u64 || decoder.total_out() != page.bytes as u64 {
        return Err(invalid("truncated, excessive or trailing compressed GC2 data"));
    }
    bytes.truncate(page.bytes as usize);
    if describe(&bytes, page.rows as usize) != *page {
        return Err(invalid("decompressed GC2 digest mismatch"));
    }
    Ok(bytes)
}

fn link_verified(root: &Path, previous: &Path, page: &Page) -> io::Result<bool> {
    let target = root.join(&page.sha256);
    let source = previous.join(&page.sha256);
    if fs::symlink_metadata(&source).is_ok_and(|m| m.is_file()) && fs::hard_link(&source, &target).is_ok() {
        match fetch(page, &[root.to_owned()], || Ok(())) {
            Ok(Some(_)) => return Ok(true),
            Err(e) if e.kind() != io::ErrorKind::InvalidData => return Err(e),
            _ => {}
        }
        fs::remove_file(&target)?;
    }
    Ok(false)
}

fn require_export_space(root: &Path, bytes: u64) -> io::Result<LocalVolumeHold> {
    LocalVolumeHold::acquire(root, bytes, VolumeMargin { minimum: 12u64 << 30, permille: 0 }).map_err(unavailable)
}

fn write_page(root: &Path, page: &Page, bytes: &[u8]) -> io::Result<()> {
    let packed = pack(bytes);
    let mut file = fs::File::create_new(root.join(&page.sha256))?;
    file.write_all(packed.as_deref().unwrap_or(bytes))?;
    file.sync_all()
}

pub(super) fn export(db: &DB, root: &Path, limit: u64, reuse: Option<&Path>) -> io::Result<(Vec<Page>, LocalVolumeHold)> {
    // Establish actual shared extents first. Do not count a promised link
    // (in particular across volumes), or assume any compression ratio.
    let mut pages = Vec::new();
    let mut linked = Vec::new();
    let mut remaining = limit;
    let mut required = MANIFEST_MAX as u64;
    let mut space = require_export_space(root, required)?;
    scan(db, |_, page, bytes| {
        remaining = remaining.checked_sub(bytes.len() as u64).ok_or_else(|| unavailable("GC2 export limit"))?;
        let shared = match reuse {
            Some(previous) => {
                space.ensure(required).map_err(unavailable)?;
                link_verified(root, previous, &page)?
            }
            None => false,
        };
        if !shared {
            required = required.checked_add(page.bytes as u64).ok_or_else(|| unavailable("GC2 export size overflow"))?;
        }
        linked.push(shared);
        pages.push(page);
        Ok(())
    })?;
    let logical = validate(&pages, limit)?;
    space.ensure(required).map_err(unavailable)?;
    kaspa_core::info!("GC2 export logical={} linked={} uncompressed_new={} manifest_reserve={}",
        logical, logical - (required - MANIFEST_MAX as u64), required - MANIFEST_MAX as u64, MANIFEST_MAX);
    let count = scan(db, |index, page, bytes| {
        if pages.get(index) != Some(&page) {
            return Err(invalid("GC2 inventory changed during export"));
        }
        if linked[index] {
            if fetch(&page, &[root.to_owned()], || Ok(()))?.is_none() {
                return Err(unavailable("GC2 shared page changed during export"));
            }
        } else {
            space.ensure(required).map_err(unavailable)?;
            write_page(root, &page, bytes)?;
            space.finish_write(page.bytes as u64);
            required -= page.bytes as u64;
        }
        Ok(())
    })?;
    if count != pages.len() || required != MANIFEST_MAX as u64 {
        return Err(invalid("GC2 incomplete export"));
    }
    // Keep the manifest reservation through both directory barriers.
    Ok((pages, space))
}

fn decode(page: &Page, bytes: &[u8], last: &mut Vec<u8>, mut put: impl FnMut(&[u8], &[u8])) -> io::Result<()> {
    if bytes.len() != page.bytes as usize || describe(bytes, page.rows as usize) != *page {
        return Err(invalid("GC2 page digest mismatch"));
    }
    let mut tail = bytes;
    for _ in 0..page.rows {
        let mut len = [0; 4];
        tail.read_exact(&mut len).map_err(invalid)?;
        let k = u32::from_le_bytes(len) as usize;
        tail.read_exact(&mut len).map_err(invalid)?;
        let v = u32::from_le_bytes(len) as usize;
        let (key, rest) = tail.split_at_checked(k).ok_or_else(|| invalid("GC2 short key"))?;
        let (value, rest) = rest.split_at_checked(v).ok_or_else(|| invalid("GC2 short value"))?;
        key_ok(key)?;
        if key <= last.as_slice() {
            return Err(invalid("duplicate or unordered GC2 row"));
        }
        last.clear();
        last.extend_from_slice(key);
        put(key, value);
        tail = rest;
    }
    if !tail.is_empty() {
        return Err(invalid("trailing GC2 page bytes"));
    }
    Ok(())
}

fn verified_extent(page: &Page, bytes: Vec<u8>) -> io::Result<Vec<u8>> {
    if bytes.len() < page.bytes as usize {
        return unpack(page, &bytes);
    }
    if bytes.len() != page.bytes as usize || describe(&bytes, page.rows as usize) != *page {
        return Err(invalid("GC2 remote page digest mismatch"));
    }
    Ok(bytes)
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Transfer {
    pub(super) resumed_pages: usize,
    pub(super) local_pages: usize,
    pub(super) https_pages: usize,
    pub(super) attempted_reads: u64,
    pub(super) staged_bytes: u64,
}

// Startup is serial. One page may be in flight. Charge source attempts
// (even corrupt or truncated ones) at their maximum decoded length and
// charge the write separately. Do not accumulate idle credit across stalls.
struct Pace {
    rate: u64,
    next: std::time::Instant,
}
impl Pace {
    fn new(rate: u64) -> io::Result<Self> {
        if rate == 0 {
            return Err(invalid("zero GC2 I/O rate"));
        }
        Ok(Self { rate, next: std::time::Instant::now() })
    }

    fn cost(&self, bytes: u32) -> std::time::Duration {
        std::time::Duration::from_nanos((u64::from(bytes) * 1_000_000_000).div_ceil(self.rate))
    }

    fn charge(&mut self, bytes: u32, check: &mut impl FnMut() -> io::Result<()>) -> io::Result<()> {
        loop {
            check()?;
            let now = std::time::Instant::now();
            if now >= self.next {
                self.next = now.checked_add(self.cost(bytes)).ok_or_else(|| unavailable("GC2 transfer clock overflow"))?;
                return Ok(());
            }
            std::thread::sleep((self.next - now).min(std::time::Duration::from_millis(250)));
        }
    }
}

fn fetch(page: &Page, mirrors: &[PathBuf], mut before: impl FnMut() -> io::Result<()>) -> io::Result<Option<Vec<u8>>> {
    let mut unavailable_source = mirrors.is_empty();
    for root in mirrors {
        let path = root.join(&page.sha256);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                unavailable_source = true;
                continue;
            }
            Err(e) => return Err(e),
        };
        if !meta.is_file() || meta.len() > page.bytes as u64 {
            continue;
        }
        before()?;
        let read = || -> io::Result<Vec<u8>> {
            let mut raw = Vec::new();
            raw.try_reserve_exact(meta.len() as usize + 1).map_err(|e| Wait::Memory.error(e))?;
            fs::File::open(&path)?.take(meta.len() + 1).read_to_end(&mut raw)?;
            if raw.len() as u64 != meta.len() {
                return Err(Wait::Source.error("GC2 mirror changed while reading"));
            }
            verified_extent(page, raw)
        };
        match read() {
            Ok(raw) => return Ok(Some(raw)),
            Err(e) if Wait::classify(&e) == Some(Wait::Source) || e.kind() == io::ErrorKind::NotFound => unavailable_source = true,
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {}
            Err(e) => return Err(e),
        }
    }
    if unavailable_source {
        Ok(None)
    } else {
        Err(invalid("GC2 page rejected on every local mirror"))
    }
}

#[cfg(test)]
fn restore(
    db: &DB,
    pages: &[Page],
    mirrors: &[PathBuf],
    remote: &[String],
    rate: u64,
    checking: bool,
    mut progress: impl FnMut(Stage, &Transfer),
    check: impl FnMut() -> io::Result<()>,
) -> io::Result<Transfer> {
    restore_with(db, pages, mirrors, remote, rate, checking, &mut (), |_, stage, report| progress(stage, report),
        |_, wait, _| Err(wait.error("transfer interrupted")), check)
}

pub(super) fn restore_with<C>(
    db: &DB,
    pages: &[Page],
    mirrors: &[PathBuf],
    remote: &[String],
    rate: u64,
    checking: bool,
    context: &mut C,
    mut progress: impl FnMut(&mut C, Stage, &Transfer),
    mut pause: impl FnMut(&mut C, Wait, std::time::Duration) -> io::Result<()>,
    mut check: impl FnMut() -> io::Result<()>,
) -> io::Result<Transfer> {
    let mut pace = Pace::new(rate)?;
    let mut last = Vec::new();
    let mut done = 0;
    progress(context, Stage::CheckingPrefix, &Transfer::default());
    let mut repair = false;
    // Physical disk usage alone cannot bound the logical scan of a
    // compressed, pre-existing database. Limit it to the staging envelope.
    let adopted = validate(pages, u64::MAX)?;
    let mut remaining = if checking {
        adopted.checked_mul(3).and_then(|n| n.checked_add(256 << 20)).ok_or_else(|| unavailable("GC2 scan size overflow"))?
    } else {
        adopted
    };
    // Release the iterator and page lease before waiting. Keep only the
    // bounded key and row position for this open DB, never across a write.
    // After a permitted migration the scan cursor can run ahead of the
    // matching prefix. Only the latter authorizes skipping mirror pages.
    let mut sequence = db.latest_sequence_number();
    let mut scanned = 0;
    let mut boundary = Vec::new();
    super::progress::retry(context, |context| {
        if db.latest_sequence_number() != sequence {
            return Err(availability::generation_changed("GC2 staging changed before prefix resume"));
        }
        let after = boundary.clone();
        let result = scan_layout_from(db, Some(pages), 3, scanned, &after, |index, page, bytes| {
            let next = remaining.checked_sub(u64::from(page.bytes))
                .ok_or_else(|| invalid("GC2 staged inventory over limit"))?;
            pace.charge(page.bytes, &mut check)?;
            if pages.get(index) != Some(&page) {
                if !checking {
                    return Err(invalid("GC2 staged prefix does not match adopted bytes"));
                }
                repair = true;
            }
            decode(&page, bytes, &mut boundary, |_, _| {})?;
            scanned = index + 1;
            remaining = next;
            if !repair {
                last.clone_from(&boundary);
                done = scanned;
                progress(context, Stage::CheckingPrefix, &Transfer { resumed_pages: done, ..Default::default() });
            }
            Ok(())
        });
        if db.latest_sequence_number() != sequence {
            return Err(availability::generation_changed("GC2 staging changed while checking prefix"));
        }
        result
    }, &mut pause)?;
    let mut report = Transfer { resumed_pages: done, ..Default::default() };
    progress(context, Stage::Fetching, &report);
    let mut source = None;
    let mut options = WriteOptions::default();
    options.set_sync(true);
    if repair && done == pages.len() {
        // Extra whole pages strictly beyond the last adopted key.
        check()?;
        last.push(0);
        let mut batch = WriteBatch::default();
        batch.delete_range(last.as_slice(), &[255u8][..]);
        if db.latest_sequence_number() != sequence {
            return Err(availability::generation_changed("GC2 staging changed before suffix repair"));
        }
        db.write_opt(batch, &options).map_err(availability::database)?;
        sequence = db.latest_sequence_number();
    }
    for (index, page) in pages.iter().enumerate().skip(done) {
        // No write has been attempted. Keep the authenticated prefix and
        // pacing deadline, but release the page lease before any wait.
        // An ambiguous write below still requires a fresh physical scan.
        let (bytes, lease, via_https) = super::progress::retry(context, |context| {
            check()?;
            if db.latest_sequence_number() != sequence {
                return Err(availability::generation_changed("GC2 staging changed before resuming page acquisition"));
            }
            let lease = reserve_page(page.bytes as usize)?;
            let mut via_https = false;
            let local = fetch(page, mirrors, || {
                pace.charge(page.bytes, &mut check)?;
                report.attempted_reads = report.attempted_reads.saturating_add(1);
                progress(context, Stage::Fetching, &report);
                Ok(())
            });
            let missing_local = !mirrors.is_empty() && matches!(&local, Ok(None));
            let bytes = match local {
                Ok(Some(raw)) => raw,
                Err(e) if e.kind() != io::ErrorKind::InvalidData => return Err(e),
                _ if !remote.is_empty() => {
                    check()?;
                    if source.is_none() {
                        source = Some(https::Source::new(remote)?);
                    }
                    via_https = true;
                    let result = source.as_mut().ok_or_else(|| unavailable("missing remote source"))?.get(
                        &page.sha256,
                        page.bytes as usize,
                        page.bytes as usize <= TARGET,
                        &mut |starting| {
                            if !starting {
                                return check();
                            }
                            pace.charge(page.bytes, &mut check)?;
                            report.attempted_reads = report.attempted_reads.saturating_add(1);
                            progress(context, Stage::Fetching, &report);
                            Ok(())
                        },
                        |raw| verified_extent(page, raw),
                    );
                    if result.is_err() {
                        source = None;
                    }
                    result.map_err(|e| {
                        if missing_local && e.kind() == io::ErrorKind::InvalidData {
                            Wait::Source.error("GC2 HTTPS page rejected, local mirror not ready")
                        } else {
                            e
                        }
                    })?
                }
                Err(e) => return Err(e),
                Ok(None) => return Err(Wait::Source.error(format!("GC2 page {} awaits a mirror", page.sha256))),
            };
            Ok((bytes, lease, via_https))
        }, &mut pause)?;
        // Each Put needs a tag and two varints instead of two fixed u32s.
        let mut batch = WriteBatch::with_capacity_bytes(bytes.len() + 3 * page.rows as usize + 12);
        if repair {
            // A migration may have inserted, changed or deleted rows. Fetch
            // and validate the replacement first. Pair the range tombstone
            // and all replacement rows in one synchronous batch. Appending
            // zero excludes just the boundary key, preserving descendants.
            let mut high = last.clone();
            decode(page, &bytes, &mut high, |_, _| {})?;
            let mut low = last.clone();
            low.push(0);
            if index + 1 == pages.len() {
                high = vec![255];
            } else {
                high.push(0);
            }
            batch.delete_range(low, high);
        }
        decode(page, &bytes, &mut last, |k, v| batch.put(k, v))?;
        pace.charge(page.bytes, &mut check)?;
        if db.latest_sequence_number() != sequence {
            return Err(availability::generation_changed("GC2 staging changed before page write"));
        }
        if let Some(owner) = &lease {
            owner.materialized_v1();
        }
        db.write_opt(batch, &options).map_err(availability::database)?;
        // Only this synchronous batch advances our prefix. Do not adopt a
        // sequence observed after a wait or progress callback as its owner.
        sequence = db.latest_sequence_number();
        // A successful source read alone does not advance the staged prefix.
        if via_https { report.https_pages += 1; } else { report.local_pages += 1; }
        report.staged_bytes += u64::from(page.bytes);
        progress(context, Stage::Fetching, &report);
        drop(bytes);
        drop(lease);
        check()?;
        if index % 128 == 0 || index + 1 == pages.len() {
            kaspa_core::info!(
                "GC2 staged {} of {} authenticated pages (resumed {}, local {}, HTTPS {}, read attempts {}, new bytes {})",
                index + 1,
                pages.len(),
                report.resumed_pages,
                report.local_pages,
                report.https_pages,
                report.attempted_reads,
                report.staged_bytes
            );
        }
    }
    check()?;
    if db.latest_sequence_number() != sequence {
        return Err(availability::generation_changed("GC2 staging changed after final page"));
    }
    Ok(report)
}

// Exists only inside a single reopened staging handle. Never persist or
// transfer this cursor across attempts, manifests, or DB owners.
#[derive(Default)]
pub(crate) struct VerifiedPrefix {
    scope: Option<VerificationScope>,
    database: std::sync::Weak<()>,
    last: Vec<u8>,
    count: usize,
}

pub(super) struct Replay {
    pub profile: Gc2Profile,
    pub headers: DbHeadersStore,
    pub deltas: bool,
}

// A sequence number alone cannot distinguish two inventories or two
// interpretations of the same bodies. This identity is strictly local to
// the open staging handle. Never publish it as a recovery commitment.
#[derive(PartialEq, Eq)]
struct VerificationScope {
    sequence: u64,
    inventory: [u8; 32],
    max_link_version: u16,
    replay: Option<(Hash64, bool)>,
    packed_bodies: bool,
}

impl VerificationScope {
    fn capture(
        sequence: u64, pages: &[Page], max_link_version: u16, replay: Option<&Replay>, packed_bodies: bool,
    ) -> io::Result<Self> {
        use sha2::Digest;
        validate(pages, u64::MAX)?;
        let mut inventory = Sha256::new();
        for page in pages {
            inventory.update(page.bytes.to_le_bytes());
            inventory.update(page.rows.to_le_bytes());
            inventory.update(page.sha256.as_bytes());
        }
        Ok(Self {
            sequence,
            inventory: inventory.finalize().into(),
            max_link_version,
            replay: replay.map(|r| (r.profile.id(), r.deltas)),
            packed_bodies,
        })
    }
}

// scan_layout_from has already validated fixed rows and the compact extent
// against the declared version. Only compact rows need a retained header.
// Do this after all pages have landed, including when deltas are disabled.
fn verify_link(
    key: &[u8], value: &[u8], replay: Option<&Replay>, pace: &mut Pace, check: &mut impl FnMut() -> io::Result<()>,
) -> io::Result<()> {
    use crate::model::stores::gc2_ledger::{GC2_LINK_BYTES, verify_restored_link};
    use kaspa_consensus_core::palw_gc2::header::{Gc2LinkRecord, PinnedGc2Header};
    if value.len() == GC2_LINK_BYTES {
        return Ok(());
    }
    let Replay { profile, headers, .. } = replay.ok_or_else(|| invalid("GC2 compact link profile missing"))?;
    let block = Hash64::from_bytes(key[1..].try_into().map_err(|_| invalid("GC2 link key width"))?);
    let row = headers.get_header_with_block_level(block).map_err(availability::completed)?;
    let bytes = bincode::serialized_size(&row).map_err(invalid)?;
    pace.charge(u32::try_from(bytes).map_err(|_| invalid("GC2 compact link header size"))?, check)?;
    let header = row.header;
    let pinned = PinnedGc2Header::read(*profile, &header, block).map_err(|_| invalid("GC2 compact link header mismatch"))?;
    verify_restored_link(value, Gc2LinkRecord {
        version: 1,
        profile: profile.id(),
        block,
        parent: pinned.declared_security_parent(),
        parent_palw_commitment: header.palw_state_root,
        utxo_commitment: header.utxo_commitment,
        ordered_acceptance_root: pinned.effective_order(),
    }).map_err(availability::completed)
}

#[cfg(test)]
fn verify_inventory(db: &DB, pages: &[Page], rate: u64, max_link_version: u16, replay: Option<Replay>, packed_bodies: bool, check: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    verify_from(db, pages, rate, max_link_version, replay, packed_bodies, &mut VerifiedPrefix::default(), check)
}

pub(super) fn verify_from(
    db: &DB, pages: &[Page], rate: u64, max_link_version: u16,
    replay: Option<Replay>, packed_bodies: bool,
    prefix: &mut VerifiedPrefix, mut check: impl FnMut() -> io::Result<()>,
) -> io::Result<()> {
    let mut pace = Pace::new(rate)?;
    use crate::model::stores::utxo_multisets::{verify_recovery_row, REPLAY_READ_LIMIT};
    let sequence = db.latest_sequence_number();
    let scope = VerificationScope::capture(sequence, pages, max_link_version, replay.as_ref(), packed_bodies)?;
    let database = db.open_lifetime();
    if prefix.scope.as_ref().is_some_and(|saved| saved != &scope || !prefix.database.ptr_eq(&database)) {
        return Err(availability::generation_changed("GC2 staging changed before verification resumed"));
    }
    prefix.database = database;
    prefix.scope = Some(scope);
    let boundary = prefix.last.clone();
    let mut last = boundary.clone();
    let count = scan_layout_from(db, Some(pages), max_link_version, prefix.count, &boundary, |index, page, bytes| {
        pace.charge(page.bytes, &mut check)?;
        if pages.get(index) != Some(&page) {
            return Err(invalid("GC2 stored generation differs from pinned inventory"));
        }
        // Resolve dependencies only in the completed DB, never while
        // resuming an incomplete prefix (parents need not sort first).
        let mut result = Ok(());
        decode(&page, bytes, &mut last, |key, value| {
            if result.is_ok() && key.first() == Some(&(DatabaseStorePrefixes::Gc2AcceptedLinksV1 as u8)) {
                result = verify_link(key, value, replay.as_ref(), &mut pace, &mut check);
            }
            if result.is_ok() && key.first() == Some(&(DatabaseStorePrefixes::BlockTransactions as u8)) {
                result = crate::model::stores::block_transactions::verify_body_row(key, value, packed_bodies).map_err(availability::completed);
            }
            if result.is_ok() && key.first() == Some(&(DatabaseStorePrefixes::UtxoMultisets as u8)) {
                result = verify_recovery_row(db, key, value, || {
                    if !replay.as_ref().is_some_and(|r| r.deltas) { return Err(invalid("GC2 inventory does not declare accumulator deltas")); }
                    pace.charge(REPLAY_READ_LIMIT, &mut check)
                }, |block, parent, root| {
                    use kaspa_consensus_core::palw_gc2::header::PinnedGc2Header;
                    let Replay { profile, headers, .. } = replay.as_ref().ok_or_else(|| invalid("GC2 delta profile missing"))?;
                    let header = headers.get_header(block).map_err(availability::completed)?;
                    let pin = PinnedGc2Header::read(*profile, &header, block)
                        .map_err(|_| invalid("GC2 accumulator header mismatch"))?;
                    if pin.declared_security_parent() != parent || root != header.utxo_commitment
                        || block == profile.manifest().bootstrap.block {
                        return Err(invalid("GC2 accumulator differs from the accepted block"));
                    }
                    Ok(())
                });
            }
        })?;
        result?;
        if db.latest_sequence_number() != sequence {
            return Err(availability::generation_changed("GC2 staging changed before page acknowledgement"));
        }
        prefix.last.clone_from(&last);
        prefix.count = index + 1;
        Ok(())
    });
    if db.latest_sequence_number() != sequence {
        return Err(availability::generation_changed("GC2 staging changed during verification"));
    }
    if count? != pages.len() {
        return Err(invalid("GC2 staged generation incomplete"));
    }
    check()?;
    if db.latest_sequence_number() != sequence {
        return Err(availability::generation_changed("GC2 staging changed at verification boundary"));
    }
    Ok(())
}

#[cfg(test)]
fn row(k: u8) -> Vec<u8> {
    vec![1, 0, 0, 0, 1, 0, 0, 0, k, 7]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_pages_survive_rotation_and_reject_incomplete_compression() {
        let raw = vec![5u8; 8192];
        let pin = describe(&raw, 1);
        let mut packed = pack(&raw).unwrap();
        assert_eq!(unpack(&pin, &packed).unwrap(), raw);
        assert!(unpack(&pin, &packed[..packed.len() - 1]).is_err());
        let joined = [packed.as_slice(), packed.as_slice()].concat();
        assert!(verified_extent(&pin, joined).is_err());
        assert_eq!(verified_extent(&pin, packed.clone()).unwrap(), raw);
        let mut wrong = raw.clone();
        wrong[0] ^= 1;
        assert!(verified_extent(&pin, wrong).is_err());
        packed.push(0);
        assert!(unpack(&pin, &packed).is_err());
        let root = kaspa_database::utils::get_kaspa_tempdir();
        let a = root.path().join("old");
        let b = root.path().join("new");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        write_page(&a, &pin, &raw).unwrap();
        assert!(link_verified(&b, &a, &pin).unwrap());
        fs::remove_file(a.join(&pin.sha256)).unwrap();
        assert_eq!(fetch(&pin, &[b], || Ok(())).unwrap().unwrap(), raw);
    }

    #[test]
    fn failed_shared_extent_is_never_counted_as_free_or_reused() {
        let root = kaspa_database::utils::get_kaspa_tempdir();
        let old = root.path().join("old");
        let new = root.path().join("new");
        fs::create_dir(&old).unwrap();
        fs::create_dir(&new).unwrap();
        let pin = describe(&[1; 42], 1);
        assert!(!link_verified(&new, &old, &pin).unwrap());
        fs::write(old.join(&pin.sha256), [2; 42]).unwrap();
        assert!(!link_verified(&new, &old, &pin).unwrap());
        assert!(!new.join(&pin.sha256).exists());
        assert_eq!(fs::read(old.join(&pin.sha256)).unwrap(), vec![2; 42]);
        assert!(require_export_space(&new, u64::MAX).is_err());
    }

    #[test]
    fn authenticated_pages_preserve_order_across_resume() {
        let mut last = vec![];
        let first = row(1);
        let pin = describe(&first, 1);
        decode(&pin, &first, &mut last, |_, _| {}).unwrap();
        assert!(decode(&pin, &first, &mut last, |_, _| {}).is_err());
        assert!(decode(&pin, &row(2), &mut last, |_, _| {}).is_err());
        for k in [0, 67, 68, 124, 125, 128, 192, 255] {
            let b = row(k);
            assert!(decode(&describe(&b, 1), &b, &mut vec![], |_, _| {}).is_err());
        }
        let second = row(2);
        decode(&describe(&second, 1), &second, &mut last, |_, _| {}).unwrap();
    }
    #[test]
    fn digest_alone_does_not_authorize_trailing_bytes_or_excessive_lengths() {
        let mut b = row(10);
        assert!(validate(&[describe(&b, 1)], 9).is_err());
        assert_eq!(validate(&[describe(&b, 1)], 10).unwrap(), 10);
        b.push(1);
        assert!(decode(&describe(&b, 1), &b, &mut vec![], |_, _| {}).is_err());
        b[4..8].fill(255);
        assert!(decode(&describe(&b, 1), &b, &mut vec![], |_, _| {}).is_err());
        assert!(validate(&[Page { bytes: 10, rows: 1, sha256: "../".repeat(22) }], 100).is_err());
    }
}

#[cfg(test)]
mod transfer_tests {
    use super::*;
    use kaspa_database::prelude::ConnBuilder;
    #[test]
    fn transfer_rate_rounds_up_and_expiry_cancels_waiting() {
        assert!(Pace::new(0).is_err());
        let mut pace = Pace::new(3).unwrap();
        assert_eq!(pace.cost(1).as_nanos(), 333_333_334);
        assert_eq!(pace.cost(3).as_secs(), 1);
        pace.charge(MAX as u32, &mut || Ok(())).unwrap();
        let stop = pace.charge(1, &mut || Err(unavailable("expired"))).unwrap_err();
        assert_eq!(stop.kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn verification_resume_keeps_only_checked_pages_of_the_same_database_sequence() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let db = ConnBuilder::default().with_db_path(tmp.path().join("db")).with_files_limit(16).build().unwrap();
        db.put([1], [7]).unwrap();
        db.put([3], [7]).unwrap();
        let pages = [describe(&row(1), 1), describe(&row(3), 1)];
        let mut prefix = VerifiedPrefix::default();
        let interrupted = verify_from(&db, &pages, u64::MAX, 3, None, false, &mut prefix, {
            let mut first = true;
            move || if std::mem::take(&mut first) { Ok(()) } else { Err(Wait::Memory.error("lease")) }
        }).unwrap_err();
        assert_eq!(Wait::classify(&interrupted), Some(Wait::Memory));
        assert_eq!(prefix.count, 1);
        assert_eq!(prefix.last, [1]);
        verify_from(&db, &pages, u64::MAX, 3, None, false, &mut prefix, || Ok(())).unwrap();
        assert_eq!(prefix.count, 2);
        db.put([1], [8]).unwrap();
        let stale = verify_from(&db, &pages, u64::MAX, 3, None, false, &mut prefix, || Ok(())).unwrap_err();
        assert_eq!(stale.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(Wait::classify(&stale), None);
        assert_eq!(crate::pipeline::virtual_processor::VirtualStateProcessor::history_read_kind_v1(&stale),
            kaspa_consensus_core::errors::consensus::HistoryReadV1::GenerationChanged);
        assert_eq!(verify_inventory(&db, &pages, u64::MAX, 3, None, false, || Ok(())).unwrap_err().kind(),
            io::ErrorKind::InvalidData);
    }

    #[test]
    fn verified_history_prefix_binds_the_skipped_pages_and_body_contract() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let db = ConnBuilder::default().with_db_path(tmp.path().join("db")).with_files_limit(16).build().unwrap();
        db.put([1], [7]).unwrap();
        db.put([3], [7]).unwrap();
        let pages = [describe(&row(1), 1), describe(&row(3), 1)];
        let other = [describe(&row(2), 1), describe(&row(3), 1)];
        let mut prefix = VerifiedPrefix::default();
        let mut checks = 0;
        let wait = verify_from(&db, &pages, u64::MAX, 3, None, false, &mut prefix, || {
            checks += 1;
            if checks == 1 { Ok(()) } else { Err(Wait::Memory.error("lease")) }
        }).unwrap_err();
        assert_eq!(Wait::classify(&wait), Some(Wait::Memory));
        let twin = ConnBuilder::default().with_db_path(tmp.path().join("twin")).with_files_limit(16).build().unwrap();
        twin.put([2], [7]).unwrap();
        twin.put([3], [7]).unwrap();
        assert_eq!(db.latest_sequence_number(), twin.latest_sequence_number());
        let err = verify_from(&twin, &pages, u64::MAX, 3, None, false, &mut prefix, || Ok(())).unwrap_err();
        assert_eq!(crate::pipeline::virtual_processor::VirtualStateProcessor::history_read_kind_v1(&err),
            kaspa_consensus_core::errors::consensus::HistoryReadV1::GenerationChanged);
        for (source, version, packed) in [(&other, 3, false), (&pages, 2, false), (&pages, 3, true)] {
            let err = verify_from(&db, source, u64::MAX, version, None, packed, &mut prefix, || Ok(())).unwrap_err();
            assert_eq!(crate::pipeline::virtual_processor::VirtualStateProcessor::history_read_kind_v1(&err),
                kaspa_consensus_core::errors::consensus::HistoryReadV1::GenerationChanged);
            assert_eq!(prefix.count, 1);
            assert_eq!(prefix.last, [1]);
        }
        verify_from(&db, &pages, u64::MAX, 3, None, false, &mut prefix, || Ok(())).unwrap();
        assert_eq!(prefix.count, 2);
    }

    #[test]
    fn history_page_changed_during_decode_never_advances_the_cursor() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let db = ConnBuilder::default().with_db_path(tmp.path().join("db")).with_files_limit(16).build().unwrap();
        db.put([1], [7]).unwrap();
        let pages = [describe(&row(1), 1)];
        let mut prefix = VerifiedPrefix::default();
        let err = verify_from(&db, &pages, u64::MAX, 3, None, false, &mut prefix, || {
            db.put([1], [8]).unwrap();
            Ok(())
        }).unwrap_err();
        assert_eq!(crate::pipeline::virtual_processor::VirtualStateProcessor::history_read_kind_v1(&err),
            kaspa_consensus_core::errors::consensus::HistoryReadV1::GenerationChanged);
        assert_eq!(prefix.count, 0);
        assert!(prefix.last.is_empty());
    }

    #[test]
    fn compact_link_extent_and_page_digest_do_not_replace_reconstruction() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let db = ConnBuilder::default().with_db_path(tmp.path().join("db")).with_files_limit(16).build().unwrap();
        let key = [DatabaseStorePrefixes::Gc2AcceptedLinksV1 as u8; 65];
        let mut value = [0u8; 152];
        value[..8].copy_from_slice(b"MSKGCL03");
        db.put(key, value).unwrap();
        let mut pages = Vec::new();
        scan(&db, |_, page, _| { pages.push(page); Ok(()) }).unwrap();
        for version in [2, 3] {
            let error = verify_inventory(&db, &pages, u64::MAX, version, None, false, || Ok(())).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert!(error.to_string().contains(if version == 2 { "layout" } else { "profile" }));
        }
    }

    #[test]
    fn complete_inventory_rejects_missing_pages_and_malformed_legacy_body() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let db = ConnBuilder::default().with_db_path(tmp.path().join("db")).with_files_limit(16).build().unwrap();
        let key = [DatabaseStorePrefixes::BlockTransactions as u8; 65];
        db.put(key, [0xff]).unwrap();
        let mut pages = Vec::new();
        scan(&db, |_, page, _| { pages.push(page); Ok(()) }).unwrap();
        for _ in 0..2 {
            let issue = verify_inventory(&db, &pages, u64::MAX, 2, None, false, || Ok(())).unwrap_err();
            assert_eq!(issue.kind(), io::ErrorKind::InvalidData);
            assert_eq!(Wait::classify(&issue), None);
        }
        db.delete(key).unwrap();
        assert_eq!(verify_inventory(&db, &pages, u64::MAX, 2, None, false, || Ok(())).unwrap_err().kind(),
            io::ErrorKind::InvalidData);
    }

    #[test]
    fn family_rotation_reuses_later_pages_and_reopens_old_mixed_inventories() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let source = ConnBuilder::default().with_db_path(tmp.path().join("db")).with_files_limit(16).build().unwrap();
        source.put([1], [7]).unwrap();
        source.put([3], [7]).unwrap();
        let mixed = [describe(&[row(1), row(3)].concat(), 2)];
        verify_inventory(&source, &mixed, u64::MAX, 3, None, false, || Ok(())).unwrap();
        let report = restore(&source, &mixed, &[], &[], u64::MAX, false, |_, _| {}, || Ok(())).unwrap();
        assert_eq!(report.resumed_pages, 1);
        let collect = || {
            let mut pages = Vec::new();
            scan(&source, |_, page, _| { pages.push(page); Ok(()) }).unwrap();
            pages
        };
        let before = collect();
        assert_eq!(before.len(), 2);
        source.put([1, 3], [9]).unwrap();
        let after = collect();
        assert_eq!(after.len(), 2);
        assert_ne!(before[0], after[0]);
        assert_eq!(before[1], after[1]);
        verify_inventory(&source, &after, u64::MAX, 3, None, false, || Ok(())).unwrap();
        assert!(verify_inventory(&source, &mixed, u64::MAX, 3, None, false, || Ok(())).is_err());
        assert!(restore(&source, &before, &[], &[], u64::MAX, false, |_, _| {}, || Ok(())).is_err());
    }

    #[test]
    fn interrupted_migration_repair_preserves_prefix_descendants_and_clears_only_portable_gaps() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let open = |name: &str| ConnBuilder::default().with_db_path(tmp.path().join(name)).with_files_limit(16).build().unwrap();
        let source = open("source");
        let stage = open("stage");
        let mirrors = [tmp.path().join("mirror")];
        fs::create_dir(&mirrors[0]).unwrap();
        let keys: [&[u8]; 3] = [&[1], &[1, 0], &[1, 0, 0]];
        for (i, k) in keys.iter().enumerate() {
            let value = vec![i as u8; TARGET];
            source.put(*k, &value).unwrap();
            stage.put(*k, &value).unwrap();
        }
        let mut pages = Vec::new();
        scan(&source, |i, page, bytes| {
            if i == 1 {
                fs::write(mirrors[0].join(&page.sha256), bytes)?;
            }
            pages.push(page);
            Ok(())
        })
        .unwrap();
        assert_eq!(pages.len(), 3);
        stage.put([1, 0], [9]).unwrap();
        stage.put([1, 0, 0, 0], [4]).unwrap();
        assert!(restore(&stage, &pages, &mirrors, &[], u64::MAX, true, |_, _| {}, || Ok(())).is_err());
        assert_eq!(stage.get(keys[1]).unwrap().unwrap(), vec![1; TARGET]);
        assert_eq!(stage.get(keys[2]).unwrap().unwrap(), vec![2; TARGET]);
        assert!(stage.get_pinned([1, 0, 0, 0]).unwrap().is_some());
        drop(stage);
        let stage = open("stage");
        let report = restore(&stage, &pages, &mirrors, &[], u64::MAX, true, |_, _| {}, || Ok(())).unwrap();
        assert_eq!(report.resumed_pages, 3);
        assert!(stage.get_pinned([1, 0, 0, 0]).unwrap().is_none());
        verify_inventory(&stage, &pages, u64::MAX, 3, None, false, || Ok(())).unwrap();
    }

    #[test]
    fn interrupted_prefix_scan_keeps_exact_boundary_and_refuses_changed_sequence() {
        use crate::pipeline::virtual_processor::VirtualStateProcessor;
        use kaspa_consensus_core::errors::consensus::HistoryReadV1;
        for mutate in [false, true] {
            let tmp = kaspa_database::utils::get_kaspa_tempdir();
            let db = ConnBuilder::default().with_db_path(tmp.path().join("db")).with_files_limit(16).build().unwrap();
            db.put([1], [7]).unwrap();
            db.put([3], [7]).unwrap();
            let pages = [describe(&row(1), 1), describe(&row(3), 1)];
            let mut seen = Vec::new();
            let mut tick = 0usize;
            let result = restore_with(&db, &pages, &[], &[], u64::MAX, false, &mut seen,
                |seen, stage, t| if stage == Stage::CheckingPrefix { seen.push(t.resumed_pages); },
                |_, wait, _| {
                    assert_eq!(wait, Wait::Memory);
                    if mutate { db.put([1], [8]).unwrap(); }
                    Ok(())
                },
                || {
                    tick += 1;
                    if tick == 2 { Err(Wait::Memory.error("lease")) } else { Ok(()) }
                });
            if mutate {
                assert_eq!(VirtualStateProcessor::history_read_kind_v1(&result.unwrap_err()), HistoryReadV1::GenerationChanged);
                assert_eq!(seen, [0, 1]);
            } else {
                assert_eq!(result.unwrap().resumed_pages, 2);
                assert_eq!(seen, [0, 1, 2]);
            }
        }
    }

    #[test]
    fn mirror_wait_never_writes_after_same_handle_sequence_changes() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let db = ConnBuilder::default().with_db_path(tmp.path().join("db")).with_files_limit(16).build().unwrap();
        db.put([1], [7]).unwrap();
        let pages = [describe(&row(1), 1), describe(&row(3), 1)];
        let mirrors = [tmp.path().to_owned()];
        let error = restore_with(&db, &pages, &mirrors, &[], u64::MAX, false, &mut (), |_, _, _| {},
            |_, wait, _| {
                assert_eq!(wait, Wait::Source);
                db.put([1], [8]).unwrap();
                fs::write(mirrors[0].join(&pages[1].sha256), row(3))
            }, || Ok(())).unwrap_err();
        assert_eq!(crate::pipeline::virtual_processor::VirtualStateProcessor::history_read_kind_v1(&error),
            kaspa_consensus_core::errors::consensus::HistoryReadV1::GenerationChanged);
        assert!(db.get([3]).unwrap().is_none());
    }

    #[test]
    fn prefix_does_not_adopt_concurrent_writes_between_pages_or_at_completion() {
        use crate::pipeline::virtual_processor::VirtualStateProcessor;
        use kaspa_consensus_core::errors::consensus::HistoryReadV1;
        for after in [1, 2] {
            let tmp = kaspa_database::utils::get_kaspa_tempdir();
            let db = ConnBuilder::default().with_db_path(tmp.path().join("db")).with_files_limit(16).build().unwrap();
            let mirrors = [tmp.path().to_owned()];
            let pages = [describe(&row(1), 1), describe(&row(3), 1)];
            for (page, key) in pages.iter().zip([1, 3]) {
                fs::write(mirrors[0].join(&page.sha256), row(key)).unwrap();
            }
            let error = restore(&db, &pages, &mirrors, &[], u64::MAX, false, |_, report| {
                if report.local_pages == after {
                    db.put([1], [8]).unwrap();
                }
            }, || Ok(())).unwrap_err();
            assert_eq!(VirtualStateProcessor::history_read_kind_v1(&error), HistoryReadV1::GenerationChanged);
            assert_eq!(db.get([3]).unwrap().is_some(), after == 2);
        }
    }

    #[test]
    fn mirror_recovery_keeps_durable_prefix_without_rereading_or_rewriting_it() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let root = tmp.path();
        let db = ConnBuilder::default().with_db_path(root.join("db")).with_files_limit(16).build().unwrap();
        let mirrors = [root.join("mirror")];
        fs::create_dir(&mirrors[0]).unwrap();
        let bytes = |key| vec![1, 0, 0, 0, 1, 0, 0, 0, key, 7];
        let pages = [describe(&bytes(1), 1), describe(&bytes(3), 1)];
        fs::write(mirrors[0].join(&pages[0].sha256), bytes(1)).unwrap();
        let mut scans = 0;
        let result = restore_with(&db, &pages, &mirrors, &[], u64::MAX, false, &mut scans,
            |count, stage, _| { if stage == Stage::CheckingPrefix { *count += 1; } },
            |_, wait, _| {
                assert_eq!(wait, Wait::Source);
                assert_eq!(db.get([1]).unwrap(), Some(vec![7]));
                assert!(db.get([3]).unwrap().is_none());
                fs::remove_file(mirrors[0].join(&pages[0].sha256))?;
                fs::write(mirrors[0].join(&pages[1].sha256), bytes(3))
            }, || Ok(())).unwrap();
        assert_eq!(scans, 1);
        assert_eq!((result.resumed_pages, result.local_pages), (0, 2));
        verify_inventory(&db, &pages, u64::MAX, 3, None, false, || Ok(())).unwrap();
    }

    #[test]
    fn ordinary_page_fetch_distinguishes_absence_rejection_and_local_holds() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let mirrors = [tmp.path().to_owned()];
        let data = row(1);
        let page = describe(&data, 1);
        assert!(fetch(&page, &mirrors, || Ok(())).unwrap().is_none());
        let path = tmp.path().join(&page.sha256);
        fs::write(&path, row(2)).unwrap();
        let rejected = fetch(&page, &mirrors, || Ok(())).unwrap_err();
        assert_eq!(rejected.kind(), io::ErrorKind::InvalidData);
        assert_eq!(Wait::classify(&rejected), None);
        fs::write(&path, &data).unwrap();
        for reason in [Wait::Memory, Wait::Storage] {
            let denied = fetch(&page, &mirrors, || Err(reason.error("busy"))).unwrap_err();
            assert_eq!(Wait::classify(&denied), Some(reason));
        }
        let stopped = fetch(&page, &mirrors, || Err(io::ErrorKind::Interrupted.into())).unwrap_err();
        assert_eq!(stopped.kind(), io::ErrorKind::Interrupted);
        assert_eq!(fetch(&page, &mirrors, || Ok(())).unwrap(), Some(data));
    }

    #[test]
    fn missing_second_page_resumes_from_another_mirror_after_reopen() {
        let tmp = kaspa_database::utils::get_kaspa_tempdir();
        let root = tmp.path().canonicalize().unwrap();
        let mirrors = [root.join("a"), root.join("b")];
        for path in &mirrors {
            fs::create_dir(path).unwrap();
        }
        let open = |name: &str| ConnBuilder::default().with_db_path(root.join(name)).with_files_limit(16).build().unwrap();
        let source = open("source");
        source.put([1], vec![1; TARGET]).unwrap();
        source.put([3], [2]).unwrap();
        let mut pages = vec![];
        scan(&source, |i, page, bytes| {
            fs::write(mirrors[i].join(&page.sha256), bytes)?;
            pages.push(page);
            Ok(())
        })
        .unwrap();
        assert_eq!(pages.len(), 2);
        let stage = open("stage");
        let mut observed = (0, 0, 0);
        assert!(restore(&stage, &pages, &mirrors[..1], &[], u64::MAX, false,
            |_, r| observed = (r.resumed_pages, r.local_pages, r.staged_bytes), || Ok(())).is_err());
        assert_eq!(observed, (0, 1, u64::from(pages[0].bytes)));
        assert!(stage.get_pinned([1]).unwrap().is_some());
        assert!(stage.get_pinned([3]).unwrap().is_none());
        assert!(verify_inventory(&stage, &pages, u64::MAX, 3, None, false, || Ok(())).is_err());
        drop(stage);
        fs::remove_file(mirrors[0].join(&pages[0].sha256)).unwrap();
        fs::write(mirrors[0].join(&pages[1].sha256), vec![0; pages[1].bytes as usize]).unwrap();
        let stage = open("stage");
        let report = restore(&stage, &pages, &mirrors, &[], u64::MAX, false,
            |_, r| observed = (r.resumed_pages, r.local_pages, r.staged_bytes), || Ok(())).unwrap();
        assert_eq!(observed, (1, 1, u64::from(pages[1].bytes)));
        assert_eq!((report.resumed_pages, report.local_pages, report.https_pages), (1, 1, 0));
        assert_eq!((report.attempted_reads, report.staged_bytes), (2, u64::from(pages[1].bytes)));
        drop(stage);
        let stage = open("stage");
        verify_inventory(&stage, &pages, u64::MAX, 3, None, false, || Ok(())).unwrap();
        assert_eq!(stage.get([3]).unwrap().unwrap(), vec![2]);
        assert!(restore(&stage, &pages, &mirrors, &[], u64::MAX, false, |_, _| {}, || Err(unavailable("expired"))).is_err());
        stage.put([3], [3]).unwrap();
        assert!(restore(&stage, &pages, &mirrors, &[], u64::MAX, false, |_, _| {}, || Ok(())).is_err());
        assert!(restore(&stage, &pages, &mirrors[..1], &[], u64::MAX, true, |_, _| {}, || Ok(())).is_err());
        assert_eq!(stage.get([3]).unwrap().unwrap(), vec![3]);
        stage.put([4], [4]).unwrap();
        stage.put([67], [1]).unwrap();
        assert!(restore(&stage, &pages, &mirrors, &[], u64::MAX, true, |_, _| {}, || Ok(())).is_err());
        assert_eq!(stage.get([3]).unwrap().unwrap(), vec![3]);
        assert!(stage.get_pinned([67]).unwrap().is_some());
        stage.delete([67]).unwrap();
        let report = restore(&stage, &pages, &mirrors, &[], u64::MAX, true, |_, _| {}, || Ok(())).unwrap();
        assert_eq!(report.resumed_pages, 1);
        drop(stage);
        let stage = open("stage");
        verify_inventory(&stage, &pages, u64::MAX, 3, None, false, || Ok(())).unwrap();
        assert!(stage.get_pinned([4]).unwrap().is_none());
        assert_eq!(stage.get([3]).unwrap().unwrap(), vec![2]);
    }
}
