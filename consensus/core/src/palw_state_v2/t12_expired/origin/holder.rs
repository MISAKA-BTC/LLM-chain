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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_state_v2::t12_expired::{
        selected,
        tests::{params, public_rows, signed_test_material},
    };
    use crate::palw_tb1::common_keys::BODY_LEN;

    #[test]
    fn pinned_scope_recognizes_original_bond_owner_and_only_the_new_keys() {
        let prior = params();
        let state = public_rows();
        let incident = selected(&prior, &state).unwrap().unwrap();
        let (draft, _, packets) = signed_test_material(&incident);
        let id = draft.id().unwrap();
        let params = EnrollmentFence::candidate(&prior, &state, draft.fence, id, &borsh::to_vec(&draft).unwrap()).unwrap();
        let fence = params.palw_t12_enrollment.as_ref().unwrap();
        assert!(fence.holder_scope(&prior, Hash64::default(), None).is_err());
        assert!(fence.holder_scope(&params, Hash64::default(), None).unwrap().is_none());
        for (i, packet) in packets.iter().enumerate() {
            let row: CommonDutyKeyBinding = borsh::from_slice(&packet[..BODY_LEN]).unwrap();
            let owner = mldsa87_key_id(&state.bond(&row.bond).unwrap().pubkey);
            let keys = Some((&row.signing_key, row.channels));
            assert!(fence.holder_scope(&params, Hash64::default(), keys).is_err());
            let scope = fence.holder_scope(&params, owner, keys).unwrap().unwrap();
            assert_eq!(scope.seat as usize, i);
            assert_eq!(scope.assignment, id);
            assert_eq!((scope.service_from, scope.service_until, scope.evidence_until), (40016, 40316, 40460));
            assert!(scope.matches_worker(&row.signing_key, row.channels));
            let mut channels = row.channels;
            channels.swap(0, 1);
            assert!(!scope.matches_worker(&row.signing_key, channels));
            let other: CommonDutyKeyBinding = borsh::from_slice(&packets[(i + 1) % 4][..BODY_LEN]).unwrap();
            assert!(!scope.matches_worker(&other.signing_key, other.channels));
        }
    }
}
