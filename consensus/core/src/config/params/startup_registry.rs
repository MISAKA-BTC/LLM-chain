//! The funded release pins original class openings and service terms. Only
//! the selected ledger can grant a mining right or open an additional market.
use super::{Params, mainnet_tir};
use crate::{
    Hash64,
    palw_bond_budget_v1::{first_exec::GenesisExec, palw_bond_budget_export_cap_v1},
    palw_mode_v2::{PalwConsensusMode, PalwModeV2Error as Error},
    palw_state_v2::PalwConsensusObjectV2 as Object,
};
use std::collections::BTreeSet;

fn genesis_models(objects: &[Object]) -> impl Iterator<Item = (Hash64, Hash64)> + '_ {
    objects.iter().filter_map(|object| match object {
        Object::ClassRegistered { class_id, artifact_root, .. }
        | Object::ClassRegisteredTirV1 { class_id, artifact_root, .. }
        | Object::ClassRegisteredGenV1 { class_id, artifact_root, .. } => Some((*class_id, *artifact_root)),
        _ => None,
    })
}

fn check_models(models: &[(Hash64, Hash64)]) -> Result<(), Error> {
    let mut ids = BTreeSet::new();
    let mut artifacts = BTreeSet::new();
    if models.is_empty()
        || models.iter().any(|&(id, artifact)| {
            id == Hash64::default() || artifact == Hash64::default() || !ids.insert(id) || !artifacts.insert(artifact)
        })
    {
        return Err(Error::Invalid("missing, empty or duplicate Genesis model identity or artifact"));
    }
    Ok(())
}

impl Params {
    /// Preserve the authenticated genesis object order used for market opening.
    /// The existing enrollment path owns other networks and older profiles.
    pub fn autonomous_genesis_models(&self) -> Option<Vec<(Hash64, Hash64)>> {
        let PalwConsensusMode::ConsensusV2(bundle) = &self.palw_consensus_mode else { return None };
        self.autonomous_model_governance_at(u64::MAX).then(|| genesis_models(&bundle.genesis_objects).collect())
    }

    pub(crate) fn genesis_exec_policy(&self) -> Option<GenesisExec> {
        let card = mainnet_tir::catalog(self)?;
        (self.autonomous_model_governance_at(u64::MAX) && self.genesis.hash == card.genesis).then_some(card.first_exec)
    }

    /// Called on both the shipped base and each reviewed prospective schedule.
    /// Until P2 the work openings stay pinned but dormant. Requiring the future
    /// container, a live committee or a signed assignment here would deadlock
    /// bootstrap. The normal selected-state admission checks all three inputs
    /// under the contract of the operation that actually needs them.
    pub fn validate_startup_registry(&self) -> Result<(), Error> {
        let Some(models) = self.autonomous_genesis_models() else {
            if self.autonomous_model_governance_at(u64::MAX) {
                return Err(Error::Invalid("autonomous governance requires funded Genesis models"));
            }
            return Ok(());
        };
        check_models(&models)?;
        let PalwConsensusMode::ConsensusV2(bundle) = &self.palw_consensus_mode else { unreachable!() };
        let card = mainnet_tir::catalog(self).ok_or(Error::Invalid("missing approved Mainnet TIR and service card"))?;
        let work = card.verified_work(self, bundle)?;
        let activation = work.first().ok_or(Error::Invalid("missing paid Genesis model opening"))?.activation_daa;
        if !self.autonomous_model_governance_at(activation)
            || !self.palw_exec_service_active_at(activation)
            || self.palw_winner_service_capacity_at(activation).is_none()
            || self.palw_winner_material_stock_at(activation).is_none_or(|n| n == 0)
            || self.palw_local_evidence_policy_at(activation).is_none()
            || self.palw_split_filing_policy_at(activation).is_none()
            || self.palw_post_final_policy_at(activation).is_none()
            || !self.palw_model_bond_allocation_active_at(activation)
        {
            return Err(Error::Invalid("Genesis work requires active mining, service and allocation terms at its container boundary"));
        }
        if self.palw_resident_service_v3.is_some() {
            if self.palw_resident_service_v3 != Some(activation)
                || self.palw_genesis_work_v1.as_deref() != Some(&work)
                || self.palw_active_exec_schedule_at(activation).is_none()
            {
                return Err(Error::Invalid("P2 work, EXEC schedule or activation differs from Genesis"));
            }
            self.check_genesis_work_schedule().map_err(|e| Error::InvalidOwned(e.to_string()))?;
        } else if self.palw_genesis_work_v1.is_some() {
            return Err(Error::Invalid("Genesis work cannot be installed before P2"));
        }
        let first = self.first_lead_genesis_policy().ok_or(Error::Invalid("missing first Lead card"))?;
        let mirror = bundle.state.bond_budget().ok_or(Error::Invalid("missing first EXEC budget"))?;
        first.validate(mirror).map_err(Error::Invalid)?;
        let exec = card.first_exec;
        if self.genesis_exec_policy() != Some(exec)
            || bundle.state.genesis_exec != Some(exec)
            || bundle.state.first_lead_policy != Some(first)
            || self.palw_first_lead_t12.is_some()
            || bundle.state.first_lead_testnet12.is_some()
            || mirror.from_daa != card.budget.activation.daa_score()
            || mirror.policy != card.budget.policy
            || mirror.allocation.as_ref() != Some(&(card.allocation.activation.daa_score(), card.allocation.policy.clone()))
            || !self.palw_exec_service_active_at(exec.activation_daa)
        {
            return Err(Error::Invalid("first EXEC differs from the original budget, allocation or service contract"));
        }
        exec.validate(first).map_err(Error::Invalid)?;
        let post = self.palw_post_final_policy_at(exec.activation_daa).ok_or(Error::Invalid("missing first EXEC liability"))?;
        let clock = self.palw_winner_court_clock.ok_or(Error::Invalid("missing first EXEC Court clock"))?;
        post.terms(exec.activation_daa, clock, exec.reward_sompi).map_err(Error::Invalid)?;
        let rate = palw_bond_budget_export_cap_v1(&mirror.policy, 1_000);
        let liability = u128::from(exec.reward_sompi) * 1_000;
        if rate == 0 {
            return Err(Error::Invalid("missing first EXEC export capacity"));
        }
        let obligation = liability.div_ceil(u128::from(rate));
        if obligation < u128::from(post.miner_liability_sompi) || obligation > u128::from(crate::constants::MAX_SOMPI) {
            return Err(Error::Invalid("first EXEC quote cannot satisfy the miner liability floor or supply limit"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genesis_models_need_unique_nonempty_id_and_artifact() {
        let h = Hash64::from_u64_word;
        let a = (h(1), h(2));
        let b = (h(3), h(4));
        assert!(check_models(&[a]).is_ok());
        assert!(check_models(&[b, a]).is_ok());
        for rows in [vec![], vec![(h(0), a.1)], vec![(a.0, h(0))], vec![a, (a.0, b.1)], vec![a, (b.0, a.1)]] {
            assert!(check_models(&rows).is_err());
        }
    }

    #[test]
    fn old_profiles_cannot_gain_autonomous_genesis_authority() {
        use super::super::{MAINNET_PARAMS, palw_t12_shipped_params};
        for params in [MAINNET_PARAMS, palw_t12_shipped_params()] {
            assert!(params.autonomous_genesis_models().is_none());
            assert!(params.genesis_exec_policy().is_none());
            assert!(params.validate_startup_registry().is_ok());
        }
    }
}
