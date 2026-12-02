//! Local signing after an independent review and current selected-ledger confirmation.
use super::{holder_key, read_key, successor_exchange::retain_once};
use kaspa_consensus_core::{
    Hash64,
    config::params::palw_t12_shipped_params,
    palw_tb1::rebootstrap::{DOMAIN, HOLDER_CONTEXT, RecoveryRequest, verify_holder_proofs},
};
use libcrux_ml_dsa::{ml_dsa_65, ml_dsa_87};
use std::{error::Error, path::Path};

const ORIGINAL_AUTHORITY_JOURNAL: &str = "testnet12-rebootstrap-authorization-generation-1";

pub async fn sign_common_recovery(
    port: u16,
    root: &Path,
    packet: &[u8],
    approved_assignment: Hash64,
    slot: usize,
) -> Result<Vec<u8>, Box<dyn Error>> {
    use kaspa_consensus_core::palw_tb1::{
        bootstrap::Tb1BootstrapPlan,
        common_rebootstrap::{BODY_LEN, CommonRecovery, DOMAIN, MAX_PREVIEW_BYTES, authorized_ruleset},
    };
    if packet.len() > MAX_PREVIEW_BYTES {
        return Err("oversize common recovery preview".into());
    }
    let (body, tail) = packet.split_first_chunk::<BODY_LEN>().ok_or("missing common recovery body")?;
    let (manifest, _) = tail.split_first_chunk::<10520>().ok_or("missing original manifest")?;
    let original: Tb1BootstrapPlan = borsh::from_slice(manifest)?;
    let approval: CommonRecovery = borsh::from_slice(body)?;
    let params = palw_t12_shipped_params();
    if approved_assignment != approval.assignment()
        || Some(approval.ruleset) != authorized_ruleset(&params)
        || approval.genesis != params.genesis.hash
        || approval.predecessor != original.id()
        || approval.predecessor != kaspa_consensus_core::config::params::Params::palw_t12_public_tb1_plan_id_v1()
        || approval.generation != 1
    {
        return Err("proposal differs from approved assignment or original testnet-12 generation".into());
    }
    let expected_key = original.holder_keys.get(slot).ok_or("invalid original authority seat")?;
    super::recovery_review::confirm_common(port, packet, approved_assignment, &params, approval.ruleset).await?;
    let key = holder_key::load(root, &original.holder_keys)?;
    if key.verification_key.as_slice() != expected_key.as_slice() {
        return Err("wrong local authority seat".into());
    }
    // A v1 authorization occupies exactly this same persistent generation slot.
    retain_once(root, ORIGINAL_AUTHORITY_JOURNAL, body)?;
    let sig = ml_dsa_87::sign(&key.signing_key, body, DOMAIN, [0; 32]).map_err(|_| "common recovery signing failed")?;
    ml_dsa_87::verify(&key.verification_key, body, DOMAIN, &sig).map_err(|_| "common recovery verification failed")?;
    Ok(sig.as_slice().to_vec())
}

pub async fn sign_testnet_recovery(
    port: u16,
    root: &Path,
    request: &[u8],
    approved_digest: Hash64,
    slot: usize,
    old_seat: bool,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let (tip, request) = request.split_first_chunk::<64>().ok_or("missing reviewed tip")?;
    let (RecoveryRequest { body, statement, plan, original, roster }, proofs) =
        RecoveryRequest::open(request, palw_t12_shipped_params().consensus_params_id())?;
    let holder = roster.get(slot).ok_or("invalid seat")?;
    if statement.review_digest()? != approved_digest {
        return Err("request differs from independently approved digest".into());
    }
    super::recovery_review::confirm(port, Hash64::from_bytes(*tip), &statement, &plan, &roster).await?;
    if old_seat {
        verify_holder_proofs(&roster, proofs.try_into().map_err(|_| "expected all four successor holder proofs")?, body)?;
        let key = holder_key::load(root, &original.holder_keys)?;
        if key.verification_key.as_slice() != original.holder_keys[slot].as_slice() {
            return Err("local key differs from the requested original seat".into());
        }
        retain_once(root, ORIGINAL_AUTHORITY_JOURNAL, body)?;
        let sig = ml_dsa_87::sign(&key.signing_key, body, DOMAIN, [0; 32]).map_err(|_| "authorization signing failed")?;
        ml_dsa_87::verify(&key.verification_key, body, DOMAIN, &sig).map_err(|_| "authorization verification failed")?;
        Ok(sig.as_slice().to_vec())
    } else {
        if !proofs.is_empty() {
            return Err("unexpected trailing holder request bytes".into());
        }
        let key = ml_dsa_65::generate_key_pair(read_key(&root.join("successor-signing.seed"))?);
        if key.verification_key.as_slice() != holder.key.as_slice() {
            return Err("local key differs from the successor lease".into());
        }
        let mut message = body.to_vec();
        message.push(slot as u8);
        retain_once(root, "testnet12-successor-possession-generation-1", &message)?;
        let sig = ml_dsa_65::sign(&key.signing_key, &message, HOLDER_CONTEXT, [0; 32]).map_err(|_| "holder signing failed")?;
        ml_dsa_65::verify(&key.verification_key, &message, HOLDER_CONTEXT, &sig).map_err(|_| "holder proof verification failed")?;
        Ok(sig.as_slice().to_vec())
    }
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
