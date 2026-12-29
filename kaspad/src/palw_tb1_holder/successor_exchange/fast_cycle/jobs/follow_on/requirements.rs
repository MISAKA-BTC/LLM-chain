//! A conditional estimate of the prefix already intersected by coverage.
//! No extra authorizations, credits, delivery windows or reservations.
use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Series {
    pub(super) jobs: u64,
    pub(super) original_cap_sompi: u128,
    pub(super) job_carrier_at_quote_sompi: u128,
    pub(super) actions: u128,
    pub(super) service_sompi: u128,
    pub(super) transport_cap_sompi: u128,
    pub(super) input_bound_sompi: Option<u128>,
}

impl Forecast {
    pub(super) fn requirements(&self, current: u64, sequences: &[u64], original_fee: u64) -> Option<Series> {
        if sequences.first().is_some_and(|s| *s <= current)
            || sequences.len() > MAX_PROBES
            || sequences.windows(2).any(|s| s[0] >= s[1])
        {
            return None;
        }
        let mut carrier = u128::from(self.carrier_fee);
        for (i, seq) in sequences.iter().enumerate() {
            if self.slots.get(i)?.0 != *seq {
                return None;
            }
            carrier += u128::from(*self.later_fees.get(seq)?);
        }
        // At most MAX_PROBES + 1 u64 values per dimension. Only the
        // template's fixed prices repeat. Each Job carrier is repriced.
        let jobs = sequences.len() as u64 + 1;
        let count = u128::from(jobs);
        // Each action consumes at most the initial review coin. Actual
        // later actions spend diminishing change, never another Job's coin.
        let inputs = std::iter::once(&current)
            .chain(sequences)
            .try_fold(0u128, |total, seq| total.checked_add(u128::from(*self.review_inputs.get(seq)?)));
        Some(Series {
            input_bound_sompi: inputs.and_then(|n| n.checked_mul(u128::from(self.review.actions))),
            jobs,
            original_cap_sompi: u128::from(original_fee) * count,
            job_carrier_at_quote_sompi: carrier,
            actions: u128::from(self.review.actions) * count,
            service_sompi: u128::from(self.review.service_sompi) * count,
            transport_cap_sompi: u128::from(self.review.transaction_sompi) * count,
        })
    }
}

// Even if every Job in the prefix reached a *distinct* eligible anchor,
// a count says nothing about future selected Work.
pub(super) fn uncovered(depth: u32, work_le: Hash64, ready: usize) -> (u64, Hash64) {
    (u64::from(depth).saturating_sub(1).saturating_sub(ready as u64), work_le)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditional_depth_never_credits_future_work() {
        let work = Hash64::from_u64_word(17);
        assert_eq!(uncovered(4, work, 2), (1, work));
        assert_eq!(uncovered(0, work, MAX_PROBES), (0, work));
        assert_eq!(uncovered(1, work, 0), (0, work));
    }
}
