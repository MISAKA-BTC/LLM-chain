//! RFC-0010 cold material planning for an external, already prepared Job.
//! The caller checks the candidate on the selected parent. These are consensus
//! clock bounds, never a permission to run a wall-clock transfer.
use crate::delivery::{Plan, Report, preflight};
use kaspa_consensus_core::{
    config::params::Params,
    palw_fast_final600::{ORIGINAL_WINDOW_MS, offer::JobOfferV1},
};
use serde::Deserialize;
use std::io;

pub const MAX_PLAN_BYTES: usize = 4 * 1024 * 1024;
const MAX_TRANSFERS: usize = 2048;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Booking {
    plan: Plan,
    /// For this offer, (zero-based review turn, cold offset). Null for competitors.
    turns: Vec<Option<(u32, u64)>>,
    cold_bytes: u64,
}

#[derive(Debug)]
pub struct Schedule {
    scope: String,
    job: String,
    certificate_cut: u64,
    response_ms: u64,
    turns: usize,
    startup_ms: u64,
    deadline_ms: u64,
}

fn bad(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

impl Schedule {
    pub fn new(params: &Params, daa: u64, offer: &JobOfferV1) -> io::Result<Self> {
        let profile = params.palw_fast_final600_at(daa).ok_or_else(|| bad("missing active Job profile"))?;
        offer.validate(&profile)?;
        let policy = profile.review.ok_or_else(|| bad("missing minimal review policy"))?;
        let terms = offer.review.as_ref().ok_or_else(|| bad("missing Job review terms"))?;
        if offer.version != 2 || daa >= terms.original_deadline_daa || daa >= offer.job.deadline_exclusive_daa {
            return Err(bad("delivery needs a live v2 Job at the original DAA"));
        }
        let start = profile.cycle_start(offer.cycle_sequence).map_err(bad)?;
        let frozen = start.checked_add(ORIGINAL_WINDOW_MS[1]).ok_or_else(|| bad("review freeze overflow"))?;
        let certificate_cut = policy.randomness.absolute(frozen, terms.original_deadline_ms).map_err(bad)?[8];
        let result = Self {
            scope: format!("external-review-v1/{}/{}", params.genesis.hash, offer.profile),
            job: offer.id().to_string(),
            certificate_cut,
            response_ms: policy.response_timeout_ms,
            turns: 2 * (1 + usize::from(policy.max_replacements)),
            startup_ms: policy.supply.startup_timeout_ms,
            deadline_ms: terms.original_deadline_ms,
        };
        result.validate()?;
        Ok(result)
    }
    fn cut(&self, index: usize) -> io::Result<u64> {
        self.response_ms
            .checked_mul(index as u64)
            .and_then(|span| self.certificate_cut.checked_add(span))
            .ok_or_else(|| bad("review turn overflow"))
    }
    fn validate(&self) -> io::Result<()> {
        if self.turns > MAX_TRANSFERS
            || self.response_ms == 0
            || self.cut(self.turns)?.checked_add(self.startup_ms).is_none_or(|end| end >= self.deadline_ms)
        {
            return Err(bad("review turns cannot preserve the original supply window"));
        }
        Ok(())
    }
    pub fn scope(&self) -> &str {
        &self.scope
    }
    pub fn job(&self) -> &str {
        &self.job
    }
    pub fn turn_count(&self) -> usize {
        self.turns
    }
    pub fn first_release_ms(&self) -> u64 {
        self.certificate_cut
    }
    pub fn response_ms(&self) -> u64 {
        self.response_ms
    }
    pub fn startup_ms(&self) -> u64 {
        self.startup_ms
    }
    pub fn deadline_ms(&self) -> u64 {
        self.deadline_ms
    }

    /// Retain concurrent transfers in every shared resource sum. They cannot
    /// supply cold ranges to this Job or to a different replacement.
    pub fn assess(&self, bytes: &[u8]) -> io::Result<Report> {
        if bytes.len() > MAX_PLAN_BYTES {
            return Err(bad("oversized delivery plan"));
        }
        let Booking { plan, turns, cold_bytes } =
            serde_json::from_slice(bytes).map_err(|_| bad("invalid review delivery inventory"))?;
        if plan.scope != self.scope
            || cold_bytes == 0
            || turns.len() != plan.transfers.len()
            || turns.len() > MAX_TRANSFERS
            || turns.len() < self.turns
        {
            return Err(bad("delivery scope or cold review inventory differs"));
        }
        let mut routes = vec![(None, Vec::new()); self.turns];
        for (transfer, turn) in plan.transfers.iter().zip(turns) {
            if transfer.job != self.job {
                if turn.is_some() {
                    return Err(bad("another Job is assigned to this review"));
                }
                continue;
            }
            let (role, offset) = turn.ok_or_else(|| bad("unassigned review transfer"))?;
            let i = role as usize;
            let (receiver, intervals) = routes.get_mut(i).ok_or_else(|| bad("unknown review turn"))?;
            if transfer.release_ms < self.cut(i)?
                || transfer.deadline_ms > self.cut(i + 1)?
                || transfer.tail_ms == 0
                || transfer.framing_and_openings == 0
                || receiver.replace(transfer.to.as_str()).is_some_and(|prior| prior != transfer.to.as_str())
            {
                return Err(bad("delivery needs one receiver, framing and replay inside the original turn"));
            }
            let end = offset
                .checked_add(transfer.canonical_bytes)
                .filter(|n| *n <= cold_bytes)
                .ok_or_else(|| bad("invalid cold byte interval"))?;
            intervals.push((offset, end));
        }
        for (_, mut ranges) in routes {
            ranges.sort_unstable();
            let mut covered = 0;
            for (start, end) in ranges {
                if start > covered {
                    break;
                }
                covered = covered.max(end);
            }
            if covered != cold_bytes {
                return Err(bad("incomplete cold inventory for a review turn"));
            }
        }
        preflight(plan).map_err(bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn schedule() -> Schedule {
        Schedule {
            scope: "s".into(),
            job: "a".into(),
            certificate_cut: 100,
            response_ms: 100,
            turns: 2,
            startup_ms: 10,
            deadline_ms: 311,
        }
    }
    fn inventory() -> Value {
        let peak = json!({"connections":1,"ranges":1,"in_flight":1,"ram":2,"io_bytes":2});
        let send = |release: u64, size: u64| {
            json!({"job":"a","from":"x","to":"y","links":[],
            "release_ms":release,"deadline_ms":release+100,"tail_ms":10,"canonical_bytes":size,
            "framing_and_openings":1,"attempts":2,"peak":peak})
        };
        let limits=[json!({"host":"x"}),json!({"host":"y"}),json!({"job":"a"}),json!({"peer":["x","y"]})]
            .map(|resource|json!({"resource":resource,"peak":{"connections":2,"ranges":2,"in_flight":2,"ram":4,"io_bytes":4},"wire_bytes":46}));
        let rates = [json!({"out":"x"}), json!({"in":"y"})].map(|axis| json!({"axis":axis,"cap_bps":2200,"evidence":"local"}));
        json!({"plan":{"scope":"s","transfers":[send(100,6),send(100,4),send(200,10)],"rates":rates,"limits":limits},
            "turns":[[0,0],[0,6],[1,0]],"cold_bytes":10})
    }
    fn check(v: &Value) -> io::Result<Report> {
        schedule().assess(&serde_json::to_vec(v).unwrap())
    }
    #[test]
    fn retries_overlap_and_competing_jobs_do_not_cover_a_missing_interval() {
        let base = inventory();
        let report = check(&base).unwrap();
        assert!(!report.insufficient && !report.missing_limits && report.missing_observations);
        assert_eq!(report.demand[0].total_wire_bytes, 46);
        for (path, value) in [
            ("/turns/1/1", json!(5)),
            ("/turns/1/1", json!(u64::MAX)),
            ("/plan/transfers/0/to", json!("z")),
            ("/plan/transfers/2/job", json!("b")),
            ("/plan/scope", json!("other")),
            ("/plan/transfers/0/deadline_ms", json!(201)),
            ("/plan/transfers/2/release_ms", json!(199)),
            ("/plan/transfers/1/tail_ms", json!(0)),
        ] {
            let mut changed = base.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(check(&changed).is_err(), "{path}");
        }
        let mut concurrent = base;
        let mut rival = concurrent["plan"]["transfers"][0].clone();
        rival["job"] = json!("b");
        concurrent["plan"]["transfers"].as_array_mut().unwrap().push(rival);
        concurrent["turns"].as_array_mut().unwrap().push(Value::Null);
        let report = check(&concurrent).unwrap();
        assert!(report.insufficient && report.missing_limits);
    }
    #[test]
    fn all_replacements_and_supply_must_fit_strictly_before_the_original_deadline() {
        let mut s = schedule();
        assert!(s.validate().is_ok());
        s.deadline_ms = 310;
        assert!(s.validate().is_err());
        s.deadline_ms = u64::MAX;
        s.turns = 4;
        assert!(s.assess(&serde_json::to_vec(&inventory()).unwrap()).is_err());
        s.certificate_cut = u64::MAX - 1;
        assert!(s.validate().is_err());
    }
}
