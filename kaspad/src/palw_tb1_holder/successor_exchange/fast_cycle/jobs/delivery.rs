//! Optional local cold-delivery projection for an unsigned resident review.
//! Uses consensus-clock *planning* windows. No wall-time fetch permit, ledger
//! receipt, supply credit or spending authority is created here.
use super::{JobSource, Path, Trial, bad, bounded_packet, io};
use kaspa_consensus_core::palw_fast_final600::ORIGINAL_WINDOW_MS;
use misaka_palw_remote::delivery::{Plan, Report, preflight};

const NAME: &str = "resident-job-delivery-v1.json";
const LIMIT: usize = 4 * 1024 * 1024;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Booking {
    plan: Plan,
    /// Parallel to transfers. Zero-based sequential review turn, including
    /// replacements. One turn may have many providers and physical paths.
    /// Each pair gives the turn and the first byte in the cold inventory.
    turns: Vec<Option<(u32, u64)>>,
    /// Cold bytes per full review, excluding framing and retries. Inventory
    /// supplied by this operator for the exact signed template.
    cold_bytes: u64,
}

struct Review<'a> {
    scope: &'a str,
    job: &'a str,
    certificate_cut: u64,
    response_ms: u64,
    replacements: u16,
    startup_ms: u64,
    deadline_ms: u64,
}

fn project(booking: Booking, review: Review<'_>) -> io::Result<Report> {
    let Booking { plan, turns, cold_bytes } = booking;
    let count = 2 * (usize::from(review.replacements) + 1);
    if plan.scope != review.scope
        || turns.len() != plan.transfers.len()
        || turns.len() > 2048
        || count > turns.len()
        || cold_bytes == 0
    {
        return Err(bad("missing resident review scope, turns or cold demand"));
    }
    let cut = |n: usize| {
        review
            .response_ms
            .checked_mul(n as u64)
            .and_then(|ms| review.certificate_cut.checked_add(ms))
            .ok_or_else(|| bad("review delivery schedule overflow"))
    };
    if cut(count)?.checked_add(review.startup_ms).is_none_or(|end| end >= review.deadline_ms) {
        return Err(bad("review delivery cannot preserve original supply deadline"));
    }
    let mut receivers = vec![None; count];
    let mut cold = vec![Vec::new(); count];
    for (transfer, turn) in plan.transfers.iter().zip(turns) {
        // Retain all competing Jobs and protected duties in preflight.
        if transfer.job != review.job {
            continue;
        }
        let (index, offset) =
            turn.map(|(n, offset)| (n as usize, offset)).filter(|(n, _)| *n < count).ok_or_else(|| bad("unbound review turn"))?;
        if transfer.release_ms < cut(index)?
            || transfer.deadline_ms > cut(index + 1)?
            || transfer.tail_ms == 0
            || transfer.framing_and_openings == 0
            || receivers[index].replace(transfer.to.as_str()).is_some_and(|prior| prior != transfer.to.as_str())
        {
            return Err(bad("review transfer outside its original turn, missing tail or inconsistent receiver"));
        }
        // Retries consume wire budget but never cover missing cold ranges.
        let end = offset
            .checked_add(transfer.canonical_bytes)
            .filter(|end| *end <= cold_bytes)
            .ok_or_else(|| bad("review range exceeds cold inventory"))?;
        cold[index].push((offset, end));
    }
    for ranges in &mut cold {
        ranges.sort_unstable();
        let mut covered = 0;
        for &(first, end) in ranges.iter() {
            if first > covered {
                break;
            }
            covered = covered.max(end);
        }
        if covered < cold_bytes {
            return Err(bad("incomplete cold review inventory for at least one role or replacement"));
        }
    }
    preflight(plan).map_err(bad)
}

fn assess(root: &Path, source: &JobSource, trial: &Trial, daa: u64) -> io::Result<Option<Report>> {
    let Some(bytes) = bounded_packet(&root.join(NAME), LIMIT)? else { return Ok(None) };
    let booking = serde_json::from_slice(&bytes).map_err(bad)?;
    let offer = &trial.offer;
    let terms = offer.review.as_ref().ok_or_else(|| bad("missing resident review"))?;
    let policy = source.profile.review.ok_or_else(|| bad("missing resident review policy"))?;
    if trial.template != source.id
        || offer.profile != source.terms.profile
        || offer.network != source.network
        || daa >= terms.original_deadline_daa
        || daa >= offer.job.deadline_exclusive_daa
    {
        return Err(bad("resident review owner or original DAA interval changed"));
    }
    // Both TB1 certificates run together. Model the last allowed Original
    // in the cycle, followed by two sequential roles and the supply window.
    let start = source.profile.cycle_start(offer.cycle_sequence).map_err(bad)?;
    let frozen = start.checked_add(ORIGINAL_WINDOW_MS[1]).ok_or_else(|| bad("review freeze overflow"))?;
    let certificate_cut = policy.randomness.absolute(frozen, terms.original_deadline_ms).map_err(bad)?[8];
    let scope = format!("resident-review-v1/{}/{}", source.terms.genesis, offer.profile);
    let job = format!("{}/{}", trial.template, trial.ordinal);
    project(
        booking,
        Review {
            scope: &scope,
            job: &job,
            certificate_cut,
            response_ms: policy.response_timeout_ms,
            replacements: policy.max_replacements,
            startup_ms: policy.supply.startup_timeout_ms,
            deadline_ms: terms.original_deadline_ms,
        },
    )
    .map(Some)
}

