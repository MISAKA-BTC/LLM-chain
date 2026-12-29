//! Whole managed-copy reclamation requires the exact selected/finalized fast
//! release. The sealed plan survives a crash; a tombstone prevents old restores.
//! Only files in the pinned inventory (plus its original G14 data alias) qualify.
use super::super::payload_retirement::{self, PayloadRetirementV1};
use super::*;
use kaspa_consensus_core::palw_state_v2::court6h::PayloadReleaseReceiptV1;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseProof {
    pub kind: String,
    pub version: u32,
    pub claim_id: Hash64,
    pub genesis: Hash64,
    pub release: bool,
    pub finalized_anchor: Hash64,
    pub selected_state_root: Hash64,
    pub finalized_state_root: Hash64,
    pub rollback_floor: Hash64,
    pub release_id: Hash64,
    pub payload_release: PayloadReleaseReceiptV1,
}
impl ReleaseProof {
    pub fn validate(&self, claim: Hash64, genesis: Hash64) -> io::Result<()> {
        let r = &self.payload_release;
        if self.kind != "palwCourtArchiveRelease"
            || self.version != 3
            || !self.release
            || self.claim_id != claim
            || self.genesis != genesis
            || r.claim != claim
            || r.terminal.claim != claim
            || r.terminal.profile != r.profile
            || self.finalized_anchor == Hash64::default()
            || self.selected_state_root == Hash64::default()
            || self.finalized_state_root == Hash64::default()
            || r.released_block == Hash64::default()
            || self.rollback_floor != r.released_block
            || r.id()? != self.release_id
            || r.compact_obligations_root == Hash64::default()
            || r.version != 3
            || r.public_window == Hash64::default()
            || r.public_window_opened_ms.checked_add(21_600_000) != Some(r.public_window_closed_ms)
            || r.released_ms < r.public_window_closed_ms
            || r.terminal.closed_ms < r.public_window_closed_ms
            || r.pins_at_release.required()
            || r.terminal.kind == kaspa_consensus_core::palw_state_v2::court6h::CourtTerminalKindV1::ClosedUnresolved
        {
            return Err(invalid("missing matching finalized fast release and rollback frontier"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Location {
    Hot,
    Cold,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CopyEntry {
    location: Location,
    entry: Entry,
    device: u64,
    inode: u64,
    allocated_bytes: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Volume {
    device: u64,
    location: Location,
    available_before: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    version: u32,
    genesis: Hash64,
    claim: Hash64,
    inventory_digest: String,
    release_id: Hash64,
    rollback_floor: Hash64,
    copies: Vec<CopyEntry>,
    volumes: Vec<Volume>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GcReceipt {
    pub version: u32,
    pub claim: Hash64,
    pub genesis: Hash64,
    pub release_id: Hash64,
    pub rollback_floor: Hash64,
    pub selected_state_root: Hash64,
    pub finalized_state_root: Hash64,
    pub inventory_digest: String,
    pub removed_paths: usize,
    pub allocated_bytes_before: u64,
    pub observed_free_bytes_increase: u64,
    pub retained_gc_journal_bytes: u64,
    pub volumes: Vec<VolumeObservation>,
    pub physical_gc_done: bool,
    pub completed_wall_ms: u64,
}

/// Filesystem observations are checked independently on each managed volume.
/// Other writers may decrease available space; such a run stays unconfirmed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VolumeObservation {
    pub device: u64,
    pub available_before: u64,
    pub available_after: u64,
    pub payload_allocated_bytes: u64,
    pub retained_gc_journal_bytes: u64,
    pub observed_free_bytes_increase: u64,
    pub physical_gc_done: bool,
}

fn capacity_observed(payload: u64, overhead: u64, before: u64, after: u64) -> bool {
    payload == 0 || (after > before && after.saturating_sub(before).saturating_add(overhead) >= payload)
}

impl GcReceipt {
    fn check_capacity(&self, plan: &Plan, unique: &BTreeMap<(u64, u64), u64>) -> io::Result<()> {
        // An interruption can leave the fixed-size placeholder on either
        // volume. It contains no sampled bytes and can never grant credit.
        if self.selected_state_root == Hash64::default() || self.finalized_state_root == Hash64::default() {
            return Err(invalid("missing GC publication identity"));
        }
        if self.volumes.is_empty() {
            if self.physical_gc_done || self.observed_free_bytes_increase != 0 || self.retained_gc_journal_bytes != 0 {
                return Err(invalid("unmeasured GC receipt claims capacity"));
            }
            return Ok(());
        }
        let mut observed = 0u64;
        let mut retained = 0u64;
        for (v, expected) in self.volumes.iter().zip(&plan.volumes) {
            let payload = unique
                .iter()
                .filter(|((dev, _), _)| *dev == expected.device)
                .try_fold(0u64, |sum, (_, bytes)| sum.checked_add(*bytes))
                .ok_or_else(|| invalid("GC payload sum overflow"))?;
            if v.device != expected.device
                || v.available_before != expected.available_before
                || v.payload_allocated_bytes != payload
                || v.observed_free_bytes_increase != v.available_after.saturating_sub(v.available_before)
                || v.physical_gc_done != capacity_observed(payload, v.retained_gc_journal_bytes, v.available_before, v.available_after)
            {
                return Err(invalid("inconsistent GC volume observation"));
            }
            observed = observed.checked_add(v.observed_free_bytes_increase).ok_or_else(|| invalid("GC free-space sum overflow"))?;
            retained = retained.checked_add(v.retained_gc_journal_bytes).ok_or_else(|| invalid("GC metadata sum overflow"))?;
        }
        if self.volumes.len() != plan.volumes.len()
            || self.observed_free_bytes_increase != observed
            || self.retained_gc_journal_bytes != retained
            || self.physical_gc_done != self.volumes.iter().all(|v| v.physical_gc_done)
        {
            return Err(invalid("inconsistent GC receipt totals"));
        }
        Ok(())
    }
}

// A measurement may advance from pending to confirmed on a later holder tick.
// The immutable plan and retirement fence remain untouched. Replacing this
// compact observation never grants deletion authority or changes its scope.
fn save_observation(dir: &Path, name: &str, receipt: &GcReceipt) -> io::Result<()> {
    let bytes = serde_json::to_vec(receipt)?;
    if bytes.len() > 16_384 {
        return Err(invalid("oversized GC observation"));
    }
    let dest = dir.join(name);
    if let Some(old) = read_json::<GcReceipt>(&dest)? {
        if old.claim != receipt.claim
            || old.genesis != receipt.genesis
            || old.release_id != receipt.release_id
            || old.rollback_floor != receipt.rollback_floor
            || old.inventory_digest != receipt.inventory_digest
            || old.physical_gc_done && &old != receipt
        {
            return Err(invalid("GC observation changes its immutable authority"));
        }
    }
    let mut file = NamedTempFile::new_in(dir)?;
    file.write_all(&bytes)?;
    // A fixed allocation prevents the final true/false or timestamp from
    // consuming another data block after the free-space observation.
    file.write_all(&vec![b' '; 16_384 - bytes.len()])?;
    file.as_file().sync_all()?;
    file.persist(&dest).map_err(|e| e.error)?;
    File::open(dir)?.sync_all()
}

fn compact_allocations(a: &Archive) -> io::Result<BTreeMap<u64, u64>> {
    let mut inodes = BTreeMap::new();
    for dir in [&a.dir, &a.cold] {
        for name in [marker(a), done_marker(a), payload_retirement::filename(a.claim)] {
            match regular(&dir.join(name)) {
                Ok(file) => {
                    let m = file.metadata()?;
                    inodes
                        .insert((m.dev(), m.ino()), m.blocks().checked_mul(512).ok_or_else(|| invalid("GC metadata size overflow"))?);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
        }
    }
    let mut result = BTreeMap::<u64, u64>::new();
    for ((dev, _), bytes) in inodes {
        let count = result.entry(dev).or_default();
        *count = count.checked_add(bytes).ok_or_else(|| invalid("GC metadata sum overflow"))?;
    }
    Ok(result)
}

fn marker(a: &Archive) -> String {
    format!("gc-{}", inventory_name(a.genesis, a.claim))
}
fn done_marker(a: &Archive) -> String {
    format!("gc-done-{}", inventory_name(a.genesis, a.claim))
}
fn location<'a>(a: &'a Archive, where_: Location) -> &'a Path {
    match where_ {
        Location::Hot => &a.dir,
        Location::Cold => &a.cold,
    }
}
fn read_json<T: for<'a> Deserialize<'a>>(path: &Path) -> io::Result<Option<T>> {
    let mut file = match regular(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    std::io::Read::by_ref(&mut file).take(65_537).read_to_end(&mut bytes)?;
    if bytes.len() > 65_536 {
        return Err(invalid("oversized managed GC journal"));
    }
    serde_json::from_slice(&bytes).map(Some).map_err(io::Error::other)
}
fn persist<T: Serialize>(dir: &Path, name: &str, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(value)?;
    let dest = dir.join(name);
    if let Ok(mut existing) = regular(&dest) {
        let mut raw = Vec::new();
        existing.take(65_537).read_to_end(&mut raw)?;
        return if raw == bytes { Ok(()) } else { Err(invalid("conflicting managed GC journal")) };
    }
    let mut file = NamedTempFile::new_in(dir)?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(&dest).map_err(|e| e.error)?;
    File::open(dir)?.sync_all()
}
fn free_bytes(dir: &Path) -> io::Result<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(dir.as_os_str().as_bytes()).map_err(|_| invalid("invalid storage path"))?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let stat = unsafe { stat.assume_init() };
    (stat.f_bavail as u64).checked_mul(stat.f_frsize as u64).ok_or_else(|| invalid("storage free-space overflow"))
}

/// A local tombstone is a restore fence, never a consensus Court verdict.
pub(super) fn refuse_expired_restore(a: &Archive) -> io::Result<()> {
    for dir in [&a.dir, &a.cold] {
        payload_retirement::require_available(dir, a.claim)?;
        if read_json::<Plan>(&dir.join(marker(a)))?.is_some() || read_json::<GcReceipt>(&dir.join(done_marker(a)))?.is_some() {
            return Err(invalid(
                "HistoricalMaterialUnavailable: managed payload was released; restore requires a checkpoint at or after its rollback frontier",
            ));
        }
    }
    Ok(())
}

fn append_copy(a: &Archive, copies: &mut Vec<CopyEntry>, loc: Location, e: Entry, required: bool) -> io::Result<()> {
    let path = location(a, loc).join(&e.name);
    let file = match regular(&path) {
        Ok(file) => file,
        Err(err) if !required && err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    check(&path, &e)?;
    let m = file.metadata()?;
    copies.push(CopyEntry {
        location: loc,
        entry: e,
        device: m.dev(),
        inode: m.ino(),
        allocated_bytes: m.blocks().checked_mul(512).ok_or_else(|| invalid("allocated size overflow"))?,
    });
    Ok(())
}

fn prepare(a: &Archive, proof: &ReleaseProof, raw: &[u8], inv: &Inventory) -> io::Result<Plan> {
    let mut copies = Vec::new();
    for e in &inv.entries {
        append_copy(a, &mut copies, Location::Hot, e.clone(), false)?;
        append_copy(a, &mut copies, Location::Cold, e.clone(), true)?;
        if let Some(duty) = &e.duty_journal {
            let mut alias = e.clone();
            alias.name = duty.clone();
            append_copy(a, &mut copies, Location::Hot, alias, false)?;
        }
    }
    // Every hardlink must be in this exact inventory. A legacy/shared owner
    // retains the entire copy; GC never guesses that another alias is unused.
    let mut owners = BTreeMap::<(u64, u64), usize>::new();
    for c in &copies {
        *owners.entry((c.device, c.inode)).or_default() += 1;
    }
    for c in &copies {
        let m = regular(&location(a, c.location).join(&c.entry.name))?.metadata()?;
        if m.nlink() != owners[&(c.device, c.inode)] as u64 {
            return Err(invalid("managed payload has a legacy or unlisted shared hardlink"));
        }
    }
    let mut volumes = Vec::new();
    for loc in [Location::Hot, Location::Cold] {
        let dir = location(a, loc);
        let device = fs::metadata(dir)?.dev();
        if !volumes.iter().any(|v: &Volume| v.device == device) {
            volumes.push(Volume { device, location: loc, available_before: free_bytes(dir)? });
        }
    }
    Ok(Plan {
        version: 1,
        genesis: a.genesis,
        claim: a.claim,
        inventory_digest: blake2b_simd::blake2b(raw).to_hex().to_string(),
        release_id: proof.release_id,
        rollback_floor: proof.rollback_floor,
        copies,
        volumes,
    })
}

fn validate_plan(a: &Archive, p: &Plan, proof: &ReleaseProof, raw: &[u8], inv: &Inventory) -> io::Result<()> {
    if p.version != 1
        || p.genesis != a.genesis
        || p.claim != a.claim
        || p.release_id != proof.release_id
        || p.rollback_floor != proof.rollback_floor
        || p.inventory_digest != blake2b_simd::blake2b(raw).to_hex().to_string()
        || p.copies.is_empty()
        || p.copies.len() > 7
        || p.volumes.is_empty()
        || p.volumes.len() > 2
    {
        return Err(invalid("managed GC plan no longer matches its sealed authority"));
    }
    // A crash may leave only one plan. Never bless that plan as the
    // second copy unless it still covers both volumes and the sealed data.
    let mut devices = std::collections::BTreeSet::new();
    for volume in &p.volumes {
        if !devices.insert(volume.device) || fs::metadata(location(a, volume.location))?.dev() != volume.device {
            return Err(invalid("managed GC volume changed since marking"));
        }
    }
    for dir in [&a.dir, &a.cold] {
        if !devices.contains(&fs::metadata(dir)?.dev()) {
            return Err(invalid("managed GC plan omitted a volume"));
        }
    }
    let mut names = std::collections::BTreeSet::new();
    let mut extents = BTreeMap::new();
    for copy in &p.copies {
        // After an interrupted release the first link may already be
        // gone. Reject impossible identities before publishing the plan
        // to the other volume or recording a retirement.
        let extent = (copy.allocated_bytes, copy.entry.bytes, copy.entry.digest.to_ascii_lowercase());
        if extents.get(&(copy.device, copy.inode)).is_some_and(|old| old != &extent) {
            return Err(invalid("conflicting linked payloads in GC plan"));
        }
        extents.insert((copy.device, copy.inode), extent);
        if fs::metadata(location(a, copy.location))?.dev() != copy.device
            || !names.insert((matches!(copy.location, Location::Hot), copy.entry.name.clone()))
            || !inv.entries.iter().any(|e| {
                e == &copy.entry
                    || (copy.location == Location::Hot
                        && e.duty_journal.as_ref() == Some(&copy.entry.name)
                        && e.bytes == copy.entry.bytes
                        && e.digest == copy.entry.digest
                        && e.duty_journal == copy.entry.duty_journal)
            })
        {
            return Err(invalid("GC plan contains an unpinned filename"));
        }
    }
    for e in &inv.entries {
        if !names.contains(&(false, e.name.clone())) {
            return Err(invalid("managed GC plan omitted a sealed cold copy"));
        }
    }
    // Reject even a previously absent role that appeared after sealing.
    // Such an owner needs reconciliation, never an old release permit.
    let roles = super::names(a.claim);
    for (hot, dir) in [(true, &a.dir), (false, &a.cold)] {
        let aliases = inv.entries.iter().filter_map(|e| e.duty_journal.as_ref()).filter(|_| hot);
        for name in roles.iter().chain(aliases) {
            if !names.contains(&(hot, name.clone())) {
                match fs::symlink_metadata(dir.join(name)) {
                    Err(err) if err.kind() == io::ErrorKind::NotFound => (),
                    Err(err) => return Err(err),
                    Ok(_) => return Err(invalid("unmarked archive copy requires reconciliation")),
                }
            }
        }
    }
    Ok(())
}

// Even an unmeasured placeholder follows directory sync of every unlink.
// A path found again after this boundary is a new conflict, never an
// outstanding unlink on the original plan (inode numbers can be reused).
fn require_unlinked(a: &Archive, plan: &Plan) -> io::Result<()> {
    for copy in &plan.copies {
        match fs::symlink_metadata(location(a, copy.location).join(&copy.entry.name)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
            Ok(_) => return Err(invalid("retired payload reappeared after GC")),
        }
    }
    Ok(())
}

pub(super) fn run_checked(
    a: &Archive,
    proof: ReleaseProof,
    mut read: impl FnMut() -> io::Result<ReleaseProof>,
) -> io::Result<GcReceipt> {
    proof.validate(a.claim, a.genesis)?;
    let _guard = a.lock()?;
    let pins = super::pin_payloads(&[&a.dir, &a.cold], a.claim, libc::LOCK_EX)?;
    let raw = inventory_bytes(&a.inventory_at(&a.dir)?)?;
    let inv = a.decode(&raw)?;
    if inventory_bytes(&a.inventory_at(&a.cold)?)? != raw {
        return Err(invalid("managed GC backup inventory changed"));
    }
    let mut recheck = || {
        let latest = read()?;
        latest.validate(a.claim, a.genesis)?;
        if latest.release_id != proof.release_id || latest.rollback_floor != proof.rollback_floor {
            return Err(invalid("native release changed during managed GC"));
        }
        if inventory_bytes(&a.inventory_at(&a.dir)?)? != raw || inventory_bytes(&a.inventory_at(&a.cold)?)? != raw {
            return Err(invalid("managed GC inventories changed during release"));
        }
        Ok(latest)
    };
    let hot: Option<Plan> = read_json(&a.dir.join(marker(a)))?;
    let cold: Option<Plan> = read_json(&a.cold.join(marker(a)))?;
    if hot.is_some() && cold.is_some() && hot != cold {
        return Err(invalid("conflicting GC recovery plans"));
    }
    let plan = match hot.or(cold) {
        Some(plan) => plan,
        None => {
            // Once the durable fence exists, reconstructing a new plan
            // from survivors loses removed copies and the free-space baseline.
            refuse_expired_restore(a)?;
            prepare(a, &proof, &raw, &inv)?
        }
    };
    validate_plan(a, &plan, &proof, &raw, &inv)?;
    recheck()?;
    persist(&a.dir, &marker(a), &plan)?;
    persist(&a.cold, &marker(a), &plan)?;
    recheck()?;
    let retirement = PayloadRetirementV1::from_release(a.genesis, &proof.payload_release, plan.inventory_digest.clone())?;
    for dir in [&a.dir, &a.cold] {
        persist(dir, &payload_retirement::filename(a.claim), &retirement)?;
    }
    let mut unique = BTreeMap::new();
    for c in &plan.copies {
        if unique.insert((c.device, c.inode), c.allocated_bytes).is_some_and(|old| old != c.allocated_bytes) {
            return Err(invalid("inconsistent allocation of a shared GC copy"));
        }
    }
    let allocated_bytes_before =
        unique.values().try_fold(0u64, |n, b| n.checked_add(*b)).ok_or_else(|| invalid("GC byte count overflow"))?;
    // Either copy may have reached disk before power loss. A pending copy
    // is superseded only by a matching, independently consistent receipt.
    let hot_done = read_json::<GcReceipt>(&a.dir.join(done_marker(a)))?;
    let cold_done = read_json::<GcReceipt>(&a.cold.join(done_marker(a)))?;
    for done in hot_done.iter().chain(cold_done.iter()) {
        if done.version != 1
            || done.removed_paths != plan.copies.len()
            || done.allocated_bytes_before != allocated_bytes_before
            || done.claim != a.claim
            || done.genesis != a.genesis
            || done.release_id != plan.release_id
            || done.rollback_floor != plan.rollback_floor
            || done.inventory_digest != plan.inventory_digest
        {
            return Err(invalid("conflicting completed GC receipt"));
        }
        done.check_capacity(&plan, &unique)?;
    }
    if hot_done.is_some() || cold_done.is_some() {
        require_unlinked(a, &plan)?;
    }
    if let (Some(hot), Some(cold)) = (&hot_done, &cold_done) {
        if hot.physical_gc_done && cold.physical_gc_done && hot != cold {
            return Err(invalid("conflicting final hot and cold GC observations"));
        }
    }
    if let Some(done) = hot_done.iter().chain(cold_done.iter()).find(|r| r.physical_gc_done) {
        recheck()?;
        validate_plan(a, &plan, &proof, &raw, &inv)?;
        require_unlinked(a, &plan)?;
        if !hot_done.as_ref().is_some_and(|r| r.physical_gc_done) {
            save_observation(&a.dir, &done_marker(a), done)?;
        }
        if !cold_done.as_ref().is_some_and(|r| r.physical_gc_done) {
            save_observation(&a.cold, &done_marker(a), done)?;
        }
        return Ok((*done).clone());
    }
    let mut remaining = BTreeMap::<(u64, u64), u64>::new();
    for c in &plan.copies {
        match regular(&location(a, c.location).join(&c.entry.name)) {
            Ok(file) => {
                let m = file.metadata()?;
                if (m.dev(), m.ino()) != (c.device, c.inode) || m.blocks().checked_mul(512) != Some(c.allocated_bytes) {
                    return Err(invalid("marked copy changed identity or allocation"));
                }
                *remaining.entry((c.device, c.inode)).or_default() += 1;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    for c in &plan.copies {
        match regular(&location(a, c.location).join(&c.entry.name)) {
            Ok(file) if Some(file.metadata()?.nlink()) != remaining.get(&(c.device, c.inode)).copied() => {
                return Err(invalid("a legacy or unmanaged hardlink now pins this payload"));
            }
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    for c in &plan.copies {
        let path = location(a, c.location).join(&c.entry.name);
        match regular(&path) {
            Ok(file) => {
                let m = file.metadata()?;
                if (m.dev(), m.ino()) != (c.device, c.inode) {
                    return Err(invalid("GC file identity changed after marking"));
                }
                check(&path, &c.entry)?;
                recheck()?;
                validate_plan(a, &plan, &proof, &raw, &inv)?;
                let links = remaining.get_mut(&(c.device, c.inode)).ok_or_else(|| invalid("unmarked managed GC copy"))?;
                let current = regular(&path)?.metadata()?;
                if (current.dev(), current.ino()) != (c.device, c.inode)
                    || current.len() != c.entry.bytes
                    || current.blocks().checked_mul(512) != Some(c.allocated_bytes)
                    || current.nlink() != *links
                    || (current.mtime(), current.mtime_nsec()) != (m.mtime(), m.mtime_nsec())
                {
                    return Err(invalid("managed copy or shared ownership changed before deletion"));
                }
                fs::remove_file(path)?;
                *links = links.checked_sub(1).ok_or_else(|| invalid("managed GC reference underflow"))?;
                if file.metadata()?.nlink() != *links {
                    return Err(invalid("shared ownership changed during deletion"));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    for dir in [&a.dir, &a.cold] {
        File::open(dir)?.sync_all()?;
    }
    if remaining.values().any(|&n| n != 0) {
        return Err(invalid("managed GC copy disappeared during deletion"));
    }
    // Both retirement fences and the last unlink are durable. Keep the
    // directory locks but release unlinked inodes before sampling free space.
    drop(pins);
    let proof = recheck()?;
    validate_plan(a, &plan, &proof, &raw, &inv)?;
    require_unlinked(a, &plan)?;
    let completed_wall_ms =
        u64::try_from(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(io::Error::other)?.as_millis())
            .map_err(|_| invalid("wall clock overflow"))?;
    let mut receipt = GcReceipt {
        version: 1,
        claim: a.claim,
        genesis: a.genesis,
        release_id: plan.release_id,
        rollback_floor: plan.rollback_floor,
        selected_state_root: proof.selected_state_root,
        finalized_state_root: proof.finalized_state_root,
        inventory_digest: plan.inventory_digest.clone(),
        removed_paths: plan.copies.len(),
        allocated_bytes_before,
        observed_free_bytes_increase: 0,
        retained_gc_journal_bytes: 0,
        volumes: Vec::new(),
        physical_gc_done: false,
        completed_wall_ms,
    };
    // Account for compact retirement metadata before measuring reclamation.
    // Missing payload files never constitute this capacity observation.
    save_observation(&a.dir, &done_marker(a), &receipt)?;
    save_observation(&a.cold, &done_marker(a), &receipt)?;
    let overhead = compact_allocations(a)?;
    for v in &plan.volumes {
        let payload = unique
            .iter()
            .filter(|((dev, _), _)| *dev == v.device)
            .try_fold(0u64, |n, (_, b)| n.checked_add(*b))
            .ok_or_else(|| invalid("GC volume size overflow"))?;
        let retained = overhead.get(&v.device).copied().unwrap_or(0);
        let after = free_bytes(location(a, v.location))?;
        let freed = after.saturating_sub(v.available_before);
        receipt.observed_free_bytes_increase =
            receipt.observed_free_bytes_increase.checked_add(freed).ok_or_else(|| invalid("GC free-space sum overflow"))?;
        receipt.retained_gc_journal_bytes =
            receipt.retained_gc_journal_bytes.checked_add(retained).ok_or_else(|| invalid("GC metadata sum overflow"))?;
        receipt.volumes.push(VolumeObservation {
            device: v.device,
            available_before: v.available_before,
            available_after: after,
            payload_allocated_bytes: payload,
            retained_gc_journal_bytes: retained,
            observed_free_bytes_increase: freed,
            physical_gc_done: capacity_observed(payload, retained, v.available_before, after),
        });
    }
    recheck()?;
    validate_plan(a, &plan, &proof, &raw, &inv)?;
    require_unlinked(a, &plan)?;
    receipt.physical_gc_done = receipt.volumes.iter().all(|v| v.physical_gc_done);
    receipt.check_capacity(&plan, &unique)?;
    save_observation(&a.dir, &done_marker(a), &receipt)?;
    save_observation(&a.cold, &done_marker(a), &receipt)?;
    Ok(receipt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_state_v2::court6h::{CourtTerminalKindV1, CourtTerminalReceiptV1, FinancialDispositionV1};

    fn run(a: &Archive, proof: ReleaseProof) -> io::Result<GcReceipt> {
        run_checked(a, proof.clone(), || Ok(proof.clone()))
    }

    fn fixture() -> ([tempfile::TempDir; 2], Archive, ReleaseProof) {
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let h = Hash64::from_u64_word;
        let a = Archive::open(&ArchivePaths {
            claim: h(2),
            genesis: h(1),
            directory: dirs[0].path().into(),
            backup: dirs[1].path().into(),
        })
        .unwrap();
        let [tiles, original, panel] = names(a.claim);
        let duty = format!("g14-{}.jsonl", h(3));
        fs::write(a.dir.join(tiles), vec![7u8; 65_536]).unwrap();
        fs::write(a.dir.join(original), b"producer data").unwrap();
        fs::write(a.dir.join(&duty), b"replay data").unwrap();
        fs::hard_link(a.dir.join(duty), a.dir.join(panel)).unwrap();
        fs::write(a.dir.join("signing-journal.jsonl"), b"permanent signing history").unwrap();
        a.save().unwrap();
        let release = PayloadReleaseReceiptV1 {
            version: 3,
            claim: a.claim,
            profile: h(10),
            registration: h(11),
            original_block: h(12),
            terminal: CourtTerminalReceiptV1 {
                version: 2,
                claim: a.claim,
                profile: h(10),
                block: h(13),
                closed_ms: 30_000_000,
                kind: CourtTerminalKindV1::ClosedVerified,
            },
            public_window: h(19),
            public_window_opened_ms: 7_000_000,
            public_window_closed_ms: 28_600_000,
            pins_at_release: Default::default(),
            released_block: h(14),
            released_ms: 30_000_100,
            compact_obligations_root: h(15),
            financial_disposition: FinancialDispositionV1::PreserveIssuedCustody,
            original_issued_sompi: 500,
        };
        let proof = ReleaseProof {
            kind: "palwCourtArchiveRelease".into(),
            version: 3,
            claim_id: a.claim,
            genesis: a.genesis,
            release: true,
            finalized_anchor: h(16),
            selected_state_root: h(17),
            finalized_state_root: h(18),
            rollback_floor: release.released_block,
            release_id: release.id().unwrap(),
            payload_release: release,
        };
        (dirs, a, proof)
    }
    #[test]
    fn live_claim_readers_exclude_retirement_until_the_last_transfer_closes() {
        let (_dirs, a, proof) = fixture();
        let first = super::super::read_payloads(&a.dir, a.claim).unwrap();
        let second = super::super::read_payloads(&a.cold, a.claim).unwrap();
        let other = Hash64::from_u64_word(99);
        fs::write(a.dir.join(&names(other)[1]), b"other job").unwrap();
        let _other = super::super::read_payloads(&a.dir, other).unwrap();
        assert_eq!(run(&a, proof.clone()).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        drop(first);
        assert_eq!(run(&a, proof.clone()).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(payload_retirement::read(&a.dir, a.claim).unwrap().is_none());
        drop(second);
        run(&a, proof).unwrap();
        assert!(super::super::read_payloads(&a.dir, a.claim).is_err());
    }

    #[test]
    fn changed_release_after_inventory_or_partial_unlink_stops_until_reconfirmed() {
        for interrupt_at in [1, 2, 3, 4] {
            let (_dirs, a, proof) = fixture();
            let mut calls = 0;
            let result = run_checked(&a, proof.clone(), || {
                calls += 1;
                let mut current = proof.clone();
                current.release = calls != interrupt_at;
                Ok(current)
            });
            assert!(result.is_err());
            assert_eq!(calls, interrupt_at);
            assert!(!a.dir.join(done_marker(&a)).exists());
            let retained =
                [&a.dir, &a.cold].into_iter().flat_map(|dir| names(a.claim).map(|name| dir.join(name))).filter(|p| p.exists()).count();
            assert!(retained >= 5);
            if interrupt_at <= 3 {
                assert_eq!(retained, 6);
            }
            assert_eq!(run(&a, proof.clone()).unwrap().release_id, proof.release_id);
        }
    }

    #[test]
    fn a_link_created_during_the_last_authority_read_pins_the_marked_copy() {
        let (_dirs, a, proof) = fixture();
        let mut calls = 0;
        let result = run_checked(&a, proof.clone(), || {
            calls += 1;
            if calls == 3 {
                let plan: Plan = read_json(&a.dir.join(marker(&a)))?.unwrap();
                let first = &plan.copies[0];
                fs::hard_link(location(&a, first.location).join(&first.entry.name), a.dir.join("new-owner"))?;
            }
            Ok(proof.clone())
        });
        assert!(result.is_err());
        assert!(a.dir.join("new-owner").exists());
        assert!(!a.dir.join(done_marker(&a)).exists());
        for name in names(a.claim) {
            assert!(a.dir.join(&name).exists() && a.cold.join(name).exists());
        }
    }

    #[test]
    fn physical_observation_accounts_for_retained_metadata_but_requires_real_free_space() {
        assert!(capacity_observed(100, 20, 1000, 1080));
        assert!(!capacity_observed(100, 20, 1000, 1079));
        assert!(!capacity_observed(100, 1000, 1000, 1000));
        assert!(!capacity_observed(100, 20, 1000, 990));
        assert!(capacity_observed(0, 20, 1000, 990));
    }
    #[test]
    fn restarted_gc_rejects_relabelled_totals_and_conflicting_complete_copies() {
        let (_dirs, a, proof) = fixture();
        let mut done = run(&a, proof.clone()).unwrap();
        let hot = a.dir.join(done_marker(&a));
        let cold = a.cold.join(done_marker(&a));
        // Fixed observations keep the test independent of other writers on
        // the fixture volume. Never accept one corrupt copy as a fresh tick.
        done.observed_free_bytes_increase = done.allocated_bytes_before;
        done.physical_gc_done = true;
        for v in &mut done.volumes {
            v.observed_free_bytes_increase = v.payload_allocated_bytes;
            v.available_after = v.available_before.checked_add(v.payload_allocated_bytes).unwrap();
            v.physical_gc_done = true;
        }
        fs::write(&hot, serde_json::to_vec(&done).unwrap()).unwrap();
        fs::write(&cold, serde_json::to_vec(&done).unwrap()).unwrap();
        assert_eq!(run(&a, proof.clone()).unwrap(), done);
        for change in 0..5 {
            let mut bad = done.clone();
            match change {
                0 => bad.observed_free_bytes_increase ^= 1,
                1 => bad.retained_gc_journal_bytes ^= 1,
                2 => bad.physical_gc_done = false,
                3 => bad.completed_wall_ms ^= 1,
                _ => bad.volumes.clear(),
            }
            fs::write(&cold, serde_json::to_vec(&bad).unwrap()).unwrap();
            assert!(run(&a, proof.clone()).is_err());
        }
        let mut placeholder = done.clone();
        placeholder.volumes.clear();
        placeholder.observed_free_bytes_increase = 0;
        placeholder.retained_gc_journal_bytes = 0;
        placeholder.physical_gc_done = false;
        fs::write(&cold, serde_json::to_vec(&placeholder).unwrap()).unwrap();
        assert_eq!(run(&a, proof).unwrap(), done);
        assert_eq!(read_json::<GcReceipt>(&cold).unwrap(), Some(done));
    }

    #[test]
    fn managed_gc_retires_all_pinned_copies_and_data_alias_without_removing_signing_history() {
        let (_dirs, a, proof) = fixture();
        let receipt = run(&a, proof.clone()).unwrap();
        for dir in [&a.dir, &a.cold] {
            for name in names(a.claim) {
                assert!(!dir.join(name).exists());
            }
            assert!(payload_retirement::read(dir, a.claim).unwrap().is_some());
        }
        assert!(!a.dir.join(format!("g14-{}.jsonl", Hash64::from_u64_word(3))).exists());
        assert_eq!(fs::read(a.dir.join("signing-journal.jsonl")).unwrap(), b"permanent signing history");
        assert_eq!(receipt.removed_paths, 7);
        assert!(receipt.allocated_bytes_before > 0);
        assert!(receipt.completed_wall_ms > proof.payload_release.public_window_closed_ms);
        assert!(a.restore(None).is_err());
        assert!(a.save().is_err());
        assert_eq!(run(&a, proof).unwrap().release_id, receipt.release_id);
    }
    #[test]
    fn mismatched_release_and_legacy_shared_hardlink_prevent_any_payload_deletion() {
        let (_dirs, a, proof) = fixture();
        let mut wrong = proof.clone();
        wrong.payload_release.terminal.kind = CourtTerminalKindV1::ClosedRefuted;
        assert!(run(&a, wrong).is_err());
        let tiles = a.dir.join(names(a.claim)[0].clone());
        assert!(tiles.exists());
        fs::hard_link(&tiles, a.dir.join("legacy-required-copy")).unwrap();
        assert!(run(&a, proof).is_err());
        assert!(tiles.exists());
        assert!(!a.dir.join(marker(&a)).exists());
        assert!(payload_retirement::read(&a.dir, a.claim).unwrap().is_none());
    }
    #[test]
    fn timely_unresolved_duty_prevents_plan_tombstone_and_deletion_after_six_hours() {
        let (_dirs, a, mut proof) = fixture();
        proof.payload_release.pins_at_release.unresolved_case_or_supply = true;
        proof.release_id = proof.payload_release.id().unwrap();
        assert!(run(&a, proof).is_err());
        assert!(a.dir.join(names(a.claim)[0].clone()).exists());
        assert!(!a.dir.join(marker(&a)).exists());
        assert!(payload_retirement::read(&a.dir, a.claim).unwrap().is_none());
    }
    #[test]
    fn lost_plans_do_not_rebase_a_started_release_on_surviving_copies() {
        let (_dirs, a, proof) = fixture();
        let mut calls = 0;
        let result = run_checked(&a, proof.clone(), || {
            calls += 1;
            if calls == 4 {
                return Err(invalid("interrupt after the first hot unlink"));
            }
            Ok(proof.clone())
        });
        assert!(result.is_err());
        for dir in [&a.dir, &a.cold] {
            assert!(payload_retirement::read(dir, a.claim).unwrap().is_some());
            fs::remove_file(dir.join(marker(&a))).unwrap();
        }
        assert!(run(&a, proof).is_err());
        assert!(!a.dir.join(marker(&a)).exists());
        for name in names(a.claim) {
            assert!(a.cold.join(name).exists());
        }
    }

    #[test]
    fn reappearance_at_final_measurement_keeps_the_pending_fence_across_restart() {
        let (_dirs, a, proof) = fixture();
        let path = a.dir.join(&names(a.claim)[0]);
        let result = run_checked(&a, proof.clone(), || {
            if a.cold.join(done_marker(&a)).exists() {
                fs::write(&path, b"new owner")?;
            }
            Ok(proof.clone())
        });
        assert!(result.is_err());
        let done: GcReceipt = read_json(&a.dir.join(done_marker(&a))).unwrap().unwrap();
        assert!(!done.physical_gc_done);
        assert!(run(&a, proof.clone()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"new owner");
        fs::remove_file(&path).unwrap();
        assert_eq!(run(&a, proof.clone()).unwrap().release_id, proof.release_id);
    }

    #[test]
    fn durable_plan_recovers_partial_deletion_and_republishes_missing_completion_marker() {
        let (_dirs, a, proof) = fixture();
        let raw = inventory_bytes(&a.inventory_at(&a.dir).unwrap()).unwrap();
        let inv = a.decode(&raw).unwrap();
        let plan = prepare(&a, &proof, &raw, &inv).unwrap();
        persist(&a.dir, &marker(&a), &plan).unwrap();
        persist(&a.cold, &marker(&a), &plan).unwrap();
        let first = &plan.copies[0];
        fs::remove_file(location(&a, first.location).join(&first.entry.name)).unwrap();
        assert!(a.restore(None).is_err(), "a prepared GC already fences restore");
        let done = run(&a, proof.clone()).unwrap();
        fs::remove_file(a.cold.join(done_marker(&a))).unwrap();
        assert_eq!(run(&a, proof.clone()).unwrap().release_id, done.release_id);
        assert!(a.cold.join(done_marker(&a)).exists());
        fs::remove_file(a.dir.join(done_marker(&a))).unwrap();
        assert_eq!(run(&a, proof).unwrap().release_id, done.release_id);
        assert!(a.dir.join(done_marker(&a)).exists());
        for copy in &plan.copies {
            assert!(!location(&a, copy.location).join(&copy.entry.name).exists());
        }
    }
    #[test]
    fn resumed_gc_rejects_one_inode_claiming_two_different_sealed_payloads() {
        let (_dirs, a, proof) = fixture();
        let raw = inventory_bytes(&a.inventory_at(&a.dir).unwrap()).unwrap();
        let inv = a.decode(&raw).unwrap();
        let mut plan = prepare(&a, &proof, &raw, &inv).unwrap();
        validate_plan(&a, &plan, &proof, &raw, &inv).unwrap();
        let first = plan.copies[0].clone();
        let other = plan.copies.iter_mut().find(|c| c.location == first.location && c.entry.digest != first.entry.digest).unwrap();
        other.inode = first.inode;
        other.allocated_bytes = first.allocated_bytes;
        persist(&a.dir, &marker(&a), &plan).unwrap();
        assert!(run(&a, proof).is_err());
        assert!(!a.cold.join(marker(&a)).exists());
        assert!(payload_retirement::read(&a.dir, a.claim).unwrap().is_none());
    }

    #[test]
    fn partial_plan_cannot_drop_a_cold_copy_on_restart() {
        let (_dirs, a, proof) = fixture();
        let raw = inventory_bytes(&a.inventory_at(&a.dir).unwrap()).unwrap();
        let inv = a.decode(&raw).unwrap();
        let mut plan = prepare(&a, &proof, &raw, &inv).unwrap();
        plan.copies.retain(|c| c.location == Location::Hot);
        persist(&a.dir, &marker(&a), &plan).unwrap();
        assert!(run(&a, proof).is_err());
        assert!(!a.cold.join(marker(&a)).exists());
        for name in names(a.claim) {
            assert!(a.dir.join(&name).exists() && a.cold.join(name).exists());
        }
    }

    #[test]
    fn recreated_unmarked_hot_extent_prevents_cold_collection() {
        let (_dirs, a, proof) = fixture();
        let raw = inventory_bytes(&a.inventory_at(&a.dir).unwrap()).unwrap();
        let inv = a.decode(&raw).unwrap();
        let original = &names(a.claim)[1];
        fs::remove_file(a.dir.join(original)).unwrap();
        let plan = prepare(&a, &proof, &raw, &inv).unwrap();
        persist(&a.dir, &marker(&a), &plan).unwrap();
        fs::copy(a.cold.join(original), a.dir.join(original)).unwrap();
        assert!(run(&a, proof).is_err());
        assert!(a.cold.join(original).exists());
        assert!(a.dir.join(original).exists());
    }

    #[test]
    fn shared_owner_created_after_marking_is_detected_on_restart() {
        let (_dirs, a, proof) = fixture();
        let raw = inventory_bytes(&a.inventory_at(&a.dir).unwrap()).unwrap();
        let inv = a.decode(&raw).unwrap();
        let plan = prepare(&a, &proof, &raw, &inv).unwrap();
        persist(&a.dir, &marker(&a), &plan).unwrap();
        persist(&a.cold, &marker(&a), &plan).unwrap();
        let tiles = a.dir.join(names(a.claim)[0].clone());
        fs::hard_link(&tiles, a.dir.join("legacy-restore-owner")).unwrap();
        assert!(run(&a, proof).is_err());
        assert!(tiles.exists());
        for name in names(a.claim) {
            assert!(a.cold.join(name).exists());
        }
    }
}
