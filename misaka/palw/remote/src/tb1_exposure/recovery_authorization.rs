//! Local signing after an independent review and current selected-ledger confirmation.
use super::{holder_key, successor_dealer::common::retain_once};
use kaspa_consensus_core::{
    Hash64,
    config::params::{Params, palw_t12_shipped_params},
};
use libcrux_ml_dsa::ml_dsa_87;
use std::{error::Error, path::Path};

const ORIGINAL_AUTHORITY_JOURNAL: &str = "testnet12-rebootstrap-authorization-generation-1";

pub async fn sign_common_recovery(
    port: u16,
    root: &Path,
    packet: &[u8],
    approved_assignment: Hash64,
    slot: usize,
) -> Result<Vec<u8>, Box<dyn Error>> {
    sign_common_recovery_for(&palw_t12_shipped_params(), port, root, packet, approved_assignment, slot, None).await
}

async fn sign_common_recovery_for(
    params: &Params, port: u16, root: &Path, packet: &[u8], approved_assignment: Hash64, slot: usize,
    inventory: Option<(&Path, &str)>,
) -> Result<Vec<u8>, Box<dyn Error>> {
    use kaspa_consensus_core::palw_tb1::{
        bootstrap::Tb1BootstrapPlan,
        common_rebootstrap::{BODY_LEN, CommonRecovery, MAX_PREVIEW_BYTES, authorized_ruleset, review_body, approval_id},
    };
    if packet.len() > MAX_PREVIEW_BYTES {
        return Err("oversize common recovery preview".into());
    }
    let (domain, size) = review_body(packet, params)?;
    if domain != kaspa_consensus_core::palw_tb1::common_rebootstrap::KEY_BOUND_DOMAIN {
        return Err("initial authorization requires the successor public key commitments".into());
    }
    let (body, manifest) = packet.split_at(size);
    let original: Tb1BootstrapPlan = borsh::from_slice(manifest)?;
    let approval: CommonRecovery = borsh::from_slice(&body[..BODY_LEN])?;
    if approved_assignment != approval_id(domain, body)
        || Some(approval.ruleset) != authorized_ruleset(params)
        || approval.genesis != params.genesis.hash
        || approval.predecessor != original.id()
        || Some(approval.predecessor) != params.palw_tb1_bootstrap_plan_at(approval.valid_from_daa)
        || approval.generation != 1
    {
        return Err("proposal differs from approved assignment or original public TB1 generation".into());
    }
    if slot >= original.holder_keys.len() {
        return Err("invalid original authority seat".into());
    }
    let payout_script = crate::bundle::funding_spk_of_pubkey_v1(&original.holder_keys[slot]);
    let fleet = match inventory {
        Some((path, revision)) => {
            let (tip, candidate, checked) = super::recovery_review::readiness::inspect(params, path, packet, approved_assignment, revision).await?;
            Some((tip, candidate, revision, checked))
        }
        None if params.uses_genesis_contract() => return Err("live recovery readiness inventory required".into()),
        None => None,
    };
    super::recovery_review::confirm_common(port, packet, approved_assignment, params, approval.ruleset,
        &payout_script, approval.valid_from_daa, fleet).await?;
    let key = holder_key::load_signing_seat(root, &original.holder_keys, slot)?;
    // A v1 authorization occupies exactly this same persistent generation slot.
    use super::{signed_original, minimal_review_vote::optional_file};
    let name = if params.net == kaspa_consensus_core::config::params::t13::NETWORK && params.uses_genesis_contract() {
        format!("testnet-13-{}-rebootstrap-generation-1", params.genesis.hash)
    } else if params.net.network_type() == kaspa_consensus_core::network::NetworkType::Mainnet {
        format!("mainnet-{}-rebootstrap-generation-1", params.genesis.hash)
    } else {
        ORIGINAL_AUTHORITY_JOURNAL.to_owned()
    };
    let slot_name = format!("{name}.signed");
    let prior = optional_file(&root.join(&name), body.len())?;
    let sig = match optional_file(&root.join(&slot_name), 4627)? {
        Some(bytes) => {
            if prior.as_deref() != Some(body) { return Err("common recovery reservation differs or is missing".into()); }
            ml_dsa_87::MLDSA87Signature::new(bytes.try_into().map_err(|_|"invalid common recovery signature extent")?)
        }
        None => {
            signed_original::prepare(root, &name, body, prior.is_some())?;
            retain_once(root, &name, body)?;
            signed_original::begin(root, &name, body)?;
            let sig = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key, body, domain, [0; 32]).map_err(|_| "common recovery signing failed")?;
            retain_once(root, &slot_name, sig.as_slice())?;
            sig
        }
    };
    kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify(&key.verification_key, body, domain, &sig).map_err(|_| "common recovery verification failed")?;
    signed_original::pin(root, &name, body, sig.as_slice())?;
    Ok(sig.as_slice().to_vec())
}

/// Write only a verified detached vote, keeping any previously published file intact.
pub async fn sign_common_recovery_file(
    port: u16, custody: &Path, packet: &Path, approved_assignment: Hash64, seat: usize, output: &Path,
) -> Result<(), Box<dyn Error>> {
    sign_common_recovery_file_for(&palw_t12_shipped_params(), port, custody, packet, approved_assignment, seat, output).await
}

pub async fn sign_common_recovery_file_for(
    params: &Params, port: u16, custody: &Path, packet: &Path, approved_assignment: Hash64, seat: usize, output: &Path,
) -> Result<(), Box<dyn Error>> {
    sign_common_recovery_file_reviewed(params, port, custody, packet, approved_assignment, seat, output, None).await
}

pub async fn sign_common_recovery_file_reviewed(
    params: &Params, port: u16, custody: &Path, packet: &Path, approved_assignment: Hash64, seat: usize, output: &Path,
    inventory: Option<(&Path, &str)>,
) -> Result<(), Box<dyn Error>> {
    use std::{fs::File, io::{Read, Write}};
    let limit = kaspa_consensus_core::palw_tb1::common_rebootstrap::MAX_PREVIEW_BYTES;
    let mut request = Vec::new();
    File::open(packet)?.take(limit as u64 + 1).read_to_end(&mut request)?;
    if request.len() > limit {
        return Err("oversize recovery signing packet".into());
    }
    let directory = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    match output.symlink_metadata() {
        Ok(_) => return Err("detached signature output already exists".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    let mut pending = tempfile::NamedTempFile::new_in(directory)?;
    let signature = sign_common_recovery_for(params, port, custody, &request, approved_assignment, seat, inventory).await?;
    pending.write_all(&signature)?;
    pending.as_file().sync_all()?;
    pending.persist_noclobber(output)?;
    File::open(directory)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_original_authorization_reservation_survives_version_switch_and_retry() {
        let v1 = vec![1; 376];
        let v2 = vec![2; kaspa_consensus_core::palw_tb1::common_rebootstrap::BODY_LEN];
        for (first, other) in [(&v1, &v2), (&v2, &v1)] {
            let custody = tempfile::tempdir().unwrap();
            retain_once(custody.path(), ORIGINAL_AUTHORITY_JOURNAL, first).unwrap();
            retain_once(custody.path(), ORIGINAL_AUTHORITY_JOURNAL, first).unwrap();
            assert!(retain_once(custody.path(), ORIGINAL_AUTHORITY_JOURNAL, other).is_err());
            assert_eq!(std::fs::read(custody.path().join(ORIGINAL_AUTHORITY_JOURNAL)).unwrap().as_slice(), first.as_slice());
        }
    }
}
