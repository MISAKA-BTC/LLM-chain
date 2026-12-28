//! RFC-0010 §12-10. Local cold-path demand only. No credit, entitlement,
//! reservation release, or consensus decision follows from these bounds.
mod runtime;
pub use runtime::{DeliveryRun, DeliveryTarget, DeliveryUsage, SlotUse};
pub(crate) use runtime::Measurement;

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

// Local diagnostic work bound. Each path charges two endpoints and all links.
const MAX_INCIDENCES: usize = 4096;
type ResultD<T> = Result<T, &'static str>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    /// Original inventory / measurement interval / protocol layer identifier.
    pub scope: String,
    pub transfers: Vec<Transfer>,
    pub rates: Vec<Rate>,
    /// Available after protected duties, per host, job and directed peer pair.
    pub limits: Vec<Limit>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Transfer {
    pub job: String,
    pub from: String,
    pub to: String,
    pub links: Vec<String>,
    pub release_ms: u64,
    pub deadline_ms: u64,
    /// Sequential time after delivery, including verification, replay and inclusion.
    pub tail_ms: u64,
    pub canonical_bytes: u64,
    pub framing_and_openings: u64,
    pub attempts: u32,
    pub peak: Peak,
}

#[derive(Debug, Deserialize, Clone, Copy, Serialize, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Peak {
    pub connections: u64,
    pub ranges: u64,
    pub in_flight: u64,
    pub ram: u64,
    pub io_bytes: u64,
}

