//! Bind custody keys to one already-assigned duty using its existing bond owner.
use super::successor_dealer::common::retain_once;
use std::{fs::OpenOptions, io::{self, Read}, os::unix::fs::{MetadataExt, OpenOptionsExt}};
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::common_keys::{CHANNEL_DOMAINS, CommonDutyKeyBinding, OWNER_DOMAIN, POSSESSION_DOMAIN, TAG, channel_commitment},
};
use libcrux_ml_dsa::ml_dsa_87;
use std::{error::Error, path::Path};

pub fn read_key(path: &Path) -> io::Result<[u8; 32]> {
    let mut file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() != 32 || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "TB1 key must be a private 32-byte regular file"));
    }
    let mut bytes = [0; 32];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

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
    let signer = ml_dsa_87::generate_key_pair(read_key(&custody.join("common-87-keys/common-signing-87.seed"))?);
    let mut channel_keys = Vec::with_capacity(3);
    let mut channels = [Hash64::default(); 3];
    for (dest, purpose) in channels.iter_mut().zip(["EXEC", "PANEL", "ROLE"]) {
        let key = ml_dsa_87::generate_key_pair(read_key(&custody.join(format!("common-87-keys/common-channel-{purpose}-87.seed")))?);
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
    let possession = ml_dsa_87::sign(&signer.signing_key, &body, POSSESSION_DOMAIN, [0; 32]).map_err(|_| "role key signing failed")?;
    let authorization = ml_dsa_87::sign(&owner.signing_key, &body, OWNER_DOMAIN, [0; 32]).map_err(|_| "owner signing failed")?;
    let mut wire = [TAG.as_slice(), &body, possession.as_slice(), authorization.as_slice()].concat();
    for (key, context) in channel_keys.iter().zip(CHANNEL_DOMAINS) {
        let proof = ml_dsa_87::sign(&key.signing_key, &body, context, [0; 32]).map_err(|_| "TB1 channel signing failed")?;
        wire.extend_from_slice(key.verification_key.as_slice());
        wire.extend_from_slice(proof.as_slice());
    }
    CommonDutyKeyBinding::verify_payload(&wire, state, network, daa)?;
    Ok(wire)
}

const COMMON_KEY_FILES: [&str; 4] =
    ["common-signing-87.seed", "common-channel-EXEC-87.seed", "common-channel-PANEL-87.seed", "common-channel-ROLE-87.seed"];

/// Prepare one operator's independent ML-DSA-87 duty and channel keys. The CLI
/// returns only public routing material. Existing keysets are never regenerated.
pub fn prepare_common_role_keys(custody: &Path) -> Result<serde_json::Value, Box<dyn Error>> {
    use std::{
        fs,
        io::{Read, Write},
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
    };
    let directory = custody.join("common-87-keys");
    match fs::symlink_metadata(&directory) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let staging = tempfile::Builder::new().prefix(".tb1-common-87-").tempdir_in(custody)?;
            fs::set_permissions(staging.path(), fs::Permissions::from_mode(0o700))?;
            let mut source = fs::File::open("/dev/urandom")?;
            for name in COMMON_KEY_FILES.into_iter().chain(["storage.key"]) {
                let mut seed = [0; 32];
                source.read_exact(&mut seed)?;
                let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(staging.path().join(name))?;
                file.write_all(&seed)?;
                file.sync_all()?;
            }
            fs::File::open(staging.path())?.sync_all()?;
            if let Err(e) = fs::rename(staging.path(), &directory) {
                if !matches!(e.raw_os_error(), Some(libc::EEXIST) | Some(libc::ENOTEMPTY)) {
                    return Err(e.into());
                }
            }
        }
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    let public = existing_common_role_keys(custody)?;
    fs::File::open(custody)?.sync_all()?;
    Ok(public)
}

/// Export an existing seat's public material without creating or repairing custody.
pub fn existing_common_role_keys(custody: &Path) -> Result<serde_json::Value, Box<dyn Error>> {
    use std::{fs, os::unix::fs::PermissionsExt};
    let directory = custody.join("common-87-keys");
    let meta = fs::symlink_metadata(&directory)?;
    if !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
        return Err("expected private common key directory".into());
    }
    let storage = read_key(&directory.join("storage.key"))?;
    let mut public = Vec::new();
    let mut commitments = Vec::new();
    for name in COMMON_KEY_FILES {
        let seed = read_key(&directory.join(name))?;
        if seed == storage {
            return Err("storage and signing keys must differ".into());
        }
        let key = ml_dsa_87::generate_key_pair(seed);
        let bytes = key.verification_key.as_slice();
        let commitment = channel_commitment(bytes.try_into()?);
        if commitments.contains(&commitment) {
            return Err("common duty keys must be distinct".into());
        }
        public.push(faster_hex::hex_string(bytes));
        commitments.push(commitment);
    }
    Ok(serde_json::json!({"algorithm":"ML-DSA-87", "signingKeyHex":public[0], "endpointKey":commitments[0].to_string(),
        "channels":["EXEC","PANEL","ROLE"].iter().enumerate().map(|(i,p)| serde_json::json!({"purpose":p,
            "publicKeyHex":public[i+1],"commitment":commitments[i+1].to_string()})).collect::<Vec<_>>() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provision_reuses_published_keys_and_refuses_partial_keysets() {
        let custody = tempfile::tempdir().unwrap();
        assert!(existing_common_role_keys(custody.path()).is_err());
        assert!(std::fs::read_dir(custody.path()).unwrap().next().is_none());
        let public = prepare_common_role_keys(custody.path()).unwrap();
        assert_eq!(public, existing_common_role_keys(custody.path()).unwrap());
        assert_eq!(public["signingKeyHex"].as_str().unwrap().len(), 2592 * 2);
        assert_eq!(public, prepare_common_role_keys(custody.path()).unwrap());
        let missing = custody.path().join("common-87-keys/common-channel-ROLE-87.seed");
        std::fs::remove_file(&missing).unwrap();
        assert!(prepare_common_role_keys(custody.path()).is_err());
        assert!(!missing.exists());
    }
}
