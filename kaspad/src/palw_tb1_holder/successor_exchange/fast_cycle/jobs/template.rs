//! A separate three-owner authority for v2 Jobs and a bounded native successor chain.
//! The v1 template keeps its exact lease and never gains these permissions.
use super::*;
pub(super) use misaka_palw_remote::tb1_exposure::resident_authority::JobTemplateV2 as TemplateV2;
use kaspa_consensus_core::{
    palw_minimal_review_v1::MinimalReviewJobTermsV1,
    palw_state_v2::{PalwChainStateV2, fast_cycle::FastCycleLeaseReceipt},
    palw_tb1::vss_public::successor_ready::CommonVssEpoch,
};

pub(super) const DOMAINS_V2: [&[u8]; 3] = [
    b"MISAKA/resident-job-template/input/v2",
    b"MISAKA/resident-job-template/reward/v2",
    b"MISAKA/resident-job-template/original-and-review-fees/v2",
];
pub(super) trait LocalTemplateV2 {
    fn validate(&self,params:&Params,authority:&authority::Authority)->io::Result<usize>;
    fn selected_lease(&self,state:&PalwChainStateV2,sequence:u64)->io::Result<Option<FastCycleLeaseReceipt>>;
}
impl LocalTemplateV2 for TemplateV2 {
    fn validate(&self, params: &Params, authority: &authority::Authority) -> io::Result<usize> {
        self.check_finite()?;
        let count = self.base.validate(params, authority)?;
        let policy = params.palw_fast_final600.and_then(|p| p.review)
            .ok_or_else(|| bad("v2 Job source lacks an adopted minimal review profile"))?;
        if self.version != 2 || self.initial_authority == Hash64::default()
            || u32::from(self.maximum_successor_generations) >= authority.terms.maximum_leases
            || self.review_fee_inputs.len() != count || self.maximum_total_review_fees_sompi == 0
            || self.base.job.gc2.version != kaspa_consensus_core::palw_gc2::registration::MINIMAL_REVIEW_VERSION
        { return Err(bad("invalid finite v2 Job successor or review authority")); }
        self.review.check_policy(&policy)?;
        let mut sources: BTreeSet<_> = self.base.original_fee_inputs.iter().map(|p| (p.transaction_id, p.index)).collect();
        for point in &self.review_fee_inputs {
            if point.transaction_id == Hash64::default()
                || *point == self.base.job.quote.funding_bond.0 || *point == self.review.miner_bond.0
                || !sources.insert((point.transaction_id, point.index))
            { return Err(bad("v2 Job source repeats or borrows protected service funding")); }
        }
        if sources.contains(&(self.review.miner_bond.0.transaction_id, self.review.miner_bond.0.index)) {
            return Err(bad("v2 Job source borrows its miner responsibility Bond"));
        }
        Ok(count)
    }

    fn selected_lease(&self, state: &PalwChainStateV2, sequence: u64) -> io::Result<Option<FastCycleLeaseReceipt>> {
        let Some(initial) = state.fast_cycle_lease(self.base.lease)? else { return Ok(None) };
        if state.tb1_cohort_authority(initial.lease.role_assignment)? != Some(self.initial_authority) {
            return Err(bad("initial Job authority differs from its certified native lease"));
        }
        let Some(epoch) = CommonVssEpoch::from_state(state)? else { return Ok(None) };
        let mut assignment = initial.lease.role_assignment;
        let mut authority = self.initial_authority;
        let mut seen = BTreeSet::new();
        for generation in 0..=self.maximum_successor_generations {
            if !seen.insert(authority) { return Err(bad("native Job successor chain repeats an authority")); }
            if assignment == epoch.assignment && epoch.authority_id == Some(authority) {
                let mut selected = None;
                for lease in state.fast_cycle_leases()? {
                    if lease.profile.id() != self.base.profile || lease.closed()
                        || lease.lease.role_assignment != assignment || lease.lease.role_epoch != epoch.epoch_number
                        || !lease.lease.admits_sequence(sequence) { continue; }
                    if generation == 0 && lease.id() != self.base.lease { continue; }
                    if selected.replace(lease).is_some() {
                        return Err(bad("native successor has ambiguous authorized cycle leases"));
                    }
                }
                return Ok(selected);
            }
            if generation == self.maximum_successor_generations { break; }
            let Some(next) = state.tb1_cohort_successor(authority)? else { return Ok(None) };
            if next.contains(&Hash64::default()) || state.tb1_cohort_authority(next[0])? != Some(next[1]) {
                return Err(bad("Job successor edge lacks its exact certified key authority"));
            }
            assignment = next[0]; authority = next[1];
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn minimal_job_consent_never_reuses_the_legacy_template_domains() {
        for (new, old) in DOMAINS_V2.iter().zip([INPUT_POLICY, REWARD_POLICY, FEE_POLICY]) {
            assert_ne!(*new, old);
        }
        assert_ne!(DOMAINS_V2[0], DOMAINS_V2[1]);
        assert_ne!(DOMAINS_V2[1], DOMAINS_V2[2]);
    }
}