#[derive(Debug, Deserialize, Clone, Serialize, PartialOrd, Ord, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Resource {
    Host(String),
    Job(String),
    Peer(String, String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Limit {
    pub resource: Resource,
    pub peak: Peak,
    /// Remaining original allowance, after previous attempts and failover.
    pub wire_bytes: u64,
}

#[derive(Debug, Deserialize, Clone, Serialize, PartialOrd, Ord, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    Out(String),
    In(String),
    Link(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Rate {
    pub axis: Axis,
    pub evidence: String,
    pub cap_bps: Option<u64>,
    pub observed_bps: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct Window {
    pub start_ms: u64,
    pub end_ms: u64,
    pub wire_bytes: u128,
    pub necessary_bps: u128,
    pub lower_ms: Option<u128>,
    pub observed_estimate_ms: Option<u128>,
}

#[derive(Debug, Serialize)]
pub struct Demand {
    pub axis: Axis,
    pub rate: Option<Rate>,
    pub critical: Window,
    pub total_wire_bytes: u128,
    /// Full scope. The window of highest necessary bps can be much shorter.
    pub total_lower_ms: Option<u128>,
    pub total_observed_estimate_ms: Option<u128>,
}

#[derive(Debug, Serialize)]
pub struct Usage {
    pub resource: Resource,
    pub peak: Peak,
    pub wire_bytes: u128,
    pub within_limits: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub scope: String,
    pub demand: Vec<Demand>,
    /// Maximum of the full-scope per-axis lower bounds, only when every
    /// loaded axis has a positive cap. A zero cap also sets insufficient.
    pub transfer_lower_ms: Option<u128>,
    pub usage: Vec<Usage>,
    pub insufficient: bool,
    pub missing_limits: bool,
    pub missing_observations: bool,
}

#[derive(Clone, Copy)]
struct Flow {
    start: u64,
    end: u64,
    wire: u128,
    peak: Peak,
}

// For every possible release, accumulate all transfers contained in
// [release, deadline], in deadline order. This includes shorter nested
// windows and sums equal deadlines. Rounding is applied only to totals.
fn critical(flows: &mut [Flow], rate: Option<&Rate>) -> ResultD<Window> {
    flows.sort_unstable_by_key(|f| f.end);
    let mut best = None;
    let mut maximum = 0;
    for start in flows.iter().map(|f| f.start).collect::<BTreeSet<_>>() {
        let mut total = 0u128;
        for f in flows.iter().filter(|f| f.start >= start) {
            total = total.checked_add(f.wire).ok_or("total wire overflow")?;
            let work = total.checked_mul(8000).ok_or("wire time overflow")?;
            let required = work.div_ceil(u128::from(f.end - start));
            if required >= maximum {
                let duration = |n: u64| (n > 0).then(|| work.div_ceil(u128::from(n)));
                best = Some(Window {
                    start_ms: start,
                    end_ms: f.end,
                    wire_bytes: total,
                    necessary_bps: required,
                    lower_ms: rate.and_then(|r| r.cap_bps).and_then(duration),
                    observed_estimate_ms: rate.and_then(|r| r.observed_bps).and_then(duration),
                });
                maximum = required;
            }
        }
    }
    best.ok_or("no transfers on axis")
}

fn occupancy(flows: &[Flow]) -> ResultD<Peak> {
    let mut peak = Peak::default();
    for at in flows.iter().map(|f| f.start) {
        let mut total = Peak::default();
        for f in flows.iter().filter(|f| f.start <= at && at < f.end) {
            macro_rules! add {
                ($field:ident) => {
                    total.$field = total.$field.checked_add(f.peak.$field).ok_or("concurrency overflow")?;
                    peak.$field = peak.$field.max(total.$field);
                };
            }
            add!(connections);
            add!(ranges);
            add!(in_flight);
            add!(ram);
            add!(io_bytes);
        }
    }
    Ok(peak)
}

pub fn preflight(plan: Plan) -> ResultD<Report> {
    preflight_inner(plan, false)
}

// Separate meters cannot release each other's capacity when a clock passes
// a boundary. Allocate all declared peaks together for these inventories.
fn preflight_inner(plan: Plan, separate_sites: bool) -> ResultD<Report> {
    let Plan { scope, transfers, rates, limits } = plan;
    if scope.trim().is_empty()
        || transfers.is_empty()
        || transfers.len() > MAX_INCIDENCES / 2
        || rates.len() > MAX_INCIDENCES
        || limits.len() > MAX_INCIDENCES * 2
    {
        return Err("missing scope or invalid inventory size");
    }
    let mut by_rate = BTreeMap::new();
    for r in rates {
        if r.evidence.trim().is_empty() || by_rate.insert(r.axis.clone(), r).is_some() {
            return Err("unattributed or duplicate capacity");
        }
    }
    let mut by_limit = BTreeMap::new();
    for l in limits {
        if by_limit.insert(l.resource.clone(), l).is_some() {
            return Err("duplicate resource limit");
        }
    }
    let mut axes = BTreeMap::<Axis, Vec<Flow>>::new();
    let mut resources = BTreeMap::<Resource, Vec<Flow>>::new();
    let mut remaining = MAX_INCIDENCES;
    for t in transfers {
        remaining = remaining.checked_sub(2).and_then(|n| n.checked_sub(t.links.len())).ok_or("delivery inventory too large")?;
        if [&t.from, &t.to, &t.job].iter().any(|s| s.trim().is_empty())
            || t.links.iter().any(|s| s.trim().is_empty())
            || t.attempts == 0
            || t.canonical_bytes == 0
            || t.peak.connections == 0
            || t.peak.ranges == 0
            || t.peak.in_flight == 0
            || t.peak.ram < t.peak.in_flight
        {
            return Err("incomplete cold delivery");
        }
        let end = t.deadline_ms.checked_sub(t.tail_ms).filter(|end| *end > t.release_ms).ok_or("no original delivery window")?;
        let wire = (u128::from(t.canonical_bytes) + u128::from(t.framing_and_openings)) * u128::from(t.attempts);
        let flow = Flow { start: t.release_ms, end, wire, peak: t.peak };
        axes.entry(Axis::Out(t.from.clone())).or_default().push(flow);
        axes.entry(Axis::In(t.to.clone())).or_default().push(flow);
        if separate_sites && t.framing_and_openings != 0 {
            // The reply/request direction may use the full framing allowance.
            // Its bytes already belong to the single shared link/Job debit.
            let back = Flow { wire: u128::from(t.framing_and_openings) * u128::from(t.attempts), ..flow };
            axes.entry(Axis::Out(t.to.clone())).or_default().push(back);
            axes.entry(Axis::In(t.from.clone())).or_default().push(back);
        }
        for link in t.links {
            axes.entry(Axis::Link(link)).or_default().push(flow);
        }
        // Hold endpoint resources through the tail as well. A same-host
        // transfer uses both endpoints, even for identical content.
        let held = Flow { start: if separate_sites { 0 } else { flow.start }, end: t.deadline_ms, ..flow };
        for k in [Resource::Host(t.from.clone()), Resource::Host(t.to.clone()), Resource::Job(t.job), Resource::Peer(t.from, t.to)] {
            resources.entry(k).or_default().push(held);
        }
    }
    let mut report = Report {
        scope,
        demand: vec![],
        transfer_lower_ms: Some(0),
        usage: vec![],
        insufficient: false,
        missing_limits: false,
        missing_observations: false,
    };
    for (axis, mut flows) in axes {
        let rate = by_rate.remove(&axis);
        let critical = critical(&mut flows, rate.as_ref())?;
        match rate.as_ref().and_then(|r| r.cap_bps) {
            Some(bps) => report.insufficient |= critical.necessary_bps > u128::from(bps),
            None => report.missing_limits = true,
        }
        report.missing_observations |= rate.as_ref().and_then(|r| r.observed_bps).is_none_or(|n| n == 0);
        let total_wire_bytes = flows.iter().try_fold(0u128, |n, f| n.checked_add(f.wire).ok_or("total wire overflow"))?;
        let work = total_wire_bytes.checked_mul(8000).ok_or("wire time overflow")?;
        let duration = |n: u64| (n > 0).then(|| work.div_ceil(u128::from(n)));
        let total_lower_ms = rate.as_ref().and_then(|r| r.cap_bps).and_then(duration);
        let total_observed_estimate_ms = rate.as_ref().and_then(|r| r.observed_bps).and_then(duration);
        report.transfer_lower_ms = report.transfer_lower_ms.zip(total_lower_ms).map(|(a, b)| a.max(b));
        report.demand.push(Demand { axis, rate, critical, total_wire_bytes, total_lower_ms, total_observed_estimate_ms });
    }
    for (resource, flows) in resources {
        let peak = occupancy(&flows)?;
        let wire_bytes = flows.iter().map(|f| f.wire).sum::<u128>();
        let within_limits = by_limit.get(&resource).map(|l| {
            peak.connections <= l.peak.connections
                && peak.ranges <= l.peak.ranges
                && peak.in_flight <= l.peak.in_flight
                && peak.ram <= l.peak.ram
                && peak.io_bytes <= l.peak.io_bytes
                && wire_bytes <= u128::from(l.wire_bytes)
        });
        report.insufficient |= within_limits == Some(false);
        report.missing_limits |= within_limits.is_none();
        report.usage.push(Usage { resource, peak, wire_bytes, within_limits });
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transfer(to: &str, start: u64, deadline: u64) -> Transfer {
        Transfer {
            job: "one".into(),
            from: "p".into(),
            to: to.into(),
            links: vec!["shared".into()],
            release_ms: start,
            deadline_ms: deadline,
            tail_ms: 10,
            canonical_bytes: 99,
            framing_and_openings: 1,
            attempts: 2,
            peak: Peak { connections: 1, ranges: 3, in_flight: 64, ram: 96, io_bytes: 200 },
        }
    }

    fn plan(cap: Option<u64>) -> Plan {
        let rates =
            vec![Rate { axis: Axis::Link("shared".into()), evidence: "synthetic".into(), cap_bps: cap, observed_bps: Some(800_000) }];
        Plan {
            scope: "cold".into(),
            transfers: vec![transfer("a", 0, 1010), transfer("b", 90, 110), transfer("c", 90, 110)],
            rates,
            limits: vec![],
        }
    }

    #[test]
    fn cold_retries_and_independent_receivers_share_the_tightest_window() {
        let report = preflight(plan(Some(319_999))).unwrap();
        assert!(report.insufficient && report.missing_limits);
        let link = report.demand.iter().find(|d| matches!(&d.axis, Axis::Link(_))).unwrap();
        let w = &link.critical;
        assert_eq!((link.total_wire_bytes, w.start_ms, w.end_ms, w.wire_bytes, w.necessary_bps), (600, 90, 100, 400, 320_000));
        assert_eq!((w.lower_ms, w.observed_estimate_ms), (Some(11), Some(4)));
        let job = report.usage.iter().find(|u| matches!(&u.resource, Resource::Job(_))).unwrap();
        assert_eq!((job.peak.ram, job.peak.connections, job.wire_bytes), (288, 3, 600));
        let at_limit = preflight(plan(Some(320_000))).unwrap();
        assert!(!at_limit.insufficient && at_limit.missing_limits);
    }

    #[test]
    fn full_interval_lower_bound_includes_quiet_receivers_outside_the_busiest_window() {
        let mut p = plan(Some(320_000));
        let link_only = preflight(plan(Some(320_000))).unwrap();
        assert_eq!(link_only.transfer_lower_ms, None);
        for axis in [Axis::Out("p".into()), Axis::In("a".into()), Axis::In("b".into()), Axis::In("c".into())] {
            let cap = if axis == Axis::In("a".into()) { 16_000 } else { 1_000_000 };
            p.rates.push(Rate { axis, evidence: "interval".into(), cap_bps: Some(cap), observed_bps: None });
        }
        let report = preflight(p).unwrap();
        let link = report.demand.iter().find(|d| matches!(&d.axis, Axis::Link(_))).unwrap();
        assert_eq!((link.critical.lower_ms, link.total_lower_ms, link.total_observed_estimate_ms), (Some(10), Some(15), Some(6)));
        assert_eq!(report.transfer_lower_ms, Some(100));
    }

    #[test]
    fn observed_speed_cannot_supply_a_missing_or_zero_cap_or_reset_a_job() {
        let unknown = preflight(plan(None)).unwrap();
        assert!(unknown.missing_limits && !unknown.insufficient);
        assert!(preflight(plan(Some(0))).unwrap().insufficient);
        let mut p = plan(None);
        p.transfers[1].from = "alternate".into();
        p.limits.push(Limit {
            resource: Resource::Job("one".into()),
            peak: Peak { connections: 3, ranges: 9, in_flight: 192, ram: 288, io_bytes: 600 },
            wire_bytes: 599,
        });
        assert!(preflight(p).unwrap().insufficient);
        let mut late = plan(None);
        late.transfers[2].tail_ms = 20;
        assert!(preflight(late).is_err());
    }

    #[test]
    fn independent_limits_cover_handoffs_and_never_silently_drop_a_path() {
        let mut separate = plan(Some(320_000));
        separate.transfers = vec![transfer("a", 0, 100), transfer("b", 100, 200)];
        let report = preflight(separate).unwrap();
        let job = report.usage.iter().find(|u| matches!(&u.resource, Resource::Job(_))).unwrap();
        assert_eq!((job.peak.ram, job.peak.connections, job.wire_bytes), (96, 1, 400));
        let mut over = plan(None);
        over.transfers[0].links = vec!["shared".into(); MAX_INCIDENCES - 1];
        assert!(preflight(over).is_err());
        let mut huge = plan(Some(u64::MAX));
        huge.transfers[0].canonical_bytes = u64::MAX;
        huge.transfers[0].framing_and_openings = u64::MAX;
        huge.transfers[0].attempts = u32::MAX;
        assert!(preflight(huge).unwrap().insufficient);
    }
}
