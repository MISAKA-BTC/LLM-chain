//! Signed HF disclosure for a BFT opening. The execution descriptor is
//! data inside MAD2, never an independently admissible lifecycle operation.
use super::AdmissionProposal;
pub use crate::palw_public_model_source_v1::PalwPublicModelSourceV1 as Source;
pub use crate::palw_public_model_source_v1::valid_hf_pin as valid_source;
use crate::{
    Hash64,
    palw_state_v2::{PalwBondKeyV2, PalwConsensusObjectV2 as Object},
};
use sha3::{Digest, Sha3_512};

// MAD2HF01 is the explicit no-fee disclosure. MAD2HF02 adds a fixed-width
// recipient proof. No optional suffix is admitted under the old discriminator.
const PAID_TAG: &[u8; 8] = b"MAD2HF02";
pub const DEVELOPER_CONTEXT: &[u8] = b"MISAKA/MAD2/HF/developer/v1";
pub const STATEMENT_PATH: &str = ".llmarket/developer.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct Grant {
    pub recipient: Hash64,
    /// Statement at STATEMENT_PATH in the same immutable HF revision.
    pub evidence: Hash64,
}

impl Grant {
    pub fn valid(self) -> bool {
        self.recipient != Hash64::default() && self.evidence != Hash64::default()
    }

    pub fn bind(self, base: Hash64) -> Hash64 {
        let hash = Sha3_512::new().chain_update(DEVELOPER_CONTEXT)
            .chain_update(base.as_byte_slice()).chain_update(self.recipient.as_byte_slice())
            .chain_update(STATEMENT_PATH.as_bytes()).chain_update(self.evidence.as_byte_slice());
        Hash64::from_bytes(hash.finalize().into())
    }

    pub fn message(self, network: Hash64, bound_terms: Hash64) -> Hash64 {
        Hash64::from_bytes(Sha3_512::new().chain_update(DEVELOPER_CONTEXT)
            .chain_update(network.as_byte_slice()).chain_update(bound_terms.as_byte_slice()).chain_update(self.recipient.as_byte_slice()).chain_update(self.evidence.as_byte_slice()).finalize().into())
    }
}

pub struct Consent<'a> {
    pub grant: Grant,
    pub key: &'a [u8],
    pub signature: &'a [u8],
}

impl<'a> Consent<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        if bytes.len() != 64 + KEY + SIG { return None; }
        let (digest, rest) = bytes.split_at(64);
        let (key, signature) = rest.split_at(KEY);
        let grant = Grant {
            recipient: kaspa_hashes::blake2b_512_address_payload(key),
            evidence: Hash64::from_bytes(digest.try_into().ok()?),
        };
        if !grant.valid() || key.iter().all(|b| *b == 0) || signature.iter().all(|b| *b == 0) { return None; }
        Some(Self { grant, key, signature })
    }

    pub fn encode(&self, source: &Source, terms: Hash64, key: &[u8], signature: &[u8]) -> Option<Vec<u8>> {
        let base = encode(source, terms, key, signature)?;
        Some([PAID_TAG.as_slice(), &base[TAG.len()..], self.grant.evidence.as_byte_slice(), self.key, self.signature].concat())
    }
}

const TAG: &[u8; 8] = b"MAD2HF01";
pub const CONTEXT: &[u8] = b"MISAKA/MAD2/HF/identity/v1";
const KEY: usize = 2592;
const SIG: usize = 4627;

pub fn discriminator() -> PalwBondKeyV2 {
    PalwBondKeyV2(crate::tx::TransactionOutpoint::new(Default::default(), u32::MAX))
}

pub fn commitment(proposal: &AdmissionProposal, source: &Source) -> Hash64 {
    // The reference itself includes the signature. All other fields,
    // including the unique ID, generation, policy and deadline, are signed.
    let mut terms = *proposal;
    terms.registration_ref = Hash64::default();
    let mut hash = Sha3_512::new().chain_update(b"MISAKA/MAD2/HF/terms/v1");
    borsh::to_writer(&mut hash, source).expect("bounded HF source");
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

pub fn encode(source: &Source, terms: Hash64, key: &[u8], signature: &[u8]) -> Option<Vec<u8>> {
    if !valid_source(source)
        || key.len() != KEY
        || signature.len() != SIG
        || terms == Hash64::default()
        || key.iter().all(|b| *b == 0)
        || signature.iter().all(|b| *b == 0)
    {
        return None;
    }
    Some([TAG.as_slice(), terms.as_byte_slice(), key, signature, &borsh::to_vec(source).ok()?].concat())
}

pub fn decode(object: &Object) -> Option<(Hash64, &[u8], &[u8], Source)> {
    let (terms, key, signature, pin, _) = disclosure(object)?;
    Some((terms, key, signature, pin))
}

pub fn disclosure(object: &Object) -> Option<(Hash64, &[u8], &[u8], Source, Option<Consent<'_>>)> {
    let Object::ClassRegisteredTirV1 { admission, share_permille: 0, .. } = object else { return None };
    if admission.registrant_bond != discriminator() {
        return None;
    }
    let (bytes, consent) = if let Some(raw) = admission.signature.strip_prefix(PAID_TAG) {
        let (base, proof) = raw.split_at(raw.len().checked_sub(64 + KEY + SIG)?);
        (base, Some(Consent::parse(proof)?))
    } else {
        (admission.signature.strip_prefix(TAG)?, None)
    };
    if !(64 + KEY + SIG + 1..=64 + KEY + SIG + 320).contains(&bytes.len()) {
        return None;
    }
    let terms = Hash64::from_bytes(bytes[..64].try_into().ok()?);
    let (key, tail) = bytes[64..].split_at(KEY);
    let (signature, raw) = tail.split_at(SIG);
    let source: Source = borsh::from_slice(raw).ok()?;
    if !valid_source(&source) {
        return None;
    }
    if terms == Hash64::default() || key.iter().all(|b| *b == 0) || signature.iter().all(|b| *b == 0) {
        return None;
    }
    Some((terms, key, signature, source, consent))
}

pub fn matches(proposal: &AdmissionProposal, object: &Object) -> bool {
    proposal.proposal_id != Hash64::default()
        && proposal.generation != 0
        && proposal.deadline_exclusive != 0
        && disclosure(object).is_some_and(|(terms, _, _, source, consent)| {
            let base = commitment(proposal, &source);
            terms == consent.map_or(base, |proof| proof.grant.bind(base))
        })
}
