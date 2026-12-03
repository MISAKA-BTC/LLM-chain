//! A selected operator delegates only the VSS duty identified by the frozen assignment.
use crate::{
    Hash64,
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2},
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87;
use sha3::{Digest, Sha3_512};

pub const TAG: &[u8; 8] = b"TB1KEY02";
pub const OWNER_DOMAIN: &[u8] = b"MISAKA/TB1/common-role/owner-binding/v2";
pub const POSSESSION_DOMAIN: &[u8] = b"MISAKA/TB1/common-role/operational-key-possession/v2";
pub const CHANNEL_DOMAINS: [&[u8]; 3] =
    [b"MISAKA/TB1/common-role/exec-channel/v2", b"MISAKA/TB1/common-role/panel-channel/v2", b"MISAKA/TB1/common-role/role-channel/v2"];
pub const CHANNEL_ROW: usize = 2592 + 4627;
pub const BODY_LEN: usize = 64 * 3 + 68 + 1 + 2592 + 3 * 64;

pub const PAYLOAD_LEN: usize = TAG.len() + BODY_LEN + 2 * 4627 + 3 * CHANNEL_ROW;

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct CommonDutyKeyBinding {
    pub network: Hash64,
    pub assignment: Hash64,
    pub operator: Hash64,
    pub bond: PalwBondKeyV2,
    pub seat: u8,
    pub signing_key: [u8; 2592],
    /// Commitments to the EXEC, PANEL and ROLE communication keys, in that order.
    pub channels: [Hash64; 3],
}

#[derive(Clone)]
pub struct VerifiedCommonDutyKeys(CommonDutyKeyBinding);

impl VerifiedCommonDutyKeys {
    pub(crate) fn binding(&self) -> &CommonDutyKeyBinding {
        &self.0
    }
}

pub fn channel_commitment(key: &[u8; 2592]) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/TB1/common-role/channel-key/v2").chain_update(key).finalize().into())
}

impl CommonDutyKeyBinding {
    /// Commit before the assignment opens. The assignment itself is bound by the
    /// outer authorization, so pre-generating these public keys is non-circular.
    pub fn successor_key_commitment(&self) -> Hash64 {
        let seat = borsh::to_vec(&(self.network, self.seat, self.operator, self.bond))
            .expect("fixed successor seat");
        let mut hash = Sha3_512::new().chain_update(b"MISAKA/TB1/successor-duty-keys/v1")
            .chain_update(seat).chain_update(self.signing_key);
        for channel in &self.channels { hash.update(channel.as_byte_slice()); }
        Hash64::from_bytes(hash.finalize().into())
    }

