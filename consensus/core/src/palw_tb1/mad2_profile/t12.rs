//! RFC-0001 §3.1 prospective transition for an already enrolled Testnet12.
//! Preserve the original model registry, service plans and signed duties.
//! Unlike the Mainnet genesis profile this never installs genesis markets.
use super::Params;
use crate::{Hash, Hash64};
use sha3::{Digest, Sha3_512};

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, borsh::BorshSerialize)]
#[serde(deny_unknown_fields)]
pub struct Fence {
    pub genesis: Hash64,
    pub activation_daa: u64,
    pub prior_params: Hash,
    pub prior_schedule: Hash,
}

impl Fence {
    pub(crate) fn id(&self) -> Hash64 {
        let bytes = borsh::to_vec(self).expect("fixed T12 model authority fence");
        Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/T12/model-admit-stop/v1").chain_update(bytes).finalize().into())
    }

    pub(crate) fn valid(&self, prior: &Params) -> bool {
        let at = self.activation_daa;
        prior.is_palw_testnet12_genesis()
            && !prior.is_paid_devnet()
            && prior.genesis.hash == self.genesis
            && at != u64::MAX
            && prior.palw_t12_model_authority.is_none()
            && prior.palw_mad2_first.is_some_and(|stage| stage.activation_daa < at)
            && prior.public_model_profile_at(at).is_some()
            && prior.palw_current_protocol_cut().is_some_and(|cut| cut < at)
            && prior.palw_first_lead_t12.is_none_or(|f| f.activation_daa < at)
            && prior.palw_tb1_generation.is_none_or(|r| r.activation_daa < at)
            && !prior.fence_schedule_v1().contains(&at)
            && !prior.palw_annual_catalog_activations_v1().contains(&at)
            && self.prior_params == prior.consensus_params_id()
            && self.prior_schedule == prior.consensus_schedule_id()
    }
}

impl Params {
    /// Governance powers only. Never select genesis-specific funding or mint
    /// another market on a migrated ledger.
    pub fn restricted_model_authority_at(&self, daa: u64) -> bool {
        self.autonomous_model_governance_at(daa) || self.palw_t12_model_authority.is_some_and(|f| daa >= f.activation_daa)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::params::{OverrideParams, palw_t12_shipped_params};

    #[test]
    fn autonomous_t12_preserves_history_and_fires_after_mad2() {
        use crate::fork_id_v1::fork_id_v1;
        let (mut prior, enrollment) = crate::palw_tb1::mad2_first::fixture();
        prior.install_mad2_first_activation(enrollment).unwrap();
        let at = enrollment.activation_daa + 100;
        let fence = Fence {
            genesis: prior.genesis.hash,
            activation_daa: at,
            prior_params: prior.consensus_params_id(),
            prior_schedule: prior.consensus_schedule_id(),
        };
        assert!(fence.valid(&prior));
        assert!(!Fence { activation_daa: enrollment.activation_daa, ..fence }.valid(&prior));
        assert!(!Fence { prior_schedule: Hash::default(), ..fence }.valid(&prior));
        let mut next = prior.clone();
        next.palw_t12_model_authority = Some(fence);
        next.validate_palw_v2().unwrap();
        assert_eq!(next.consensus_identity_id(), prior.consensus_identity_id());
        assert_eq!(next.consensus_params_id_at_role_cut(at - 1), fence.prior_params);
        assert_eq!(fork_id_v1(&next, at - 1).fired, fork_id_v1(&prior, at - 1).fired);
        assert_ne!(fork_id_v1(&next, at).fired, fork_id_v1(&prior, at).fired);
        assert!(next.model_rotation_profile_at(at - 1).is_some());
        assert!(next.model_rotation_profile_at(at).is_none());
        assert!(next.restricted_model_authority_at(enrollment.end().unwrap()));
        assert!(!next.autonomous_model_governance_at(at));
        let wire = serde_json::to_vec(&OverrideParams::from(next.clone())).unwrap();
        let restored = prior.override_params(serde_json::from_slice(&wire).unwrap()).unwrap();
        assert_eq!(restored.consensus_params_id(), next.consensus_params_id());
    }

    #[test]
    #[ignore = "requires the actual T12 predecessor profile"]
    fn autonomous_t12_pins_existing_ledger_without_genesis_activation() {
        let bytes = std::fs::read(std::env::var("T12_FIRST_PROFILE").unwrap()).unwrap();
        let load = |fence| {
            let mut overrides: OverrideParams = serde_json::from_slice(&bytes).unwrap();
            overrides.palw_t12_model_authority = fence;
            palw_t12_shipped_params().override_params(overrides)
        };
        let prior = load(None).unwrap();
        let at = prior.palw_first_lead_t12.unwrap().activation_daa + 100;
        let fence = Fence {
            genesis: prior.genesis.hash,
            activation_daa: at,
            prior_params: prior.consensus_params_id(),
            prior_schedule: prior.consensus_schedule_id(),
        };
        let next = load(Some(fence)).unwrap();
        assert_eq!(next.consensus_identity_id(), prior.consensus_identity_id());
        assert_eq!(next.consensus_params_id_at_role_cut(at - 1), fence.prior_params);
        assert_ne!(next.consensus_params_id_at_role_cut(at), fence.prior_params);
        assert_ne!(next.consensus_schedule_id(), fence.prior_schedule);
        assert!(!next.restricted_model_authority_at(at - 1));
        for daa in [at, u64::MAX] {
            assert!(next.restricted_model_authority_at(daa));
            assert!(!next.autonomous_model_governance_at(daa));
            assert!(next.model_rotation_profile_at(daa).is_none());
            assert!(next.public_model_profile_at(daa).is_some());
        }
        for bad in [
            Fence { prior_schedule: next.consensus_schedule_id(), ..fence },
            Fence { prior_params: next.consensus_params_id(), ..fence },
            Fence { genesis: Hash64::default(), ..fence },
            Fence { activation_daa: at - 100, ..fence },
            Fence { activation_daa: u64::MAX, ..fence },
        ] {
            assert!(load(Some(bad)).is_err());
        }
    }
}
