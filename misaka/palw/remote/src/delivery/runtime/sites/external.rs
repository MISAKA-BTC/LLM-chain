//! The reviewed document uses consensus time, never a local start signal.
//! The independent Unix windows can only narrow, not enlarge, each duration.
use super::*;
#[cfg(unix)]
mod admission;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reviewed {
    offer: String,
    booking_blake2b_256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Booking {
    plan: Plan,
    turns: Vec<Option<(u32, u64)>>,
    cold_bytes: u64,
}

impl Site {
    fn match_booking(&self, reviewed: &Reviewed, bytes: &[u8]) -> io::Result<()> {
        if digest(bytes) != pin(&reviewed.booking_blake2b_256)? || reviewed.offer.is_empty() {
            return Err(bad());
        }
        let Booking { plan, turns, cold_bytes } = serde_json::from_slice(bytes)?;
        let local = &self.shared.plan;
        if !plan.scope.starts_with("external-review-v1/")
            || cold_bytes == 0
            || plan.limits != local.limits
            || plan.rates != local.rates
            || plan.transfers.len() != local.transfers.len()
            || turns.len() != local.transfers.len()
        {
            return Err(bad());
        }
        let mut by_turn = BTreeMap::<u32, BTreeSet<usize>>::new();
        for (((src, dst), route), turn) in plan.transfers.iter().zip(&local.transfers).zip(&self.shared.paths).zip(turns) {
            let cold = &self.shared.cold[route.cold];
            let mut comparison = dst.clone();
            comparison.job.clone_from(&cold.job);
            comparison.release_ms = src.release_ms;
            comparison.deadline_ms = src.deadline_ms;
            if comparison != *src
                || dst.deadline_ms.checked_sub(dst.release_ms).ok_or_else(bad)?
                    > src.deadline_ms.checked_sub(src.release_ms).ok_or_else(bad)?
            {
                return Err(bad());
            }
            if src.job == reviewed.offer {
                let (n, start) = turn.ok_or_else(bad)?;
                if cold.role != format!("review/{n}") || cold.review_offset.and_then(|at| at.checked_add(route.offset)) != Some(start)
                {
                    return Err(bad());
                }
                by_turn.entry(n).or_default().insert(route.cold);
            } else if turn.is_some() || cold.review_offset.is_some() {
                return Err(bad());
            }
        }
        if by_turn.is_empty() {
            return Err(bad());
        }
        for (n, (turn, indices)) in by_turn.into_iter().enumerate() {
            if n != turn as usize {
                return Err(bad());
            }
            let mut ranges = vec![];
            let mut receiver = None;
            for i in indices {
                let duty = &self.shared.cold[i];
                if receiver.replace(&duty.receiver).is_some_and(|old| old != &duty.receiver) {
                    return Err(bad());
                }
                ranges.push((duty.review_offset.ok_or_else(bad)?, duty.bytes));
            }
            ranges.sort_unstable();
            let mut end = 0;
            for (at, bytes) in ranges {
                if at != end {
                    return Err(bad());
                }
                end = at.checked_add(bytes).ok_or_else(bad)?;
            }
            if end != cold_bytes {
                return Err(bad());
            }
        }
        let report = preflight(plan).map_err(io::Error::other)?;
        if report.insufficient || report.missing_limits {
            return Err(bad());
        }
        Ok(())
    }

    // Reopen the same bytes for both the local holder and the external
    // consent. An independent offer is a competitor, never a source of turns.
    pub(in crate::delivery::runtime) fn review(&self, plan: &Path) -> io::Result<()> {
        self.check_external_site(plan, None)
    }

    fn check_external_site(&self, plan: &Path, expected: Option<(&str, &[u8])>) -> io::Result<()> {
        let Some(reviewed) = &self.shared.external else {
            return if expected.is_some() { Err(bad()) } else { Ok(()) };
        };
        let mut source = plan.as_os_str().to_owned();
        source.push(".reviewed");
        let bytes = bounded_file(Path::new(&source))?;
        if expected.is_some_and(|(offer, original)| offer != reviewed.offer || original != bytes.as_slice()) {
            return Err(bad());
        }
        self.match_booking(reviewed, &bytes)
    }
}

impl DeliveryRun {
    /// Pair with Schedule::assess on the selected parent, before consent and
    /// again before sending. This function never initializes or spends a row.
    pub fn check_external_site(path: &Path, offer: &str, reviewed_bytes: &[u8]) -> io::Result<String> {
        let path = path.canonicalize()?;
        let (report, site) = Site::validate(serde_json::from_slice(&bounded_file(&path)?)?)?;
        if report.insufficient || report.missing_limits {
            return Err(bad());
        }
        site.check_external_site(&path, Some((offer, reviewed_bytes)))?;
        if site.shared.placement.is_some() {
            let run = Self::open_site(&path)?;
            if !run.0.site.as_ref().is_some_and(|s| s.pinned(&site.id, site.key)) {
                return Err(bad());
            }
            let (_lock, data, at) = run.read_spent(now)?;
            site.check_external_site(&path, Some((offer, reviewed_bytes)))?;
            run.check_remaining(&data, at, Some(offer), None)?;
        }
        Ok(faster_hex::hex_string(&site.key))
    }
}