    /// Recheck the actual selected seat at inclusion and inside the fold.
    pub fn check_selection(&self, state: &PalwChainStateV2, network: Hash64, daa: u64) -> Result<(), &'static str> {
        let duty =
            state.tb1_common_service_duty(self.assignment).map_err(|_| "invalid common duty state")?.ok_or("missing selected duty")?;
        if let Some(committed) = state.tb1_initial_successor_keys(self.assignment).map_err(|_| "invalid recovered key commitments")? {
            if committed.get(usize::from(self.seat)) != Some(&self.successor_key_commitment()) {
                return Err("successor key material differs from the authorized recovery");
            }
        }
        if network != self.network
            || daa >= duty.service_until_exclusive
            || duty.seats.get(usize::from(self.seat)) != Some(&(self.operator, self.bond))
            || self.signing_key == [0; 2592]
            || self.channels.contains(&Hash64::default())
            || self.channels[0] == self.channels[1]
            || self.channels[0] == self.channels[2]
            || self.channels[1] == self.channels[2]
            || self.channels.contains(&channel_commitment(&self.signing_key))
        {
            return Err("invalid TB1 duty identity, keys or window");
        }
        for seat in 0..4 {
            if let Some(other) = state.tb1_common_duty_keys(self.assignment, seat).map_err(|_| "invalid selected key state")? {
                if seat == self.seat
                    || other.signing_key == self.signing_key
                    || other.channels.contains(&channel_commitment(&self.signing_key))
                    || self.channels.contains(&channel_commitment(&other.signing_key))
                    || self.channels.iter().any(|channel| other.channels.contains(channel))
                {
                    return Err("duplicate TB1 seat binding or key reuse");
                }
            }
        }
        Ok(())
    }

    fn verify_key_signatures(
        &self,
        body: &[u8; BODY_LEN],
        owner_key: &[u8],
        owner_sig: &[u8],
        possession: &[u8; 4627],
    ) -> Result<(), &'static str> {
        let owner = ml_dsa_87::MLDSA87VerificationKey::new(owner_key.try_into().map_err(|_| "invalid owner key")?);
        if !super::signatures::verify(&owner, owner_sig, body, OWNER_DOMAIN) {
            return Err("invalid TB1 operator authorization");
        }
        self.verify_operational_possession(body, possession)
    }

    fn verify_operational_possession(&self, body: &[u8; BODY_LEN], possession: &[u8; 4627]) -> Result<(), &'static str> {
        ml_dsa_87::portable::verify(
            &ml_dsa_87::MLDSA87VerificationKey::new(self.signing_key),
            body,
            POSSESSION_DOMAIN,
            &ml_dsa_87::MLDSA87Signature::new(*possession),
        )
        .map_err(|_| "invalid TB1 operational key possession")
    }

    fn verify_channels(&self, body: &[u8; BODY_LEN], rows: &[u8]) -> Result<(), &'static str> {
        if rows.len() != CHANNEL_ROW * 3 {
            return Err("invalid TB1 channel proof length");
        }
        for (purpose, row) in rows.chunks_exact(CHANNEL_ROW).enumerate() {
            let (key, proof) = row.split_first_chunk::<2592>().ok_or("invalid TB1 channel key length")?;
            if channel_commitment(key) != self.channels[purpose] {
                return Err("TB1 channel differs from owner binding");
            }
            let signature = ml_dsa_87::MLDSA87Signature::new(proof.try_into().map_err(|_| "invalid TB1 channel proof length")?);
            ml_dsa_87::portable::verify(&ml_dsa_87::MLDSA87VerificationKey::new(*key), body, CHANNEL_DOMAINS[purpose], &signature)
                .map_err(|_| "invalid TB1 channel possession")?;
        }
        Ok(())
    }

    /// Authenticate all four operational keys before the Bond owner signs this exact body.
    pub fn verify_possessions(
        body: &[u8; BODY_LEN], possession: &[u8; 4627], channels: &[u8],
    ) -> Result<Self, &'static str> {
        let binding: Self = borsh::from_slice(body).map_err(|_| "invalid TB1 duty key fields")?;
        binding.verify_operational_possession(body, possession)?;
        binding.verify_channels(body, channels)?;
        Ok(binding)
    }

    /// Open a public channel from a previously accepted binding. The holder
    /// checks it against the selected epoch, including the channel commitment.
    pub fn open_selected_channel(payload: &[u8], assignment: Hash64, seat: u8, purpose: super::rebootstrap::RecoveryPurpose,
        expected: Hash64) -> Option<[u8; 2592]> {
        let (body, rest) = payload.strip_prefix(TAG)?.split_first_chunk::<BODY_LEN>()?;
        let binding: Self = borsh::from_slice(body).ok()?;
        let index = purpose.ordinal() as usize;
        if binding.assignment != assignment || binding.seat != seat || binding.channels[index] != expected
            || rest.len() != 4627 + 4627 + 3 * CHANNEL_ROW {
            return None;
        }
        let start = 4627 + 4627 + index * CHANNEL_ROW;
        let key: [u8; 2592] = rest.get(start..start + 2592)?.try_into().ok()?;
        (channel_commitment(&key) == expected).then_some(key)
    }

    pub fn verify_payload(
        payload: &[u8],
        state: &PalwChainStateV2,
        network: Hash64,
        daa: u64,
    ) -> Result<VerifiedCommonDutyKeys, &'static str> {
        let (body, rest) = payload.strip_prefix(TAG).and_then(|p| p.split_first_chunk::<BODY_LEN>()).ok_or("short TB1 key binding")?;
        let (possession, rest) = rest.split_first_chunk::<4627>().ok_or("short TB1 key possession")?;
        let (owner_sig, channels) = rest.split_first_chunk::<4627>().ok_or("invalid TB1 owner signature length")?;
        if channels.len() != 3 * CHANNEL_ROW {
            return Err("invalid TB1 channel proofs length");
        }
        let binding: Self = borsh::from_slice(body).map_err(|_| "invalid TB1 duty key fields")?;
        binding.check_selection(state, network, daa)?;
        let bond = state.bond(&binding.bond).ok_or("missing selected common bond")?;
        if bond.operator_id != binding.operator {
            return Err("TB1 operator differs from selected bond");
        }
        binding.verify_key_signatures(body, &bond.pubkey, owner_sig, possession)?;
        binding.verify_channels(body, channels)?;
        Ok(VerifiedCommonDutyKeys(binding))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::TransactionOutpoint;
    #[test]
    fn owner_and_operational_signatures_cover_assignment_and_all_purposes() {
        let id = Hash64::from_u64_word;
        let owner = ml_dsa_87::generate_key_pair([1; 32]);
        let operational = ml_dsa_87::generate_key_pair([2; 32]);
        let binding = CommonDutyKeyBinding {
            network: id(1),
            assignment: id(2),
            operator: id(3),
            seat: 1,
            bond: PalwBondKeyV2(TransactionOutpoint::new(id(4), 0)),
            signing_key: operational.verification_key.as_slice().try_into().unwrap(),
            channels: [id(5), id(6), id(7)],
        };
        let body: [u8; BODY_LEN] = borsh::to_vec(&binding).unwrap().try_into().unwrap();
        let authorization = ml_dsa_87::sign(&owner.signing_key, &body, OWNER_DOMAIN, [0; 32]).unwrap();
        let possession = ml_dsa_87::sign(&operational.signing_key, &body, POSSESSION_DOMAIN, [0; 32]).unwrap();
        let validate = |body: &[u8; BODY_LEN], sig: &[u8]| {
            binding.verify_key_signatures(body, owner.verification_key.as_slice(), sig, possession.as_slice().try_into().unwrap())
        };
        assert!(validate(&body, authorization.as_slice()).is_ok());
        for offset in [0, 64, 128, 192, 260, 261, BODY_LEN - 192, BODY_LEN - 128, BODY_LEN - 64] {
            let mut changed = body;
            changed[offset] ^= 1;
            let owner_only = ml_dsa_87::sign(&owner.signing_key, &changed, OWNER_DOMAIN, [0; 32]).unwrap();
            assert!(validate(&changed, authorization.as_slice()).is_err());
            assert!(validate(&changed, owner_only.as_slice()).is_err());
        }
        let keys = [11, 12, 13].map(|s| ml_dsa_87::generate_key_pair([s; 32]));
        let binding = CommonDutyKeyBinding {
            channels: keys.each_ref().map(|kp| channel_commitment(kp.verification_key.as_slice().try_into().unwrap())),
            ..binding
        };
        let body: [u8; BODY_LEN] = borsh::to_vec(&binding).unwrap().try_into().unwrap();
        let mut rows = Vec::new();
        for (key, context) in keys.iter().zip(CHANNEL_DOMAINS) {
            rows.extend(key.verification_key.as_slice());
            rows.extend(ml_dsa_87::sign(&key.signing_key, &body, context, [0; 32]).unwrap().as_slice());
        }
        assert!(binding.verify_channels(&body, &rows).is_ok());
        let operational_proof = ml_dsa_87::sign(&operational.signing_key, &body, POSSESSION_DOMAIN, [0; 32]).unwrap();
        let operational_proof = operational_proof.as_slice().try_into().unwrap();
        assert_eq!(CommonDutyKeyBinding::verify_possessions(&body, operational_proof, &rows).unwrap(), binding);
        assert!(CommonDutyKeyBinding::verify_possessions(&body, operational_proof, &rows[..rows.len() - 1]).is_err());
        assert!(CommonDutyKeyBinding::verify_possessions(&body, &[0; 4627], &rows).is_err());
        let mut payload = [TAG.as_slice(), body.as_slice(), &[0; 4627 + 4627], rows.as_slice()].concat();
        assert_eq!(payload.len(), PAYLOAD_LEN);
        for purpose in super::super::rebootstrap::RecoveryPurpose::ORDERED {
            let index = purpose.ordinal() as usize;
            let open = |payload: &[u8], assignment, seat, digest| CommonDutyKeyBinding::open_selected_channel(
                payload, assignment, seat, purpose, digest);
            let digest = binding.channels[index];
            assert_eq!(open(&payload, binding.assignment, binding.seat, digest).unwrap().as_slice(),
                keys[index].verification_key.as_slice());
            assert!(open(&payload, id(100), binding.seat, digest).is_none());
            assert!(open(&payload, binding.assignment, 2, digest).is_none());
            assert!(open(&payload, binding.assignment, binding.seat, binding.channels[(index + 1) % 3]).is_none());
            assert!(open(&payload[..payload.len() - 1], binding.assignment, binding.seat, digest).is_none());
            let start = TAG.len() + BODY_LEN + 4627 + 4627 + index * CHANNEL_ROW;
            payload[start] ^= 1;
            assert!(open(&payload, binding.assignment, binding.seat, digest).is_none());
            payload[start] ^= 1;
        }
        rows.rotate_left(CHANNEL_ROW);
        assert!(binding.verify_channels(&body, &rows).is_err());
        rows.rotate_right(CHANNEL_ROW);
        rows[2592] ^= 1;
        assert!(binding.verify_channels(&body, &rows).is_err());
    }
}
