//! Bind custody keys to one already-assigned duty using its existing bond owner.
use super::{read_key, successor_exchange::retain_once};
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::common_keys::{CHANNEL_DOMAINS, CommonDutyKeyBinding, OWNER_DOMAIN, POSSESSION_DOMAIN, TAG, channel_commitment},
};
use libcrux_ml_dsa::{ml_dsa_65, ml_dsa_87};
use std::{error::Error, path::Path};

pub fn sign_common_role_keys(
    params: &Params,
    state: &PalwChainStateV2,
    assignment: Hash64,
    seat: u8,
    owner_seed: &Path,
    custody: &Path,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let daa = state.last_point().ok_or("missing selected state")?.daa_score;
    if !params.palw_tb1_common_roles_active_at(daa) {
        return Err("common ROLE duties are inactive".into());
    }
    let duty = state.tb1_common_service_duty(assignment)?.ok_or("missing selected duty")?;
    let &(operator, bond) = duty.seats.get(usize::from(seat)).ok_or("invalid duty seat")?;
    let owner = ml_dsa_87::generate_key_pair(read_key(owner_seed)?);
    let registered = state.bond(&bond).ok_or("missing duty bond")?;
    if registered.operator_id != operator || registered.pubkey.as_slice() != owner.verification_key.as_slice() {
        return Err("key differs from selected duty owner".into());
    }
    let signer = ml_dsa_65::generate_key_pair(read_key(&custody.join("successor-signing.seed"))?);
    let mut channel_keys = Vec::with_capacity(3);
    let mut channels = [Hash64::default(); 3];
    for (dest, purpose) in channels.iter_mut().zip(["EXEC", "PANEL", "ROLE"]) {
        let key = ml_dsa_65::generate_key_pair(read_key(&custody.join(format!("channel-{purpose}.seed")))?);
        *dest = channel_commitment(key.verification_key.as_slice().try_into()?);
        channel_keys.push(key);
    }
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let binding = CommonDutyKeyBinding {
        network,
        assignment,
        seat,
        operator,
        bond,
        channels,
        signing_key: signer.verification_key.as_slice().try_into()?,
    };
    binding.check_selection(state, network, daa)?;
    let body = borsh::to_vec(&binding)?;
    retain_once(custody, &format!("common-role-keys-{assignment}-{seat}"), &body)?;
    let possession = ml_dsa_65::sign(&signer.signing_key, &body, POSSESSION_DOMAIN, [0; 32]).map_err(|_| "role key signing failed")?;
    let authorization = ml_dsa_87::sign(&owner.signing_key, &body, OWNER_DOMAIN, [0; 32]).map_err(|_| "owner signing failed")?;
    let mut wire = [TAG.as_slice(), &body, possession.as_slice(), authorization.as_slice()].concat();
    for (key, context) in channel_keys.iter().zip(CHANNEL_DOMAINS) {
        let proof = ml_dsa_65::sign(&key.signing_key, &body, context, [0; 32]).map_err(|_| "TB1 channel signing failed")?;
        wire.extend_from_slice(key.verification_key.as_slice());
        wire.extend_from_slice(proof.as_slice());
    }
    CommonDutyKeyBinding::verify_payload(&wire, state, network, daa)?;
    Ok(wire)
}
