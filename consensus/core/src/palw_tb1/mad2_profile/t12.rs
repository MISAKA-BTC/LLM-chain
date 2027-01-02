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
    /// Offline candidate preparation against a root-authenticated selected
    /// state. No committee RPC, heartbeat or fresh ballot. This preflight is
    /// not run as a historical consensus rule on a different branch.
    pub fn for_selected(
        prior: &Params,
        state: &crate::palw_state_v2::PalwChainStateV2,
        selected: crate::palw_gc2::capacity_v1::CapacityAnchorV1,
        activation_daa: u64,
    ) -> Result<Self, String> {
        let fence = Self {
            genesis: prior.genesis.hash,
            activation_daa,
            prior_params: prior.consensus_params_id(),
            prior_schedule: prior.consensus_schedule_id(),
        };
        let point = state.last_point().ok_or("missing selected state")?;
        if !fence.valid(prior)
            || point.daa_score >= activation_daa
            || (point.block, point.daa_score, point.blue_score) != (selected.block, selected.daa_score, selected.blue_score)
            || state.state_root() != selected.palw_state
        {
            return Err("wrong selected point, root, predecessor or T12 activation".into());
        }
        state.check_gc2_configured_state(prior).map_err(|e| e.to_string())?;
        state.check_moe3_funding_policy(prior).map_err(|e| e.to_string())?;
        let authority = state.mad2_admission_authority().ok_or("first MAD2 registration has not been selected")?;
        let profile = state.model_governance_profile_at(prior, point.daa_score).ok_or("missing selected generation")?;
        if state.mad2_first_boundary().map_err(|e| e.to_string())? != prior.palw_mad2_first
            || authority.policy != profile.policy_id
            || state.mad2_generation_opening(authority.block).is_none_or(|keys| keys.is_empty())
        {
            return Err("missing original MAD2 authority history".into());
        }
        let mut next = prior.clone();
        next.palw_t12_model_authority = Some(fence);
        next.validate_palw_v2().map_err(|e| e.to_string())?;
        if prior.consensus_identity_id() != next.consensus_identity_id()
            || prior.consensus_params_id_at_role_cut(point.daa_score) != next.consensus_params_id_at_role_cut(point.daa_score)
        {
            return Err("T12 authority fence changed selected history".into());
        }
        Ok(fence)
    }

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

    fn complete_roster(observed: &[Hash64], selected: impl Iterator<Item = Hash64>) -> bool {
        use std::collections::BTreeSet;
        let unique = observed.iter().copied().collect::<BTreeSet<_>>();
        !unique.is_empty() && unique.len() == observed.len() && unique == selected.collect::<BTreeSet<_>>()
    }

    #[test]
    fn autonomous_t12_requires_the_entire_authorized_roster_once() {
        let (a, b) = (Hash64::from_u64_word(1), Hash64::from_u64_word(2));
        let authorized = || [a, b].into_iter();
        assert!(complete_roster(&[b, a], authorized()));
        assert!(!complete_roster(&[a], authorized()));
        assert!(!complete_roster(&[a, b, a], authorized()));
        assert!(!complete_roster(&[a, b], [a].into_iter()));
        assert!(!complete_roster(&[], std::iter::empty()));
    }

    #[test]
    #[ignore = "requires the authenticated four-node pre-cut capture"]
    fn autonomous_t12_selected_preflight() {
        use crate::{
            palw_gc2::capacity_v1::CapacityAnchorV1,
            palw_mode_v2::PalwConsensusMode,
            palw_native_resource_v1::retain_native_carriage_decode_v1,
            palw_state_v2::{PalwStateCarriageV2, PalwStateV2Error},
        };
        let root = std::path::PathBuf::from(std::env::var_os("T12_AUTHORITY_CAPTURE").unwrap());
        let load = |name: &str| std::fs::read(root.join(name)).unwrap();
        let prior = palw_t12_shipped_params().override_params(serde_json::from_slice(&load("prior.json")).unwrap()).unwrap();
        let selected: CapacityAnchorV1 = serde_json::from_slice(&load("anchor.json")).unwrap();
        let at = std::env::var("T12_AUTHORITY_DAA").unwrap().parse::<u64>().unwrap();
        let models: Vec<Hash64> = serde_json::from_slice(&load("models.json")).unwrap();
        use sha2::{Digest as _, Sha256};
        let receipt: serde_json::Value = serde_json::from_slice(&load("receipt.json")).unwrap();
        assert_eq!(receipt["profileSha256"], format!("{:x}", Sha256::digest(load("prior.json"))));
        assert_eq!(receipt["carriages"].as_array().unwrap().len(), 4);
        assert_eq!(receipt["parent"]["block"], selected.block.to_string());
        assert_eq!(receipt["parent"]["daa"], selected.daa_score);
        assert_eq!(receipt["parent"]["blue"], selected.blue_score);
        let PalwConsensusMode::ConsensusV2(bundle) = &prior.palw_consensus_mode else { panic!("expected native T12") };
        let mut candidate = None;
        for i in 0..4 {
            let raw = load(&format!("car{i}.bin"));
            let record = &receipt["carriages"][i];
            assert_eq!(record, &receipt["carriages"][0]);
            assert_eq!(record["bytes"], raw.len());
            assert_eq!(record["sha256"], format!("{:x}", Sha256::digest(&raw)));
            assert_eq!(record["parent"], selected.block.to_string());
            assert_eq!(record["root"], selected.palw_state.to_string());
            let car =
                retain_native_carriage_decode_v1(selected.block, &raw, || borsh::from_slice::<PalwStateCarriageV2>(&raw)).unwrap();
            drop(raw);
            let state = car
                .try_restore_checked_v1(
                    selected.block,
                    &bundle.state,
                    Some(selected.palw_state),
                    prior.palw_uncertified_weightless.is_some_and(|f| f.is_active(selected.daa_score)),
                    prior.palw_canonical_work_daa(),
                    |s| s.check_gc2_configured_state(&prior).map_err(|e| PalwStateV2Error::CarriageInconsistent(e.to_string())),
                )
                .unwrap();
            assert!(Fence::for_selected(&prior, &state, selected, selected.daa_score).is_err());
            let fence = Fence::for_selected(&prior, &state, selected, at).unwrap();
            assert_eq!(*candidate.get_or_insert(fence), fence);
            let mut overrides: OverrideParams = serde_json::from_slice(&load("prior.json")).unwrap();
            overrides.palw_t12_model_authority = Some(fence);
            let next = palw_t12_shipped_params().override_params(overrides).unwrap();
            let end = state.model_governance_profile_at(&prior, selected.daa_score).unwrap().service_until_exclusive;
            let authorized = state.classes_iter().filter_map(|(model, _)| {
                state.model_mining_authorized_at_cut(*model, selected.daa_score, prior.palw_current_protocol_cut()).then_some(*model)
            });
            assert!(complete_roster(&models, authorized), "RPC and committed parent disagree on authorized models");
            state.check_gc2_configured_state(&next).unwrap();
            state.check_moe3_funding_policy(&next).unwrap();
            for model in &models {
                let authorized = |daa| state.model_mining_authorized_at_cut(*model, daa, next.palw_current_protocol_cut());
                assert!(authorized(selected.daa_score) && authorized(at) && authorized(at.max(end)));
                assert!(state.moe3_market(*model).is_some());
            }
            assert_eq!(state.state_root(), selected.palw_state);
        }
        println!("unsigned T12 model authority candidate {}", serde_json::to_string(&candidate.unwrap()).unwrap());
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
