//! Isolated AUTH_RECOVER V1 experiment, exclusively SLH-DSA-SHAKE-256s.
//! This local frame is not LMCAUTH1 or a consensus opcode. The selected
//! parent supplies the prior consent, the active successor and both decision
//! IDs. A successful check alone grants neither spending nor fee authority.
use super::{AccountPolicy, KEY_PAIR_BYTES};
use crate::{SignaturePolicy, verify};
use fips205::slh_dsa_shake_256s as slh;
use kaspa_hashes::{Hash64, blake2b_512_keyed};

const SLH_KEY: &[u8] = b"MISAKA/isolated/owner/slh-key/v1";
/// Shared identity of an SLH-only successor. This is not a signing domain.
pub(super) fn slh_commitment(key: &[u8]) -> Hash64 {
    blake2b_512_keyed(SLH_KEY, key)
}

const LABEL: &[u8] = b"AUTH_RECOVER/V1";
pub const CONSENT: &[u8] = b"MISAKA/isolated/owner/allow-slh-recovery/v1";
pub const AUTHORIZE: &[u8] = b"MISAKA/isolated/owner/auth-recover/v1";
pub const POSSESSION: &[u8] = b"MISAKA/isolated/owner/successor-slh-possession/v1";
pub const PAYLOAD_BYTES: usize = LABEL.len() + 64 + 16 + KEY_PAIR_BYTES + slh::PK_LEN + 2 * slh::SIG_LEN;

/// Reconstruct from one authenticated state. Require the plan's approved
/// SLH successor to be ACTIVE and the failed ML scheme to remain frozen.
/// The caller checks the governance decisions and original eligibility.
#[derive(Clone, Copy, Debug)]
pub struct Context {
    pub network: Hash64,
    pub genesis: Hash64,
    pub plan: Hash64,
    pub freeze_decision: Hash64,
    pub activation_decision: Hash64,
    pub successor_policy: Hash64,
    pub crypto_generation: u64,
    pub activation_daa: u64,
    pub account: AccountPolicy,
    /// Read the independently recorded pre-failure owner consent. Never
    /// populate this from an incoming request or a newly computed digest.
    pub pre_enrolled: Option<Hash64>,
    /// Owner recovery nonce, independent of the fee payer and spend nonce.
    pub next_nonce: u64,
}

/// Pending effect for atomic application with the fee and nonce. Keep the
/// original AND requirement intact. The new SLH key is not an ML/SLH pair
/// and its commitment must never overwrite a legacy AccountPolicy row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Transition {
    pub prior: AccountPolicy,
    pub generation: u64,
    pub next_nonce: u64,
    pub new_slh_commitment: Hash64,
    pub successor_policy: Hash64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidFrame,
    InvalidContext,
    MissingConsent,
    Inactive,
    Expired,
    WrongOwner,
    WrongNonce,
    GenerationOverflow,
    InvalidKeys,
    InvalidAuthorization,
    InvalidPossession,
}

/// Lookup hint only. The subject may differ from the fee payer.
pub fn claimed_owner(payload: &[u8]) -> Option<Hash64> {
    if payload.len() != PAYLOAD_BYTES {
        return None;
    }
    let (owner, _) = payload.strip_prefix(LABEL)?.split_first_chunk::<64>()?;
    Some(Hash64::from_bytes(*owner))
}

impl Transition {
    pub fn matches_new_slh(&self, key: &[u8]) -> bool {
        key.len() == slh::PK_LEN && slh_commitment(key) == self.new_slh_commitment
    }
}

pub fn encode(
    owner: Hash64,
    nonce: u64,
    expires_daa: u64,
    old_keys: &[u8],
    new_slh: &[u8],
    authorization: &[u8],
    possession: &[u8],
) -> Result<Vec<u8>, Error> {
    if old_keys.len() != KEY_PAIR_BYTES
        || new_slh.len() != slh::PK_LEN
        || authorization.len() != slh::SIG_LEN
        || possession.len() != slh::SIG_LEN
    {
        return Err(Error::InvalidFrame);
    }
    let mut frame = Vec::with_capacity(PAYLOAD_BYTES);
    frame.extend_from_slice(LABEL);
    frame.extend_from_slice(owner.as_byte_slice());
    frame.extend_from_slice(&nonce.to_be_bytes());
    frame.extend_from_slice(&expires_daa.to_be_bytes());
    for field in [old_keys, new_slh, authorization, possession] {
        frame.extend_from_slice(field);
    }
    Ok(frame)
}

