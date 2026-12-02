//! Local signing after an independent review and current selected-ledger confirmation.
use super::{holder_key, read_key, successor_exchange::retain_once};
use kaspa_consensus_core::{
    Hash64,
    config::params::palw_t12_shipped_params,
    palw_tb1::rebootstrap::{DOMAIN, HOLDER_CONTEXT, RecoveryRequest, verify_holder_proofs},
};
use libcrux_ml_dsa::{ml_dsa_65, ml_dsa_87};
use std::{error::Error, path::Path};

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
        retain_once(root, "testnet12-rebootstrap-authorization-generation-1", body)?;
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
