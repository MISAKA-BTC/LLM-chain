//! Share the resident unsigned review inventory. The optional sidecar
//! supplies an independent Unix interval for each existing transfer. It
//! cannot change a provider, amount, retry count, review turn or limit.
use super::*;
use kaspa_consensus_core::palw_fast_final600::{FastFinalProfileV1, ORIGINAL_WINDOW_MS, offer::JobOfferV1};

pub(super) const PRODUCER: u32 = u32::MAX;
pub(super) const OWNER: u32 = u32::MAX - 1;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Booking {
    plan: Plan,
    turns: Vec<Option<(u32, u64)>>,
    cold_bytes: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Schedule {
    booking_blake2b_256: String,
    unix_ms: Vec<(u64, u64)>,
    common: Option<sites::Document>,
}
pub(super) fn schedule(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".unix-v1.json");
    PathBuf::from(name)
}
pub(super) fn hash(path: &Path, raw: &[u8]) -> io::Result<[u8; 32]> {
    let windows = bounded_file(&schedule(path))?;
    Ok(digest(&[digest(raw), digest(&windows)].concat()))
}
pub(super) fn load(path: &Path, raw: &[u8]) -> io::Result<(Plan, [u8; 32], Vec<u32>)> {
    let (plan, hash, lanes, _) = load_bound(path, raw)?;
    Ok((plan, hash, lanes))
}

pub(super) fn load_bound(path: &Path, raw: &[u8]) -> io::Result<(Plan, [u8; 32], Vec<u32>, Option<sites::Resident>)> {
    let windows = bounded_file(&schedule(path))?;
    let schedule: Schedule = serde_json::from_slice(&windows)?;
    let Booking { mut plan, turns, cold_bytes } = serde_json::from_slice(raw)?;
    if schedule.booking_blake2b_256 != faster_hex::hex_string(&digest(raw))
        || cold_bytes == 0
        || schedule.unix_ms.len() != plan.transfers.len()
        || turns.len() != plan.transfers.len()
    {
        return Err(invalid());
    }
    let mut lanes = Vec::with_capacity(turns.len());
    for ((row, turn), (start, end)) in plan.transfers.iter_mut().zip(turns.iter().copied()).zip(schedule.unix_ms) {
        let width = row.deadline_ms.checked_sub(row.release_ms).ok_or_else(invalid)?;
        if end.checked_sub(start).is_none_or(|d| d > width || d <= row.tail_ms) {
            return Err(invalid());
        }
        row.release_ms = start;
        row.deadline_ms = end;
        let lane = match turn {
            Some((turn, _)) if turn < OWNER => turn,
            None => {
                // Extra local acquisition paths remain competitors in the
                // review projection. Count them again under the same Job
                // ceiling (without duplicating wire bytes) at execution.
                if let Some(name) = row.job.strip_prefix("producer/") {
                    row.job = name.to_owned();
                    PRODUCER
                } else if let Some(name) = row.job.strip_prefix("owner/") {
                    row.job = name.to_owned();
                    OWNER
                } else {
                    PRODUCER
                }
            }
            _ => return Err(invalid()),
        };
        lanes.push(lane);
    }
    let common =
        schedule.common.map(|doc| sites::Resident::bind(doc, path, digest(raw), &plan, &lanes, &turns, cold_bytes)).transpose()?;
    Ok((plan, digest(&[digest(raw), digest(&windows)].concat()), lanes, common))
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "resident review inventory and independent Unix windows disagree")
}

// Re-read the exact bytes to close the gap between the unsigned forecast
// and the shared Job commit. Never project native ms directly onto Unix ms.
pub(super) fn validate(
    path: &Path,
    job: &str,
    genesis: kaspa_hashes::Hash64,
    profile: &FastFinalProfileV1,
    offer: &JobOfferV1,
) -> io::Result<(u32, [u8; 32])> {
    let raw = bounded_file(path)?;
    let (mut actual, hash, _, common) = load_bound(path, &raw)?;
    if let Some(shared) = &common {
        shared.check_asset(job, offer.network, offer.job.class_id, offer.job.model_root)?;
    }
    // Never use time that elapsed since the original forecast to fit the
    // still-unsigned Job. Existing transfers retain their original windows.
    let at = now()?;
    if let Some(shared) = &common {
        shared.preflight_job(job, at)?;
    }
    for t in &mut actual.transfers {
        if t.job == job {
            t.release_ms = t.release_ms.max(at);
        }
    }
    let live = preflight(actual).map_err(io::Error::other)?;
    if live.insufficient || live.missing_limits {
        return Err(io::ErrorKind::WouldBlock.into());
    }

    let Booking { plan, turns, cold_bytes } = serde_json::from_slice(&raw)?;
    let policy = profile.review.ok_or_else(invalid)?;
    let terms = offer.review.ok_or_else(invalid)?;
    if profile.id() != offer.profile
        || plan.scope != format!("resident-review-v1/{genesis}/{}", offer.profile)
        || plan.transfers.len() != turns.len()
        || cold_bytes == 0
    {
        return Err(invalid());
    }
    let span = u32::from(policy.max_replacements) + 1;
    let n = span as usize * 2;
    if n > turns.len() {
        return Err(invalid());
    }
    let start =
        profile.cycle_start(offer.cycle_sequence).map_err(|_| invalid())?.checked_add(ORIGINAL_WINDOW_MS[1]).ok_or_else(invalid)?;
    let cut = policy.randomness.absolute(start, terms.original_deadline_ms).map_err(|_| invalid())?[8];
    let boundary = |i: usize| policy.response_timeout_ms.checked_mul(i as u64).and_then(|d| cut.checked_add(d)).ok_or_else(invalid);
    if boundary(n)?.checked_add(policy.supply.startup_timeout_ms).is_none_or(|end| end >= terms.original_deadline_ms) {
        return Err(invalid());
    }
    let mut inventory = vec![Vec::new(); n];
    let mut receivers = vec![None; n];
    for (t, turn) in plan.transfers.iter().zip(turns) {
        if t.job != job {
            continue;
        }
        let (index, offset) = turn.ok_or_else(invalid)?;
        let index = index as usize;
        if index >= n
            || t.release_ms < boundary(index)?
            || t.deadline_ms > boundary(index + 1)?
            || t.framing_and_openings == 0
            || t.tail_ms == 0
            || receivers[index].replace(t.to.as_str()).is_some_and(|prior| prior != t.to)
        {
            return Err(invalid());
        }
        let end = offset.checked_add(t.canonical_bytes).filter(|n| *n <= cold_bytes).ok_or_else(invalid)?;
        inventory[index].push((offset, end));
    }
    for mut ranges in inventory {
        ranges.sort_unstable();
        let mut covered = 0;
        for (first, end) in ranges {
            if first > covered {
                return Err(invalid());
            }
            covered = covered.max(end)
        }
        if covered != cold_bytes {
            return Err(invalid());
        }
    }
    drop(receivers);
    let report = preflight(plan).map_err(io::Error::other)?;
    if report.insufficient || report.missing_limits {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok((span, hash))
}
