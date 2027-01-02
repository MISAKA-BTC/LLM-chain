//! A separate three-owner authority for v2 Jobs and a bounded native successor chain.
//! The v1 template keeps its exact lease and never gains these permissions.
use super::*;
pub(super) use misaka_palw_remote::tb1_exposure::resident_authority::JobTemplateV2 as TemplateV2;
pub(super) trait LocalTemplateV2 {
    fn validate(&self, params: &Params, authority: &authority::Authority) -> io::Result<usize>;
}
impl LocalTemplateV2 for TemplateV2 {
    fn validate(&self, params: &Params, authority: &authority::Authority) -> io::Result<usize> {
        self.check_finite()?;
        let count = self.base.validate(params, authority)?;
        let policy = params
            .palw_fast_final600
            .and_then(|p| p.review)
            .ok_or_else(|| bad("v2 Job source lacks an adopted minimal review profile"))?;
        if self.version != 2
            || self.initial_authority == Hash64::default()
            || u32::from(self.maximum_successor_generations) >= authority.terms.maximum_leases
            || self.review_fee_inputs.len() != count
            || self.maximum_total_review_fees_sompi == 0
            || self.base.job.gc2.version != kaspa_consensus_core::palw_gc2::registration::MINIMAL_REVIEW_VERSION
        {
            return Err(bad("invalid finite v2 Job successor or review authority"));
        }
        self.review.check_policy(&policy)?;
        let mut sources: BTreeSet<_> = self.base.original_fee_inputs.iter().map(|p| (p.transaction_id, p.index)).collect();
        for point in &self.review_fee_inputs {
            if point.transaction_id == Hash64::default()
                || *point == self.base.job.quote.funding_bond.0
                || *point == self.review.miner_bond.0
                || !sources.insert((point.transaction_id, point.index))
            {
                return Err(bad("v2 Job source repeats or borrows protected service funding"));
            }
        }
        if sources.contains(&(self.review.miner_bond.0.transaction_id, self.review.miner_bond.0.index)) {
            return Err(bad("v2 Job source borrows its miner responsibility Bond"));
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn funding_and_worker_choose_only_one_template() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let old = dir.join("resident-job-template-v1.borsh");
        let new = dir.join("resident-job-template-v2.borsh");
        assert!(read_template(dir).unwrap().is_none());
        let packet = SignedTemplate { body: vec![1, 2], keys: [[0; 2592]; 3], signatures: [[0; 4627]; 3] };
        std::fs::write(&old, borsh::to_vec(&packet).unwrap()).unwrap();
        assert!(!read_template(dir).unwrap().unwrap().1);
        std::fs::write(&new, borsh::to_vec(&packet).unwrap()).unwrap();
        assert!(read_template(dir).is_err());
        std::fs::remove_file(&old).unwrap();
        assert!(read_template(dir).unwrap().unwrap().1);
        std::fs::write(&new, [0u8; 3]).unwrap();
        assert!(read_template(dir).is_err());
    }

    #[test]
    fn minimal_job_consent_never_reuses_the_legacy_template_domains() {
        for (new, old) in JOB_DOMAINS_V2.iter().zip(JOB_DOMAINS_V1) {
            assert_ne!(*new, old);
        }
        assert_ne!(JOB_DOMAINS_V2[0], JOB_DOMAINS_V2[1]);
        assert_ne!(JOB_DOMAINS_V2[1], JOB_DOMAINS_V2[2]);
    }
}
