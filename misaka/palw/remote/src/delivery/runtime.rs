//! Shared local meter for explicitly planned evidence operations. Spend an
//! entire declared request before I/O, including failed attempts. A short
//! counter lock never spans I/O to a provider. The OS releases an individual
//! in-flight lease on process exit, while its original debit survives.
use super::*;
use std::{
    fs::{self, File, TryLockError},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
mod sites;
mod usage;
pub(crate) use usage::Measurement;
mod booking;
mod provider;
#[cfg(unix)]
mod selected;
#[cfg(test)]
mod tests;

fn digest(input: &[u8]) -> [u8; 32] {
    blake2b_simd::Params::new().hash_length(32).hash(input).as_bytes().try_into().unwrap()
}
fn now() -> io::Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| d.as_millis().try_into().ok())
        .ok_or_else(|| io::Error::other("delivery clock unavailable"))
}
const PREFIX: usize = 32 + 8;
const SLOT: usize = 4 + 32;

/// Attach all processes to one original plan. Each transfer specifies the
/// maximum cost of one range and its retries, with absolute Unix ms windows.
/// These windows are local diagnostics and grant no DAA rights.
#[derive(Clone)]
pub struct DeliveryRun(Arc<Inventory>);
struct Inventory {
    scope: String,
    directory: PathBuf,
    plan: PathBuf,
    hash: [u8; 32],
    transfers: Vec<Transfer>,
    lanes: Vec<u32>,
    lane: u32,
    site: Option<sites::Site>,
    common: Option<sites::Resident>,
    #[cfg(unix)]
    selected: Option<selected::Selected>,
}
struct Grant {
    lease: File,
    totals: usage::Totals,
    ordinal: u32,
    upload: bool,
    launched: std::time::Instant,
    wire: u128,
    site_reverse: Option<u64>,
    start: u64,
    end: u64,
    cap: usize,
    reply_cap: usize,
}
impl Grant {
    fn check(&self, at: u64) -> io::Result<()> {
        if (self.start..self.end).contains(&at) { Ok(()) } else { Err(io::Error::other("delivery outside original window")) }
    }
}
fn bounded_file(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = vec![];
    const MAX: u64 = 4 * 1024 * 1024;
    File::open(path)?.take(MAX + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX {
        return Err(io::Error::other("delivery plan too large"));
    }
    Ok(bytes)
}
fn save(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    file.rewind()?;
    file.write_all(bytes)?;
    file.write_all(&digest(bytes))?;
    file.sync_all()
}
impl DeliveryRun {
    pub fn prepare(path: &Path, checking_only: bool) -> io::Result<(Report, Option<Self>)> {
        Self::open(path, checking_only, true, false)
    }
    fn open(path: &Path, checking_only: bool, initialize: bool, resident: bool) -> io::Result<(Report, Option<Self>)> {
        Self::open_inner(path, checking_only, initialize, resident, None)
    }
    fn open_inner(
        path: &Path,
        checking_only: bool,
        initialize: bool,
        resident: bool,
        expected: Option<(&str, [u8; 32])>,
    ) -> io::Result<(Report, Option<Self>)> {
        let plan = path.canonicalize()?;
        let bytes = bounded_file(&plan)?;
        let (report, transfers, hash, lanes, site, common) = if resident {
            let (input, hash, lanes, common) = booking::load_bound(&plan, &bytes)?;
            let transfers = input.transfers.clone();
            (preflight(input).map_err(io::Error::other)?, transfers, hash, lanes, None, common)
        } else {
            let (report, transfers, site) = sites::load(&plan, &bytes)?;
            (report, transfers, digest(&bytes), vec![], site, None)
        };
        let create_site = expected.is_some();
        if let Some((owner, key)) = expected {
            if !site.as_ref().is_some_and(|s| s.pinned(owner, key)) {
                return Err(io::Error::other("site-specific inventory required"));
            }
        }
        if checking_only || report.insufficient || report.missing_limits {
            return Ok((report, None));
        }
        let mut name = plan.as_os_str().to_os_string();
        name.push(".delivery-usage");
        let directory = PathBuf::from(name);

        // A missing site meter is never a new allocation on transfer/retry.
        if !initialize || (site.is_some() && !create_site) {
            if !fs::symlink_metadata(&directory)?.is_dir() {
                return Err(io::Error::other("missing original delivery meter"));
            }
        } else {
            match fs::create_dir(&directory) {
                Ok(()) => {
                    let mut file = File::options().read(true).write(true).create_new(true).open(directory.join("spent"))?;
                    file.try_lock().map_err(io::Error::from)?;
                    let mut data = vec![0; PREFIX + transfers.len() * SLOT];
                    data[..32].copy_from_slice(&hash);
                    save(&mut file, &data)?;
                    File::open(&directory)?.sync_all()?;
                    File::open(plan.parent().ok_or_else(|| io::Error::other("missing plan directory"))?)?.sync_all()?;
                }
                Err(e) if !create_site && e.kind() == io::ErrorKind::AlreadyExists && fs::symlink_metadata(&directory)?.is_dir() => {}
                Err(e) => return Err(e),
            }
        }
        let label = report.scope.clone();
        Ok((
            report,
            Some(Self(Arc::new(Inventory {
                scope: label,
                directory,
                plan,
                hash,
                transfers,
                lanes,
                lane: booking::PRODUCER,
                site,
                common,
                #[cfg(unix)]
                selected: None,
            }))),
        ))
    }
    pub fn directory(&self) -> &Path {
        &self.0.directory
    }
    fn read_spent(&self, clock: impl Fn() -> io::Result<u64>) -> io::Result<(File, Vec<u8>, u64)> {
        let inv = &self.0;
        let mut spent = File::options().read(true).write(true).open(inv.directory.join("spent"))?;
        spent.try_lock().map_err(io::Error::from)?;
        let raw = bounded_file(&inv.plan)?;
        let hash = if inv.lanes.is_empty() { digest(&raw) } else { booking::hash(&inv.plan, &raw)? };
        if hash != inv.hash {
            return Err(io::Error::other("delivery scope or plan changed"));
        }
        let mut data = vec![0; PREFIX + inv.transfers.len() * SLOT];
        let mut stored = [0; 32];
        spent.read_exact(&mut data)?;
        spent.read_exact(&mut stored)?;
        if spent.read(&mut [0])? != 0 || digest(&data) != stored || data[..32] != inv.hash {
            return Err(io::Error::other("delivery usage checksum or original plan mismatch"));
        }
        let at = clock()?;
        if at < u64::from_le_bytes(data[32..PREFIX].try_into().unwrap()) {
            return Err(io::Error::other("delivery clock moved backwards"));
        }
        Ok((spent, data, at))
    }
    fn reserve_at(
        &self,
        job: &str,
        binding: [u8; 32],
        peer: &str,
        upload: bool,
        required: u64,
        clock: impl Fn() -> io::Result<u64>,
    ) -> io::Result<Grant> {
        self.reserve_range_at(job, binding, peer, upload, (None, required), clock)
    }

    fn reserve_range_at(
        &self,
        job: &str,
        binding: [u8; 32],
        peer: &str,
        upload: bool,
        (offset, required): (Option<u64>, u64),
        clock: impl Fn() -> io::Result<u64>,
    ) -> io::Result<Grant> {
        let inv = &self.0;
        let (mut spent, mut data, at) = self.read_spent(&clock)?;
        #[cfg(unix)]
        if let Some(selected) = &inv.selected {
            selected.validate(self, job, binding)?;
        }
        if let Some(site) = &inv.site {
            site.review(&inv.plan)?;
        }
        if let Some(native) = &inv.common {
            native.site.review(&inv.plan)?;
        }
        let mut chosen = None;
        let mut overruns = Vec::new();
        let mut endpoint = None;
        for (index, t) in inv.transfers.iter().enumerate() {
            let off = PREFIX + index * SLOT;
            let uses = u32::from_le_bytes(data[off..off + 4].try_into().unwrap());
            if uses > t.attempts || (t.job == job && uses > 0 && data[off + 4..off + SLOT] != binding) {
                return Err(io::Error::other("delivery usage or original job binding mismatch"));
            }
            if let Some(site) = &inv.site {
                site.validate_used(index, uses, &data[off + 4..off + SLOT])?;
            }
            let end = t.deadline_ms - t.tail_ms;
            let matches = inv.site.as_ref().is_none_or(|s| {
                s.matches(index, upload, binding) && offset.is_none_or(|first| s.covers(index, first, required))
            })
                && inv.common.as_ref().is_none_or(|native| native.matches(index,upload,offset,required))
                && t.job == job
                && (inv.lanes.is_empty() || inv.lanes[index] == inv.lane)
                && if upload { t.to == peer } else { t.from == peer };
            if matches {
                let local = if upload { &t.from } else { &t.to };
                if endpoint.replace(local).is_some_and(|v| v != local) {
                    return Err(io::Error::other("ambiguous delivery host"));
                }
            }
            let cap = t.canonical_bytes.min(t.peak.in_flight);
            let eligible = matches && uses < t.attempts && cap >= required && (t.release_ms..end).contains(&at) && chosen.is_none();
            if !eligible && (uses == 0 || at < t.deadline_ms) {
                continue;
            }
            let mut slot = File::options()
                .read(true)
                .write(true)
                .create(uses == 0)
                .truncate(false)
                .open(inv.directory.join(index.to_string()))?;
            match slot.try_lock() {
                Ok(()) if eligible => {
                    if uses == 0 {
                        slot.sync_all()?;
                        File::open(&inv.directory)?.sync_all()?;
                    }
                    let totals = usage::Totals::load(&mut slot, inv.hash, index, binding, uses)?;
                    // A resident worker delegated to the shared inventory
                    // consumes the same bidirectional wire envelope as a
                    // standalone site. A retry cannot reset an overrun.
                    let shared = inv.site.is_some() || inv.common.is_some();
                    if shared {
                        totals.check_shared_clock(t.release_ms, at)?;
                    }
                    if shared && totals.above_plan() {
                        return Err(io::Error::other("site transfer exceeded its wire allowance"));
                    }
                    chosen = Some((
                        index,
                        uses,
                        Grant {
                            totals,
                            site_reverse: shared.then_some(t.framing_and_openings),
                            ordinal: uses + 1,
                            lease: slot,
                            upload,
                            launched: std::time::Instant::now(),
                            wire: u128::from(t.canonical_bytes) + u128::from(t.framing_and_openings),
                            start: at,
                            end,
                            cap: usize::try_from(cap).unwrap_or(usize::MAX),
                            reply_cap: usize::try_from(t.framing_and_openings.min(t.peak.in_flight)).unwrap_or(usize::MAX),
                        },
                    ));
                }
                Ok(()) => {}
                Err(TryLockError::WouldBlock) if at >= t.deadline_ms => overruns.push(t),
                Err(TryLockError::WouldBlock) => {}
                Err(e) => return Err(e.into()),
            }
        }
        let Some((index, uses, grant)) = chosen else {
            return Err(io::Error::other("no live delivery slot or original attempts exhausted"));
        };
        // Preflight covers all simultaneous rows, including the tail. A slow
        // request beyond its tail must not take the next interval's capacity.
        let next = &inv.transfers[index];
        for t in overruns {
            if t.job == job
                || [&t.from, &t.to].iter().any(|s| *s == &next.from || *s == &next.to)
                || t.links.iter().any(|link| next.links.contains(link))
            {
                return Err(io::Error::other("prior delivery still in flight"));
            }
        }
        self.check_remaining(&data, at, None, Some(index))?;
        // Compare the descriptor being debited, not the one from preflight.
        #[cfg(unix)]
        if let Some(site) = &inv.site {
            site.verify_origin(inv, &spent)?;
        }
        let off = PREFIX + index * SLOT;
        data[off..off + 4].copy_from_slice(&(uses + 1).to_le_bytes());
        data[off + 4..off + SLOT].copy_from_slice(&binding);
        data[32..PREFIX].copy_from_slice(&at.to_le_bytes());
        save(&mut spent, &data)?;
        grant.check(clock()?)?;
        #[cfg(unix)]
        if let Some(site) = &inv.site {
            // Failure after the durable write never refunds the attempt.
            site.verify_origin(inv, &spent)?;
        }
        Ok(grant)
    }
}