impl Context {
    /// Owner consent binds the enrolled policy, including its generation
    /// and AND flag, to this network, plan and one specific destination.
    /// The later emergency decisions and replacement key do not yet exist.
    pub fn consent_id(&self) -> Result<Hash64, Error> {
        let mut body = Vec::with_capacity(4 * 64);
        for field in [self.network, self.genesis, self.plan, self.successor_policy] {
            if field == Hash64::default() {
                return Err(Error::InvalidContext);
            }
            body.extend_from_slice(field.as_byte_slice());
        }
        Ok(self.account.operation_message(blake2b_512_keyed(CONSENT, &body)))
    }

    /// Only for enrollment while the current dual policy is healthy. The
    /// caller must enforce enrollment timing before persisting the returned ID.
    pub fn verify_consent(&self, old_keys: &[u8], signatures: &[u8]) -> Result<Hash64, Error> {
        let id = self.consent_id()?;
        if !self.account.matches_keys(old_keys) {
            return Err(Error::InvalidKeys);
        }
        if !verify(SignaturePolicy::Both, old_keys, signatures, id.as_byte_slice(), CONSENT) {
            return Err(Error::InvalidAuthorization);
        }
        Ok(id)
    }

    pub fn digest(&self, accepting_daa: u64, expires_daa: u64, old_keys: &[u8], new_slh: &[u8]) -> Result<Hash64, Error> {
        self.prepare(accepting_daa, expires_daa, old_keys, new_slh).map(|(digest, _)| digest)
    }

    fn prepare(&self, daa: u64, expires: u64, old_keys: &[u8], new_slh: &[u8]) -> Result<(Hash64, Transition), Error> {
        let consent = self.consent_id()?;
        if self.pre_enrolled != Some(consent) {
            return Err(Error::MissingConsent);
        }
        if [self.freeze_decision, self.activation_decision].contains(&Hash64::default())
            || self.freeze_decision == self.activation_decision
            || self.activation_daa == u64::MAX
        {
            return Err(Error::InvalidContext);
        }
        if daa < self.activation_daa {
            return Err(Error::Inactive);
        }
        if daa > expires {
            return Err(Error::Expired);
        }
        if !self.account.matches_keys(old_keys) || new_slh.len() != slh::PK_LEN {
            return Err(Error::InvalidKeys);
        }
        let old_slh = &old_keys[KEY_PAIR_BYTES - slh::PK_LEN..];
        if old_slh == new_slh || old_slh.iter().all(|&b| b == 0) || new_slh.iter().all(|&b| b == 0) {
            return Err(Error::InvalidKeys);
        }
        let effect = Transition {
            prior: self.account,
            generation: self.account.generation.checked_add(1).ok_or(Error::GenerationOverflow)?,
            next_nonce: self.next_nonce.checked_add(1).ok_or(Error::WrongNonce)?,
            new_slh_commitment: slh_commitment(new_slh),
            successor_policy: self.successor_policy,
        };
        let mut body = Vec::with_capacity(4 * 64 + 5 * 8);
        for hash in [consent, self.freeze_decision, self.activation_decision, effect.new_slh_commitment] {
            body.extend_from_slice(hash.as_byte_slice());
        }
        for field in [self.crypto_generation, self.activation_daa, effect.generation, self.next_nonce, expires] {
            body.extend_from_slice(&field.to_be_bytes());
        }
        Ok((blake2b_512_keyed(AUTHORIZE, &body), effect))
    }