pub(super) fn ready(root: &Path, source: &JobSource, trial: &Trial, daa: u64) -> bool {
    let id = trial.offer.id();
    match assess(root, source, trial, daa) {
        Ok(None) => {
            kaspa_core::debug!("[palw-tb1-holder] Job {id} delivery plan not configured, capacity unverified");
            true
        }
        Ok(Some(report)) => {
            let ready = !report.insufficient && !report.missing_limits;
            kaspa_core::info!(
                "[palw-tb1-holder] Job {id} delivery insufficient={} missingLimits={} missingObservations={} requiredPeakBps={:?}",
                report.insufficient,
                report.missing_limits,
                report.missing_observations,
                report.demand.iter().map(|d| d.critical.necessary_bps).max()
            );
            ready
        }
        Err(e) => {
            kaspa_core::warn!("[palw-tb1-holder] Job {id} waits for a matching delivery plan: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_palw_remote::delivery::{Axis, Peak, Rate, Transfer};

    fn review() -> Review<'static> {
        Review { scope: "s", job: "t/0", certificate_cut: 100, response_ms: 110, replacements: 1, startup_ms: 5, deadline_ms: 546 }
    }
    fn inventory() -> Booking {
        let transfers = (0..4)
            .map(|i| Transfer {
                job: "t/0".into(),
                from: "provider".into(),
                to: format!("seat-{i}"),
                links: vec!["shared".into()],
                release_ms: 100 + i * 110,
                deadline_ms: 210 + i * 110,
                tail_ms: 10,
                canonical_bytes: 99,
                framing_and_openings: 1,
                attempts: 2,
                peak: Peak { connections: 1, ranges: 1, in_flight: 99, ram: 100, io_bytes: 200 },
            })
            .collect();
        let rates =
            vec![Rate { axis: Axis::Link("shared".into()), evidence: "fixture".into(), cap_bps: Some(16_000), observed_bps: None }];
        Booking {
            plan: Plan { scope: "s".into(), transfers, rates, limits: vec![] },
            turns: vec![Some((0, 0)), Some((1, 0)), Some((2, 0)), Some((3, 0))],
            cold_bytes: 99,
        }
    }
    #[test]
    fn retries_never_cover_a_missing_review_or_partial_cold_inventory() {
        let mut b = inventory();
        b.plan.transfers[0].canonical_bytes = 98;
        assert!(project(b, review()).is_err());
        let mut b = inventory();
        b.plan.transfers[3].job = "other".into();
        assert!(project(b, review()).is_err());
        assert!(project(inventory(), Review { scope: "wrong", ..review() }).is_err());
        assert!(project(inventory(), Review { job: "t/1", ..review() }).is_err());
    }
    #[test]
    fn cold_roles_never_borrow_the_following_turn_or_startup_window() {
        let mut b = inventory();
        b.plan.transfers[0].deadline_ms += 1;
        assert!(project(b, review()).is_err());
        let mut b = inventory();
        b.plan.transfers[1].release_ms -= 1;
        assert!(project(b, review()).is_err());
        assert!(project(inventory(), Review { deadline_ms: 545, ..review() }).is_err());
        assert!(project(inventory(), Review { certificate_cut: u64::MAX - 1, ..review() }).is_err());
    }
    #[test]
    fn other_jobs_share_delivery_limits_even_with_missing_observations() {
        let report = project(inventory(), review()).unwrap();
        assert!(!report.insufficient && report.missing_limits && report.missing_observations);
        let mut b = inventory();
        let mut extra = b.plan.transfers[0].clone();
        extra.job = "other".into();
        b.plan.transfers.push(extra);
        b.turns.push(None);
        let report = project(b, review()).unwrap();
        assert!(report.insufficient && report.missing_limits && report.missing_observations);
        let shared = report.demand.iter().find(|d| matches!(d.axis, Axis::Link(_))).unwrap();
        assert_eq!((shared.critical.necessary_bps, shared.total_wire_bytes), (32_000, 1000));
    }
    #[test]
    fn overlapping_routes_charge_wire_but_never_cover_an_unplanned_suffix() {
        let mut b = inventory();
        b.plan.transfers[0].canonical_bytes = 60;
        let mut duplicate = b.plan.transfers[0].clone();
        duplicate.from = "other".into();
        b.plan.transfers.push(duplicate);
        b.turns.push(Some((0, 20)));
        assert!(project(b, review()).is_err());
    }
    #[test]
    fn a_split_review_must_cover_one_receiver_on_all_provider_routes() {
        let mut b = inventory();
        let mut extra = b.plan.transfers[1].clone();
        extra.from = "alternate".into();
        extra.canonical_bytes = 35;
        b.plan.transfers[1].canonical_bytes = 64;
        b.plan.transfers.push(extra);
        b.turns.push(Some((1, 64)));
        assert!(project(b, review()).is_ok());
        let mut b = inventory();
        let mut extra = b.plan.transfers[1].clone();
        extra.to = "different".into();
        b.plan.transfers.push(extra);
        b.turns.push(Some((1, 0)));
        assert!(project(b, review()).is_err());
    }
}
