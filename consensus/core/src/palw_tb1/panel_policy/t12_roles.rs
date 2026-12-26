//! Dedicated T12 replay keys. No committee seat identifier is a signing identity.
use super::{Tb1PanelPolicy, actor_id, invalid};
use crate::{Hash, Hash64, config::params::Params, palw_tb1::common_role::handover::generation::Rules};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use sha3::{Digest, Sha3_512};
use std::io;

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, borsh::BorshSerialize)]
#[serde(deny_unknown_fields)]
pub struct Fence {
    pub genesis: Hash64,
    pub activation_daa: u64,
    pub prior_params: Hash,
    pub prior_schedule: Hash,
    pub policy: Hash64,
}

pub(crate) fn policy_id() -> Hash64 {
    "3f689f468648426cd875acad617513fd4afdcaf5b9d1a906846bfdd7bcd5737ac24e82dc644e25887c0e77cda5e953a33d49e8f4a56d196c58dc510d49178bfc"
        .parse()
        .expect("fixed T12 G14 policy")
}

pub(super) fn policy() -> io::Result<Tb1PanelPolicy> {
    // The first public key signs material assignments. The other three
    // participate in the ordinary producer-excluding, one-seat G14 draw.
    const KEYS: &[u8; 2592 * 4] = include_bytes!("testnet12-g14-v2.keys");
    let keys: &[[u8; 2592]] = KEYS.as_chunks::<2592>().0;
    if keys.iter().any(|key| *key == [0; 2592]) {
        return Err(invalid("missing T12 G14 verification key"));
    }
    let mut candidates = [1, 2, 3].map(|i| (actor_id(&MLDSA87VerificationKey::new(keys[i])), 1));
    candidates.sort_by_key(|row| row.0);
    let policy = Tb1PanelPolicy { candidates, seats: 1, material_provider: keys[0], max_originals: 16 };
    if !policy.valid_winner_profile() || policy.id() != policy_id() {
        return Err(invalid("T12 G14 keys differ from the adopted policy"));
    }
    Ok(policy)
}

impl Fence {
    pub(crate) fn id(&self) -> Hash64 {
        let bytes = borsh::to_vec(self).expect("fixed T12 G14 role fence");
        Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/T12/G14/verified-roles/v2").chain_update(bytes).finalize().into())
    }

    pub(crate) fn valid(&self, prior: &Params) -> bool {
        let at = self.activation_daa;
        prior.is_palw_testnet12_genesis()
            && !prior.is_paid_devnet()
            && prior.palw_t12_g14_roles.is_none()
            && self.genesis == prior.genesis.hash
            && at != u64::MAX
            && prior.palw_tb1_generation.is_some_and(|rules| rules.activation_daa < at)
            && Rules::public_edge_active_at(prior, at)
            && prior.palw_tb1_panel_policy_at(at) == Some(Params::palw_t12_winner_panel_policy_id())
            && self.policy == policy_id()
            && policy().is_ok()
            && !prior.fence_schedule_v1().contains(&at)
            && !prior.palw_annual_catalog_activations_v1().contains(&at)
            && self.prior_params == prior.consensus_params_id()
            && self.prior_schedule == prior.consensus_schedule_id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::params::{OverrideParams, Params, palw_t12_shipped_params};
    use crate::palw_tb1::panel_policy::{public_panel_policy, public_panel_policy_by_id};

    #[test]
    fn rc5_preimage_and_new_g14_identities_are_pinned_at_exec() {
        let mut profile: OverrideParams = serde_json::from_slice(include_bytes!("../common_rebootstrap/g1/rc3.json")).unwrap();
        let mut edge: Rules = serde_json::from_slice(include_bytes!("../common_rebootstrap/g1/edge316.json")).unwrap();
        edge.activation_daa = 36_205;
        profile.palw_tb1_generation = Some(edge);
        let base = palw_t12_shipped_params();
        let prior = base.clone().override_params(profile.clone()).unwrap();
        assert_eq!(prior.consensus_params_id().to_string(), "87cba8afb61a28886787f18ab1f4a7a2e83e49ec32498a869a1587477936a2c8");
        let at = 40_000; // Regression only, never an activation setting.
        let stage = Fence {
            genesis: prior.genesis.hash,
            prior_params: prior.consensus_params_id(),
            prior_schedule: prior.consensus_schedule_id(),
            activation_daa: at,
            policy: policy_id(),
        };
        assert!(stage.valid(&prior));
        for wrong in [
            Fence { activation_daa: edge.activation_daa, ..stage },
            Fence { activation_daa: u64::MAX, ..stage },
            Fence { genesis: Hash64::default(), ..stage },
            Fence { prior_params: Hash::default(), ..stage },
            Fence { prior_schedule: Hash::default(), ..stage },
            Fence { policy: Params::palw_t12_winner_panel_policy_id(), ..stage },
        ] {
            assert!(!wrong.valid(&prior));
        }
        profile.palw_t12_g14_roles = Some(stage);
        let next = base.clone().override_params(profile.clone()).unwrap();
        assert_eq!(prior.consensus_identity_id(), next.consensus_identity_id());
        assert_ne!(prior.consensus_schedule_id(), next.consensus_schedule_id());
        assert_ne!(prior.consensus_params_id(), next.consensus_params_id());
        assert!(next.fence_schedule_v1().contains(&at));
        for daa in [0, 36_204, 36_205, at - 1] {
            assert_eq!(next.consensus_params_id_at_role_cut(daa), prior.consensus_params_id_at_role_cut(daa));
        }
        assert_eq!(next.consensus_params_id_at_role_cut(at), next.consensus_params_id());
        assert!(Rules::public_edge_active_at(&next, at));
        let old = public_panel_policy(&next, at - 1).unwrap();
        let new = public_panel_policy(&next, at).unwrap();
        assert_eq!(old.id(), Params::palw_t12_winner_panel_policy_id());
        assert_eq!(new.id(), stage.policy);
        assert!(new.valid_winner_profile());
        assert_eq!(new.seats, old.seats);
        assert_eq!(new.max_originals, old.max_originals);
        assert_ne!(new.material_provider, old.material_provider);
        assert!(new.candidates.iter().all(|(key, weight)| *weight == 1 && old.candidates.iter().all(|(k, _)| k != key)));
        assert!(public_panel_policy_by_id(&prior, new.id()).is_err());
        assert_eq!(public_panel_policy_by_id(&next, old.id()).unwrap().id(), old.id());
        profile.palw_t12_g14_roles = Some(Fence { activation_daa: at + 1, ..stage });
        assert!(next.override_params(profile).is_err());
    }
}
