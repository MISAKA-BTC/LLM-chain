//! Load the holder identity from signing.seed or the operator's expanded
//! ML-DSA-87 committee key file installed locally as committee-seat.json.
use super::common_keys::read_key;
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87KeyPair, MLDSA87SigningKey, MLDSA87VerificationKey};
use serde::Deserialize;
use std::{
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommitteeSeat<'a> {
    algorithm: &'a str,
    seat_index: usize,
    signing_key_hex: &'a str,
    verification_key_hex: &'a str,
}

pub fn load(root: &Path, roster: &[[u8; 2592]]) -> io::Result<MLDSA87KeyPair> {
    match read_key(&root.join("signing.seed")) {
        Ok(seed) => return Ok(ml_dsa_87::generate_key_pair(seed)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    load_expanded(&root.join("committee-seat.json"), roster)
}

/// Both journaled signer commands take the existing custody directory. The
/// deployed committee keeps its expanded key under a seat-specific filename.
pub fn load_signing_seat(root: &Path, roster: &[[u8; 2592]], slot: usize) -> io::Result<MLDSA87KeyPair> {
    let expected = roster.get(slot).ok_or_else(|| io::Error::other("invalid committee slot"))?;
    let key = match load(root, roster) {
        Err(missing) if missing.kind() == io::ErrorKind::NotFound => {
            let prefix = format!("seat{slot}-");
            let mut candidate = None;
            for entry in std::fs::read_dir(root)? {
                let entry = entry?;
                if entry.file_name().to_str().is_some_and(|s| s.starts_with(&prefix) && s.ends_with(".secret.json")) {
                    if candidate.is_some() {
                        return Err(io::Error::other("multiple expanded keys for committee slot"));
                    }
                    candidate = Some(entry.path());
                }
            }
            load_expanded(&candidate.ok_or(missing)?, roster)?
        }
        result => result?,
    };
    if key.verification_key.as_slice() != expected.as_slice() {
        return Err(io::Error::other("wrong local authority seat"));
    }
    Ok(key)
}

fn load_expanded(path: &Path, roster: &[[u8; 2592]]) -> io::Result<MLDSA87KeyPair> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    let meta = file.metadata()?;
    const MAX_BYTES: u64 = 16384;
    if !meta.is_file() || meta.mode() & 0o077 != 0 || meta.len() > MAX_BYTES {
        return Err(io::Error::other("expected private committee key file"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid ML-DSA-87 committee key");
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid());
    }
    let seat: CommitteeSeat<'_> = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    let expected = roster.get(seat.seat_index).ok_or_else(invalid)?;
    let mut vk = MLDSA87VerificationKey::zero();
    let mut sk = MLDSA87SigningKey::zero();
    if seat.algorithm != "ML-DSA-87"
        || seat.verification_key_hex.len() != 2 * MLDSA87VerificationKey::len()
        || seat.signing_key_hex.len() != 2 * MLDSA87SigningKey::len()
    {
        return Err(invalid());
    }
    faster_hex::hex_decode(seat.verification_key_hex.as_bytes(), vk.as_mut_slice()).map_err(|_| invalid())?;
    if vk.as_ref() != expected {
        return Err(invalid());
    }
    faster_hex::hex_decode(seat.signing_key_hex.as_bytes(), sk.as_mut_slice()).map_err(|_| invalid())?;
    // A key-file consistency check. Its signature never enters a protocol journal.
    let context = b"MISAKA/TB1/holder-local-key-check/v1";
    let signature = ml_dsa_87::sign(&sk, expected, context, [0; 32]).map_err(|_| invalid())?;
    kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify(&vk, expected, context, &signature).map_err(|_| invalid())?;
    Ok(MLDSA87KeyPair { signing_key: sk, verification_key: vk })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn original_seed_path_keeps_precedence_and_its_permission_check() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("signing.seed");
        fs::write(&path, [1; 32]).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(dir.path().join("committee-seat.json"), b"malformed").unwrap();
        let expected = ml_dsa_87::generate_key_pair([1; 32]);
        let roster = [*expected.verification_key.as_ref(); 4];
        assert_eq!(load(dir.path(), &roster).unwrap().verification_key.as_ref(), &roster[0]);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load(dir.path(), &roster).is_err());
    }

    #[test]
    fn funded_committee_with_two_faults_can_load_its_seventh_seat() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("signing.seed");
        fs::write(&path, [7; 32]).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let mut roster = vec![[0; 2592]; 7];
        roster[6] = *ml_dsa_87::generate_key_pair([7; 32]).verification_key.as_ref();
        assert!(load_signing_seat(dir.path(), &roster, 6).is_ok());
        assert!(load_signing_seat(dir.path(), &roster, 7).is_err());
    }

    #[test]
    fn expanded_key_must_match_private_file_and_roster() {
        let dir = tempfile::tempdir().unwrap();
        let key = ml_dsa_87::generate_key_pair([1; 32]);
        let other = ml_dsa_87::generate_key_pair([2; 32]);
        let mut roster = [[0; 2592]; 4];
        roster[1] = *key.verification_key.as_ref();
        let path = dir.path().join("committee-seat.json");
        let write = |sk: &MLDSA87SigningKey| {
            fs::write(
                &path,
                serde_json::to_vec(&serde_json::json!({
                    "algorithm": "ML-DSA-87", "seatIndex": 1,
                    "signingKeyHex": faster_hex::hex_string(sk.as_slice()),
                    "verificationKeyHex": faster_hex::hex_string(key.verification_key.as_slice())
                }))
                .unwrap(),
            )
            .unwrap()
        };
        write(&key.signing_key);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(load(dir.path(), &roster).unwrap().verification_key.as_ref(), &roster[1]);
        assert!(load(dir.path(), &[[0; 2592]; 4]).is_err());
        let named = dir.path().join("seat1-example.secret.json");
        fs::rename(&path, &named).unwrap();
        assert_eq!(load_signing_seat(dir.path(), &roster, 1).unwrap().verification_key.as_ref(), &roster[1]);
        assert!(load_signing_seat(dir.path(), &roster, 0).is_err());
        let second = dir.path().join("seat1-other.secret.json");
        fs::hard_link(&named, &second).unwrap();
        assert!(load_signing_seat(dir.path(), &roster, 1).is_err());
        fs::remove_file(second).unwrap();
        fs::rename(named, &path).unwrap();
        write(&other.signing_key);
        assert!(load(dir.path(), &roster).is_err());
        write(&key.signing_key);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load(dir.path(), &roster).is_err());
    }
}
