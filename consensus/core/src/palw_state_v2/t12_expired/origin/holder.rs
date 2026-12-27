//! Expected public v3 grant fields. This is not a native assignment, a
//! signature, a payment policy, or evidence of an accepted registration.
use super::super::{EnrollmentFence, profile};
use super::{CommonDutyKeyBinding, Hash64, Params, authority, invalid, io};
use crate::{
    mldsa87_primitives::mldsa87_key_id,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{PalwConsensusObjectV2, palw_operator_id_v2},
    palw_tb1::common_role::CommonRoleSeat,
};

pub struct HolderScope {
    pub assignment: Hash64,
    pub authority: Hash64,
    pub profile: Hash64,
    pub seat: u8,
    pub service_from: u64,
    pub service_until: u64,
    pub evidence_until: u64,
    pub exposure: u64,
    network: Hash64,
    slot: CommonRoleSeat,
    commitment: Hash64,
}

impl HolderScope {
    pub fn matches_worker(&self, key: &[u8; 2592], channels: [Hash64; 3]) -> bool {
        let binding = CommonDutyKeyBinding {
            network: self.network,
            assignment: self.assignment,
            operator: self.slot.operator,
            bond: self.slot.bond,
            seat: self.seat,
            signing_key: *key,
            channels,
        };
        binding.successor_key_commitment() == self.commitment
    }
}

impl EnrollmentFence {
    /// Only the four original owners are in this exceptional mandate. Other
    /// operators can still prepare ordinary successor mandates separately.
    pub fn holder_scope(
        &self,
        params: &Params,
        owner: Hash64,
        worker: Option<(&[u8; 2592], [Hash64; 3])>,
    ) -> io::Result<Option<HolderScope>> {
        if !profile(params) || params.palw_t12_enrollment.as_ref().is_none_or(|p| p.id() != self.id()) {
            return Err(invalid());
        }
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err(invalid()) };
        let draft = &self.terms().draft;
        let policy = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?.id();
        let terms = &draft.terms.terms;
        let mut result = None;
        for (i, slot) in draft.terms.seats.iter().copied().enumerate() {
            let mut registered = bundle.genesis_objects.iter().filter_map(|obj| match obj {
                PalwConsensusObjectV2::BondRegistered { bond, operator_pubkey, pubkey, .. } if *bond == slot.bond => {
                    Some((operator_pubkey, pubkey))
                }
                _ => None,
            });
            let (operator_key, key) = registered.next().ok_or_else(invalid)?;
            if registered.next().is_some() || palw_operator_id_v2(operator_key) != slot.operator {
                return Err(invalid());
            }
            let scope = HolderScope {
                assignment: self.id(),
                authority: authority(self.id(), policy),
                profile: policy,
                seat: i as u8,
                service_from: terms.service_from_daa,
                service_until: terms.service_until_exclusive,
                evidence_until: terms.evidence_until_exclusive,
                exposure: terms.exposure_sompi,
                network: palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash)),
                slot,
                commitment: draft.keys[i],
            };
            if mldsa87_key_id(key) == owner {
                if result.replace(scope).is_some() {
                    return Err(invalid());
                }
            } else if worker.is_some_and(|(pk, channels)| scope.matches_worker(pk, channels)) {
                // The submitted worker is pinned to a different owner. Do not
                // misclassify the mandate as an unrelated future operator.
                return Err(invalid());
            }
        }
        Ok(result)
    }
}
