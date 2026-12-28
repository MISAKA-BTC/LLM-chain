//! RFC-0011 public P2 and RFC-0008 §2.1. A valid threshold or a syntactically
//! valid schedule alone is insufficient. These are reviewed distribution
//! inputs, never a new peer field, a trial default or an operator override.
use super::Params;
use crate::{
    Hash64,
    palw_gc2::{attestation::Threshold, profile::CertificationRules},
};

#[derive(Clone, Copy)]
struct Assessment {
    // Rational values avoid rounding a small upper bound to zero.
    faulty_fraction: (u64, u64),
    horizon_ms: u64,
    parallel_claims: u64,
    estimated_upper_bound: (u64, u64),
    tolerance: (u64, u64),
    evaluation_digest: Hash64,
}

impl Assessment {
    fn covers(&self, concurrency: u64) -> bool {
        let (f, total) = self.faulty_fraction;
        let (n, d) = self.estimated_upper_bound;
        let (limit, scale) = self.tolerance;
        f < total
            && n < d
            && limit < scale
            && u128::from(n) * u128::from(scale) <= u128::from(limit) * u128::from(d)
            && !matches!(self.horizon_ms, 0 | u64::MAX)
            && self.parallel_claims >= concurrency
            && concurrency != 0
            && self.evaluation_digest != Hash64::default()
    }
}

struct Release {
    genesis: Hash64,
    rules: CertificationRules,
    seats: u16,
    approvals: u16,
    p2: Assessment,
    // Full policy ID binds candidate order, supply, randomness, exclusions,
    // replacements and their original timeouts. Review covers abstention
    // and censorship across every rank, including the last replacement.
    minimal: Option<(Hash64, Assessment)>,
}

// No public evaluation is adopted. Historical T12 receipts and isolated
// fixtures do not provide authority to start a new public Genesis.
const REVIEWED: &[Release] = &[];

fn lookup(rows: &[Release], genesis: Hash64, rules: CertificationRules) -> Result<&Release, &'static str> {
    let mut candidates = rows.iter().filter(|r| r.genesis == genesis && r.rules == rules);
    let row = candidates.next().ok_or("missing reviewed public P2 cohort and risk assessment")?;
    let t = Threshold::new(rules.faults, rules.max_positions).map_err(|_| "invalid public P2 threshold")?;
    if candidates.next().is_some()
        || genesis == Hash64::default()
        || row.seats != t.seats()
        || row.approvals != t.approvals()
        || !row.p2.covers(u64::from(rules.max_certificates_per_block))
    {
        return Err("public P2 cohort or evaluation does not cover the configured profile");
    }
    Ok(row)
}

pub(super) fn check(p: &Params) -> Result<(), &'static str> {
    let Some(gc2) = p.palw_public_gc2 else { return Ok(()) };
    if !p.uses_genesis_contract() {
        return Ok(());
    }
    let manifest = gc2.manifest();
    if manifest.genesis != p.genesis.hash || !gc2.public_activation().is_some_and(|a| a.is_mainnet()) {
        return Err("public P2 assessment requires its own Genesis");
    }
    let approved = lookup(REVIEWED, manifest.genesis, manifest.certification)?;
    if let Some(minimal) = gc2.public_minimal_activation() {
        let review = minimal.profile.review.ok_or("missing Minimal review policy")?;
        let (policy, ranks) = approved.minimal.ok_or("missing public all-ranks review assessment")?;
        if policy != review.id() || !ranks.covers(u64::from(review.max_active_reviews)) {
            return Err("public assessment differs from the original Minimal review policy or capacity");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn risk_limit_is_exact_and_must_cover_the_whole_review_capacity() {
        let mut a = Assessment {
            faulty_fraction: (1, 5),
            horizon_ms: 100,
            parallel_claims: 8,
            estimated_upper_bound: (1, u64::MAX),
            tolerance: (1, u64::MAX),
            evaluation_digest: Hash64::from_u64_word(2),
        };
        assert!(a.covers(8));
        assert!(!a.covers(9));
        a.estimated_upper_bound.1 -= 1;
        assert!(!a.covers(1));
        a.estimated_upper_bound = (0, 0);
        assert!(!a.covers(1));
        a.estimated_upper_bound = (0, 1);
        a.evaluation_digest = Hash64::default();
        assert!(!a.covers(1));
    }

    #[test]
    fn isolated_threshold_cannot_supply_missing_or_foreign_public_review() {
        let profile = crate::palw_gc2::profile::fixture_profile_p2(Hash64::from_u64_word(1));
        let rules = profile.manifest().certification;
        let genesis = profile.manifest().genesis;
        let mut rows = [Release {
            genesis,
            rules,
            seats: profile.threshold().seats(),
            approvals: profile.threshold().approvals(),
            p2: Assessment {
                faulty_fraction: (1, 5),
                horizon_ms: 500,
                parallel_claims: u64::from(rules.max_certificates_per_block),
                estimated_upper_bound: (1, 10),
                tolerance: (1, 9),
                evaluation_digest: Hash64::from_u64_word(3),
            },
            minimal: None,
        }];
        assert!(lookup(&[], genesis, rules).is_err());
        assert!(lookup(&rows, genesis, rules).is_ok());
        assert!(lookup(&rows, Hash64::default(), rules).is_err());
        let mut changed = rules;
        changed.max_replay_window_daa -= 1;
        assert!(lookup(&rows, genesis, changed).is_err());
        rows[0].approvals -= 1;
        assert!(lookup(&rows, genesis, rules).is_err());
    }
}