    pub fn verify(&self, payload: &[u8], accepting_daa: u64) -> Result<Transition, Error> {
        if payload.len() != PAYLOAD_BYTES {
            return Err(Error::InvalidFrame);
        }
        let body = payload.strip_prefix(LABEL).ok_or(Error::InvalidFrame)?;
        let (owner, rest) = body.split_first_chunk::<64>().ok_or(Error::InvalidFrame)?;
        let (nonce, rest) = rest.split_first_chunk::<8>().ok_or(Error::InvalidFrame)?;
        let (expiry, rest) = rest.split_first_chunk::<8>().ok_or(Error::InvalidFrame)?;
        if Hash64::from_bytes(*owner) != self.account.owner {
            return Err(Error::WrongOwner);
        }
        if u64::from_be_bytes(*nonce) != self.next_nonce {
            return Err(Error::WrongNonce);
        }
        let (old_keys, rest) = rest.split_at(KEY_PAIR_BYTES);
        let (new_slh, signatures) = rest.split_at(slh::PK_LEN);
        let (authorization, possession) = signatures.split_at(slh::SIG_LEN);
        let (message, effect) = self.prepare(accepting_daa, u64::from_be_bytes(*expiry), old_keys, new_slh)?;
        let old_slh = &old_keys[KEY_PAIR_BYTES - slh::PK_LEN..];
        if !verify(SignaturePolicy::SlhDsaShake256s, old_slh, authorization, message.as_byte_slice(), AUTHORIZE) {
            return Err(Error::InvalidAuthorization);
        }
        if !verify(SignaturePolicy::SlhDsaShake256s, new_slh, possession, message.as_byte_slice(), POSSESSION) {
            return Err(Error::InvalidPossession);
        }
        Ok(effect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fips205::traits::{KeyGen, SerDes, Signer};
    use libcrux_ml_dsa::ml_dsa_87 as ml;
    use rand_core::SeedableRng;

    #[test]
    fn isolated_recovery_requires_prior_dual_consent_and_both_slh_signers() {
        let hash = Hash64::from_u64_word;
        let ml = ml::generate_key_pair([1; 32]);
        let (old_pk, old_sk) = slh::KG::keygen_from_seed(&[2; 32], &[3; 32], &[4; 32]);
        let (new_pk, new_sk) = slh::KG::keygen_from_seed(&[5; 32], &[6; 32], &[7; 32]);
        let old_slh = old_pk.into_bytes();
        let old = [ml.verification_key.as_slice(), &old_slh].concat();
        let new = new_pk.into_bytes();
        let owner = kaspa_hashes::blake2b_512_address_payload(ml.verification_key.as_slice());
        let (account, _) = AccountPolicy::prepare(hash(1), owner, None, &old, true).unwrap();
        let mut ctx = Context {
            network: hash(1),
            genesis: hash(2),
            plan: hash(3),
            freeze_decision: hash(4),
            activation_decision: hash(5),
            successor_policy: hash(6),
            crypto_generation: 7,
            activation_daa: 20,
            account,
            pre_enrolled: None,
            next_nonce: 12,
        };
        assert_eq!(ctx.digest(20, 30, &old, &new), Err(Error::MissingConsent));
        let consent = ctx.consent_id().unwrap();
        let mut rng = rand_chacha::ChaCha20Rng::from_seed([8; 32]);
        let ml_sig = ml::sign(&ml.signing_key, consent.as_byte_slice(), CONSENT, [9; 32]).unwrap();
        let slh_sig = old_sk.try_sign_with_rng(&mut rng, consent.as_byte_slice(), CONSENT, false).unwrap();
        assert_eq!(ctx.verify_consent(&old, &slh_sig), Err(Error::InvalidAuthorization));
        let both = [ml_sig.as_slice(), &slh_sig].concat();
        ctx.pre_enrolled = Some(ctx.verify_consent(&old, &both).unwrap());
        let message = ctx.digest(20, 30, &old, &new).unwrap();
        assert_eq!(ctx.digest(30, 30, &old, &new), Ok(message));
        let authorization = old_sk.try_sign_with_rng(&mut rng, message.as_byte_slice(), AUTHORIZE, false).unwrap();
        let possession = new_sk.try_sign_with_rng(&mut rng, message.as_byte_slice(), POSSESSION, false).unwrap();
        let frame = encode(owner, 12, 30, &old, &new, &authorization, &possession).unwrap();
        assert_eq!(frame.len(), 62_399);
        let next = ctx.verify(&frame, 20).unwrap();
        assert_eq!(claimed_owner(&frame), Some(owner));
        assert_eq!(claimed_owner(&frame[1..]), None);
        assert!(next.matches_new_slh(&new));
        assert!(!next.matches_new_slh(&old_slh));
        assert_eq!(next.prior, account);
        assert!(next.prior.require_both_for_spend);
        assert_eq!((next.generation, next.next_nonce, next.successor_policy), (1, 13, ctx.successor_policy));
        assert_eq!(ctx.verify(&frame, 19), Err(Error::Inactive));
        assert_eq!(ctx.verify(&frame, 31), Err(Error::Expired));
        assert_eq!(Context { next_nonce: next.next_nonce, ..ctx }.verify(&frame, 20), Err(Error::WrongNonce));
        assert_eq!(Context { next_nonce: u64::MAX, ..ctx }.digest(20, 30, &old, &new), Err(Error::WrongNonce));
        assert_eq!(ctx.digest(20, 30, &old, &old_slh), Err(Error::InvalidKeys));
        assert_eq!(ctx.digest(20, 30, &old, &[0; slh::PK_LEN]), Err(Error::InvalidKeys));
        let mut exhausted = Context { account: AccountPolicy { generation: u64::MAX, ..account }, ..ctx };
        exhausted.pre_enrolled = Some(exhausted.consent_id().unwrap());
        assert_eq!(exhausted.verify(&frame, 20), Err(Error::GenerationOverflow));
        for other in [
            Context { network: hash(10), ..ctx },
            Context { genesis: hash(10), ..ctx },
            Context { plan: hash(10), ..ctx },
            Context { successor_policy: hash(10), ..ctx },
            Context { account: AccountPolicy { generation: 1, ..account }, ..ctx },
            Context { account: AccountPolicy { require_both_for_spend: false, ..account }, ..ctx },
        ] {
            assert_eq!(other.verify(&frame, 20), Err(Error::MissingConsent));
        }
        for other in [
            Context { freeze_decision: hash(11), ..ctx },
            Context { activation_decision: hash(11), ..ctx },
            Context { crypto_generation: 11, ..ctx },
            Context { activation_daa: 19, ..ctx },
        ] {
            assert_eq!(other.verify(&frame, 20), Err(Error::InvalidAuthorization));
        }
        let wrong_domain = old_sk.try_sign_with_rng(&mut rng, message.as_byte_slice(), super::super::RECOVER, false).unwrap();
        let legacy = encode(owner, 12, 30, &old, &new, &wrong_domain, &possession).unwrap();
        assert_eq!(ctx.verify(&legacy, 20), Err(Error::InvalidAuthorization));
        let wrong_key = encode(owner, 12, 30, &old, &new, &authorization, &authorization).unwrap();
        assert_eq!(ctx.verify(&wrong_key, 20), Err(Error::InvalidPossession));
        for (offset, error) in [
            (0, Error::InvalidFrame),
            (LABEL.len(), Error::WrongOwner),
            (LABEL.len() + 64, Error::WrongNonce),
            (LABEL.len() + 80, Error::InvalidKeys),
            (LABEL.len() + 80 + KEY_PAIR_BYTES, Error::InvalidAuthorization),
            (PAYLOAD_BYTES - 1, Error::InvalidPossession),
        ] {
            let mut altered = frame.clone();
            altered[offset] ^= 1;
            assert_eq!(ctx.verify(&altered, 20), Err(error));
        }
        assert_eq!(ctx.verify(&frame[..PAYLOAD_BYTES - 1], 20), Err(Error::InvalidFrame));
        let mut trailing = frame;
        trailing.push(0);
        assert_eq!(ctx.verify(&trailing, 20), Err(Error::InvalidFrame));
    }
}
