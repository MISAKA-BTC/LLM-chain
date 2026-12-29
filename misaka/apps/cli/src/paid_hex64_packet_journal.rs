//! Exact paid protocol packets, including randomized inner and outer
//! liability signatures and funded transaction bytes. Bare intent is a stop.
use super::Funding;
use kaspa_consensus_core::Hash64;
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

type Error = Box<dyn std::error::Error>;
const MAX_PACKET: usize = 16 << 20;
fn invalid(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn digest(value: &impl Serialize) -> Result<Hash64, Error> {
    let raw = serde_json::to_vec(value)?;
    let mut hash = blake2b_simd::State::new();
    hash.update(b"MISAKA/fast-protocol-packet-journal/v1");
    hash.update(&(raw.len() as u64).to_le_bytes());
    hash.update(&raw);
    Ok(Hash64::from_bytes(*hash.finalize().as_array()))
}
fn read(path: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        value => value?,
    };
    if !file.metadata()?.is_file() || file.metadata()?.len() > limit as u64 {
        return Err(invalid("invalid bounded protocol packet journal"));
    }
    let mut raw = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut raw)?;
    if raw.len() > limit {
        return Err(invalid("protocol packet journal exceeds its original bound"));
    }
    Ok(Some(raw))
}
fn retain(root: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let path = root.join(name);
    if let Some(old) = read(&path, bytes.len())? {
        return if old == bytes { Ok(()) } else { Err(invalid("protocol journal bytes changed")) };
    }
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    match file.persist_noclobber(&path) {
        Ok(_) => File::open(root)?.sync_all(),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
            if read(&path, bytes.len())?.as_deref() == Some(bytes) {
                Ok(())
            } else {
                Err(invalid("conflicting protocol journal writer"))
            }
        }
        Err(e) => Err(e.error),
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    version: u16,
    scope: Hash64,
    request: Hash64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Signed {
    version: u16,
    scope: Hash64,
    request: Hash64,
    packet: serde_json::Value,
    checksum: Hash64,
}

pub(super) fn funding_pin(fee: &Funding) -> Result<serde_json::Value, Error> {
    let key = libcrux_ml_dsa::ml_dsa_87::generate_key_pair(super::seed(&fee.payer_seed)?);
    Ok(serde_json::json!({"outpoint":fee.point,"output":fee.output,"acceptingDaa":fee.accepting_daa,
        "feeCap":fee.fee_cap,"payer":kaspa_hashes::blake2b_512_address_payload(key.verification_key.as_slice())}))
}

/// The stable scope excludes the result/claim: changed numerical output or a
/// changed fork for one registered role cannot obtain another signing lock.
#[cfg(test)]
fn once(
    root: &Path,
    scope: &serde_json::Value,
    request: &serde_json::Value,
    build: impl FnOnce() -> Result<serde_json::Value, Error>,
) -> Result<serde_json::Value, Error> {
    once_checked(|| Ok(()), root, scope, request, build)
}

pub(super) fn once_checked<G>(
    permit: impl FnOnce() -> io::Result<G>,
    root: &Path,
    scope: &serde_json::Value,
    request: &serde_json::Value,
    build: impl FnOnce() -> Result<serde_json::Value, Error>,
) -> Result<serde_json::Value, Error> {
    let scope = digest(scope)?;
    let request = digest(request)?;
    let stem = format!("fast-protocol-packet-{scope}");
    let lease = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join(format!("{stem}.lease")))?;
    if !lease.metadata()?.is_file() {
        return Err(invalid("protocol packet lease is not regular").into());
    }
    misaka_palw_remote::monetary_material::try_exclusive_lease(&lease)?;
    let intent_path = root.join(format!("{stem}.intent"));
    let result_path = root.join(format!("{stem}.signed"));
    let intent = read(&intent_path, 1024)?;
    let result = read(&result_path, MAX_PACKET)?;
    if let Some(raw) = intent {
        let prior: Intent = serde_json::from_slice(&raw)?;
        if prior.version != 1 || prior.scope != scope || prior.request != request {
            return Err(invalid("SigningStateUncertain: protocol role changed its original job, clock, funds or liability").into());
        }
        let raw = result.ok_or_else(|| invalid("SigningStateUncertain: protocol intent exists without exact signed packet"))?;
        let signed: Signed = serde_json::from_slice(&raw)?;
        if signed.version != 1 || signed.scope != scope || signed.request != request || digest(&signed.packet)? != signed.checksum {
            return Err(invalid("SigningStateUncertain: protocol signed packet is corrupt").into());
        }
        return Ok(signed.packet);
    }
    if result.is_some() {
        return Err(invalid("SigningStateUncertain: protocol signed packet lost its intent").into());
    }
    // A stop cannot leave an unsigned intent. A previously completed
    // result is still available to reconcile, subject to a new send permit.
    let _permit = permit()?;
    retain(root, &format!("{stem}.intent"), &serde_json::to_vec(&Intent { version: 1, scope, request })?)?;
    let packet = build()?;
    let signed = Signed { version: 1, scope, request, checksum: digest(&packet)?, packet };
    let raw = serde_json::to_vec(&signed)?;
    if raw.len() > MAX_PACKET {
        return Err(invalid("signed protocol packet exceeds its finite journal limit").into());
    }
    retain(root, &format!("{stem}.signed"), &raw)?;
    Ok(signed.packet)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn issuer_stop_preserves_unsigned_packet_and_only_allows_reconciliation_of_a_saved_one() {
        let root = tempfile::tempdir().unwrap();
        let id = serde_json::json!(1);
        let packet = serde_json::json!({"transactions":[2]});
        let stopped = || Err::<(), _>(invalid("stopped"));
        assert!(once_checked(stopped, root.path(), &id, &id, || panic!("signed during hold")).is_err());
        let saved = once_checked(|| Ok(()), root.path(), &id, &id, || Ok(packet.clone())).unwrap();
        assert_eq!(saved, packet);
        assert_eq!(once_checked(stopped, root.path(), &id, &id, || panic!("signed twice")).unwrap(), saved);
    }

    #[test]
    fn final_recovery_preserves_first_review_and_rejects_another_approval() {
        let root = tempfile::tempdir().unwrap();
        let scope = serde_json::json!({"registration":1,"slot":2,"role":"public-final"});
        let request = |approval| serde_json::json!({"approval":approval,"marker":7,"fees":[1,2,3]});
        let packet = serde_json::json!({"parent":22,"transactions":[1,2,3]});
        once(root.path(), &scope, &request(5), || Ok(packet.clone())).unwrap();
        assert_eq!(once(root.path(), &scope, &request(5), || panic!("no new signature")).unwrap(), packet);
        assert!(once(root.path(), &scope, &request(6), || panic!("new approval cannot replace the old request")).is_err());
    }

    #[test]
    fn award_restart_before_outbox_reuses_review_and_rejects_other_work_or_funds() {
        let root = tempfile::tempdir().unwrap();
        let scope = serde_json::json!({"network":1,"registration":2,"slot":3,"role":"moe3-award"});
        let request = serde_json::json!({"claim":4,"reservation":5,"work":6,"close":7,"certificate":8,
            "expectedProducerPeer":"peer","reference":"r","disclosure":"job","fees":[9,10,11]});
        let signed = serde_json::json!({"review":{"source":12,"parent":13},"transactions":["a","b","c"]});
        once(root.path(), &scope, &request, || Ok(signed.clone())).unwrap();
        assert_eq!(once(root.path(), &scope, &request, || panic!("duplicate award signature")).unwrap(),signed);
        for field in ["claim","reservation","work","close","certificate","expectedProducerPeer","reference","disclosure","fees"] {
            let mut changed=request.clone();
            changed[field]=serde_json::Value::Null;
            assert!(once(root.path(), &scope, &changed, || panic!("changed authority")).is_err());
        }
    }

    #[test]
    fn ordinary_original_restart_before_outbox_save_keeps_each_slot_independent() {
        let root = tempfile::tempdir().unwrap();
        let scope = |slot: u64| serde_json::json!({"network":1,"registration":2,"slot":slot,"role":"original"});
        let request = |fee: u64| serde_json::json!({"cycle":null,"claim":9,"certificate":11,"fees":[fee,6,7]});
        let packet = serde_json::json!({"claim":9,"transactions":["signed-owner","signed-consent","signed-fee"]});
        once(root.path(), &scope(1), &request(5), || Ok(packet.clone())).unwrap();
        let other = serde_json::json!({"claim":10,"transactions":["other"]});
        once(root.path(), &scope(2), &serde_json::json!({"cycle":null,"claim":10,"fees":[8,9,10]}), || Ok(other)).unwrap();
        assert_eq!(once(root.path(), &scope(1), &request(5), || panic!("must not sign twice")).unwrap(), packet);
        assert!(once(root.path(), &scope(1), &request(8), || panic!("must not replace the payer")).is_err());
    }
    #[test]
    fn random_inner_outer_and_funded_bytes_are_replayed_without_signing() {
        let root = tempfile::tempdir().unwrap();
        let scope = serde_json::json!({"registration":1,"slot":2,"role":"original"});
        let request = serde_json::json!({"claim":3,"cycle":4,"fees":[5,6,7],"liability":8});
        let first =
            once(root.path(), &scope, &request, || Ok(serde_json::json!({"signed":["old-random","new-random"],"transactions":[9]})))
                .unwrap();
        let again = once(root.path(), &scope, &request, || panic!("completed packet must never invoke old or new signers")).unwrap();
        assert_eq!(first, again);
        assert!(once(root.path(), &scope, &serde_json::json!({"claim":99}), || panic!("changed result cannot sign")).is_err());
    }
    #[test]
    fn interrupted_protocol_signature_stops_even_when_numerical_replay_matches() {
        let root = tempfile::tempdir().unwrap();
        let scope = serde_json::json!({"role":"panel"});
        let request = serde_json::json!({"duty":4});
        assert!(once(root.path(), &scope, &request, || Err(invalid("simulated crash after old liability signature").into())).is_err());
        assert!(
            once(root.path(), &scope, &request, || panic!("bare intent cannot authorize a new wrapper signature"))
                .unwrap_err()
                .to_string()
                .contains("SigningStateUncertain")
        );
    }
}
