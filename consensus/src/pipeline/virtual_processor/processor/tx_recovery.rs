//! A recovery eligibility rule shared by native history and production.
//! Neither the producer's mempool nor a local clock determines admissibility.
use super::VirtualStateProcessor;
use crate::model::stores::{ghostdag::GhostdagStoreReader, headers::HeaderStoreReader};
use kaspa_consensus_core::{
    BlockHash, errors::block::RuleError, palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
    palw_state_v2::exec_carrier::LookupError, palw_tx_profile::is_recovery,
    palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy,
};

impl VirtualStateProcessor {
    pub(crate) fn tx_recovery_earliest(
        &self,
        parent: BlockHash,
        daa: u64,
        policy: &SchedulePolicy,
        elapsed: u64,
    ) -> Result<u64, LookupError> {
        let params = &self.native_redemption_params_v33;
        let Some(profile) = params.palw_tx_profile_at(daa) else { return Ok(0) };
        if !profile.matches_schedule(policy) {
            return Err(LookupError::Invalid("recovery profile mismatch"));
        }
        let prefix = policy.rate_clock.origin_ms().checked_add(elapsed).ok_or(LookupError::Invalid("recovery origin overflow"))?;
        let mut cursor = parent;
        let mut first = true;
        profile
            .recovery
            .earliest(prefix, || {
                if !first {
                    // Lazy traversal avoids reading an extra parent at the history bound.
                    cursor = if params.isolated_gc2_profile_at(daa).is_some_and(|p| p.exec_annex_at(daa)) {
                        self.gc2_security_parent_inner_checked_v1(cursor).map_err(|_| LookupError::Local(HistoryUnavailable))?
                    } else {
                        self.ghostdag_store.get_selected_parent(cursor).map_err(|_| LookupError::Local(HistoryUnavailable))?
                    };
                }
                first = false;
                if cursor == params.genesis.hash {
                    return Ok(None);
                }
                let h = self.headers_store.get_header(cursor).map_err(|_| LookupError::Local(HistoryUnavailable))?;
                Ok::<_, LookupError>((h.daa_score >= profile.activation_daa && is_recovery(h.pow_algo_id)).then_some(h.timestamp))
            })?
            .ok_or(LookupError::Invalid("invalid recovery policy or timestamp overflow"))
    }

    pub(super) fn tx_template_time_error(error: LookupError) -> RuleError {
        match error {
            LookupError::Invalid(reason) => RuleError::BadPalwCommitmentShape(reason.into()),
            LookupError::Local(fault) => RuleError::LocalNativeStateContextUnavailable(fault),
        }
    }

    pub(super) fn tx_template_recovery_floor(&self, parent: BlockHash, daa: u64) -> Result<u64, RuleError> {
        if self.native_redemption_params_v33.palw_tx_profile_at(daa).is_none() {
            return Ok(0);
        }
        let policy =
            self.exec_schedule_policy_at(daa).ok_or_else(|| RuleError::BadPalwCommitmentShape("missing recovery schedule".into()))?;
        let elapsed = self.exec_rate_clock_ms(parent, &policy).map_err(Self::tx_template_time_error)?;
        self.tx_recovery_earliest(parent, daa, &policy, elapsed).map_err(Self::tx_template_time_error)
    }
}
