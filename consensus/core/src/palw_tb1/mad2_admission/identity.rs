//! RFC-0007 W15. Keep tag 61 and its bounded scanner. The reserved
//! discriminator is never a UTXO, buyer, fee payer or class owner.
use super::AdmissionProposal;
use crate::{
    Hash64,
    palw_state_v2::{PalwBondKeyV2, PalwConsensusObjectV2 as Object},
};
use sha3::{Digest, Sha3_512};

const TAG: &[u8; 8] = b"MAD2ID01";
pub const CONTEXT: &[u8] = b"MISAKA/MAD2/TIR/identity/v1";
const KEY: usize = 2592;
const SIG: usize = 4627;

pub fn discriminator() -> PalwBondKeyV2 {
    PalwBondKeyV2(crate::tx::TransactionOutpoint::new(Default::default(), u32::MAX))
}

pub fn commitment(proposal: &AdmissionProposal) -> Hash64 {
    // The reference itself includes the signature. All other fields,
    // including the unique ID, generation, policy and deadline, are signed.
    let mut terms = *proposal;
    terms.registration_ref = Hash64::default();
    let mut hash = Sha3_512::new().chain_update(b"MISAKA/MAD2/TIR/terms/v1");
    borsh::to_writer(&mut hash, &terms).expect("fixed proposal");
    Hash64::from_bytes(hash.finalize().into())
}

pub fn message(network: Hash64, terms: Hash64, key: &[u8], object: &Object) -> Option<Hash64> {
    let Object::ClassRegisteredTirV1 {
        class_id,
        share_permille,
        admission,
        activation_daa,
        artifact_root,
        slash_value_per_pwu,
        initial_target,
        pwu_rule,
    } = object
    else {
        return None;
    };
    if admission.registrant_bond != discriminator()
        || *share_permille != 0
        || key.len() != KEY
        || key.iter().all(|b| *b == 0)
        || terms == Hash64::default()
    {
        return None;
    }
    let registration = crate::palw_tir_class_v1::palw_tir_class_registration_message_v1(
        network,
        *class_id,
        *share_permille,
        *activation_daa,
        &admission.registrant_bond,
        *artifact_root,
        *slash_value_per_pwu,
        *initial_target,
        pwu_rule,
        &admission.canonical,
        &admission.class,
    );
    Some(Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(CONTEXT)
            .chain_update(network.as_bytes())
            .chain_update(terms.as_bytes())
            .chain_update(key)
            .chain_update(registration.as_bytes())
            .finalize()
            .into(),
    ))
}

pub fn encode(terms: Hash64, key: &[u8], signature: &[u8]) -> Option<Vec<u8>> {
    if key.len() != KEY
        || signature.len() != SIG
        || terms == Hash64::default()
        || key.iter().all(|b| *b == 0)
        || signature.iter().all(|b| *b == 0)
    {
        return None;
    }
    Some([TAG.as_slice(), terms.as_byte_slice(), key, signature].concat())
}

pub fn decode(object: &Object) -> Option<(Hash64, &[u8], &[u8])> {
    let Object::ClassRegisteredTirV1 { admission, share_permille: 0, .. } = object else { return None };
    if admission.registrant_bond != discriminator() {
        return None;
    }
    let bytes = admission.signature.strip_prefix(TAG)?;
    if bytes.len() != 64 + KEY + SIG {
        return None;
    }
    let terms = Hash64::from_bytes(bytes[..64].try_into().ok()?);
    let (key, signature) = bytes[64..].split_at(KEY);
    if terms == Hash64::default() || key.iter().all(|b| *b == 0) || signature.iter().all(|b| *b == 0) {
        return None;
    }
    Some((terms, key, signature))
}

pub fn matches(proposal: &AdmissionProposal, object: &Object) -> bool {
    proposal.proposal_id != Hash64::default()
        && proposal.generation != 0
        && proposal.deadline_exclusive != 0
        && decode(object).is_some_and(|(terms, _, _)| terms == commitment(proposal))
}
