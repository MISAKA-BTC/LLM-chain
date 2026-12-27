//! Read-only admission for an unsigned offer. This never authorizes a signature
//! or replaces strict accounting on replay and reservation.
use super::{JobSource, Trial, authority::Authority, bad};
use std::{io, time::Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Resource {
    Reward,
    OriginalFee,
    ReviewFee,
    Actions,
    SignedBytes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hold {
    resource: Resource,
    used: u64,
    limit: u64,
    required: u64,
    missing: u64,
}

fn first_hold(rows: &[(Resource, u64, u64, u64)]) -> io::Result<Option<Hold>> {
    let mut first = None;
    for &(resource, used, limit, required) in rows {
        // Even a later corrupt retained debit must take precedence over a hold.
        let available = limit.checked_sub(used).ok_or_else(|| bad("retained Job debit exceeds its signed authority"))?;
        if first.is_none() && required > available {
            first = Some(Hold { resource, used, limit, required, missing: required - available });
        }
    }
    Ok(first)
}

#[derive(Default)]
pub(super) struct Reporter(Option<(Hold, Instant)>);

impl JobSource {
    pub(super) fn budget_available(&mut self, trial: &Trial, authority: &Authority, daa: u64, message: &[u8]) -> io::Result<bool> {
        let economics = trial.offer.job.economics.ok_or_else(|| bad("unsigned Job lost its frozen economics"))?;
        if economics.w_job_max != self.terms.w_job_max {
            return Err(bad("unsigned Job work differs from its signed template"));
        }
        let (review_limit, review_fee) = match (&self.minimal, trial.offer.review) {
            (Some(template), Some(review)) => (template.maximum_total_review_fees_sompi, review.fee_maximum_sompi),
            (None, None) => (0, 0),
            _ => return Err(bad("unsigned Job changes its review funding authority")),
        };
        let (actions, signed, bytes) = authority.fresh_job_usage(daa, self.id, trial.ordinal, trial.offer.cycle_sequence, message)?;
        let Some(hold) = first_hold(&[
            (Resource::Reward, self.reserved_reward, self.terms.maximum_total_reward_sompi, economics.reserved_reward),
            (
                Resource::OriginalFee,
                self.reserved_original_fees,
                self.terms.maximum_total_original_fees_sompi,
                trial.offer.original_fee.maximum_fee,
            ),
            (Resource::ReviewFee, self.reserved_review_fees, review_limit, review_fee),
            (Resource::Actions, actions, u64::from(authority.terms.maximum_actions), 1),
            (Resource::SignedBytes, signed, authority.terms.maximum_signed_bytes, bytes),
        ])?
        else {
            self.reporter.0 = None;
            return Ok(true);
        };
        if self.reporter.0.is_none_or(|(prior, at)| prior.resource != hold.resource || at.elapsed().as_secs() >= 30) {
            kaspa_core::warn!(
                "[palw-tb1-holder] unsigned Job held template={} worker={} ordinal={} retained={} daa={} resource={:?} used={} limit={} required={} missing={}. Recheck native terms within existing limits or use separately authorized work. No retained debit released.",
                self.id,
                authority.id(),
                trial.ordinal,
                self.trials.len(),
                daa,
                hold.resource,
                hold.used,
                hold.limit,
                hold.required,
                hold.missing
            );
            self.reporter.0 = Some((hold, Instant::now()));
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_shortfall_is_exact_for_each_limit_and_never_frees_restored_debits() {
        for resource in [Resource::Reward, Resource::OriginalFee, Resource::ReviewFee, Resource::Actions, Resource::SignedBytes] {
            let required = if resource == Resource::Actions { 1 } else { 7 };
            let used = u64::MAX - required;
            assert_eq!(first_hold(&[(resource, used, u64::MAX, required)]).unwrap(), None);
            let row = (resource, used + 1, u64::MAX, required);
            let hold = first_hold(&[row]).unwrap().unwrap();
            assert_eq!(hold.resource, resource);
            assert_eq!(hold.missing, 1);
            assert!(first_hold(&[row, (Resource::ReviewFee, 1, 0, 0)]).is_err());
        }
        assert_eq!(first_hold(&[(Resource::ReviewFee, 0, 0, 0)]).unwrap(), None);
    }

    #[test]
    fn two_jobs_compete_against_original_limit_and_replay_remains_strict() {
        let (reward, fee) = super::super::checked_budget(0, 0, 60, 4, 100, 10).unwrap();
        let check = |amount| first_hold(&[(Resource::Reward, reward, 100, amount), (Resource::OriginalFee, fee, 10, 6)]);
        assert_eq!(check(60).unwrap().unwrap().missing, 20);
        assert!(super::super::checked_budget(reward, fee, 60, 6, 100, 10).is_err());
        assert_eq!(check(40).unwrap(), None);
    }
}
