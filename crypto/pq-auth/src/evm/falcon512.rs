//! RFC-0001 §10.5.1 and RFC-0015 §9.2. The profile is always supplied by
//! the accepting chain. No caller can negotiate a signature algorithm.
use super::{EvmRequest, SpendContext, take};
use crate::account::{AccountPolicy, KEY_PAIR_BYTES, SIGNATURE_PAIR_BYTES};
use falcon::{falcon::*, shake::InnerShake256Context};
use kaspa_hashes::{Hash64, blake2b_512_keyed};
use zeroize::Zeroizing;

pub const MAGIC: &[u8; 8] = b"LMC-EVM2";
pub const BIND: &[u8; 8] = b"LMCFKEY2";
pub const MANAGE: &[u8] = b"MISAKA/evm/key-management/falcon-padded-512/v2";
pub(super) const POP: &[u8] = b"MISAKA/evm/key-possession/falcon-padded-512/v2";
pub(super) const SPEND: &[u8] = b"MISAKA/evm/spend/falcon-padded-512/v2";
const LOGN: u32 = 9;
pub type Public = [u8; 897];
pub type Signature = [u8; 666];
pub const SECRET_SIZE: usize = falcon_privkey_size(LOGN);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Schedule {
    pub genesis: Hash64,
    pub generation: u64,
    pub suite: u32,
    pub register_from: u64,
    pub spend_from: u64,
}

impl Schedule {
    pub fn valid(self, launch: u64) -> bool {
        self.genesis != Hash64::default()
            && self.suite != 0
            && launch <= self.register_from
            && self.register_from < self.spend_from
            && self.spend_from != u64::MAX
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub generation: u64,
    pub key_digest: Hash64,
}

pub fn key_digest(pk: &Public) -> Hash64 {
    blake2b_512_keyed(b"MISAKA/evm/falcon-padded-512/key/v2", pk)
}

fn verify(pk: &Public, sig: &Signature, digest: Hash64) -> bool {
    pk[0] == 9
        && sig[0] == 0x39
        && crate::verification::with_slot(crate::verification::Verifier::Falcon, || falcon_verify(
            sig,
            FALCON_SIG_PADDED,
            pk,
            digest.as_byte_slice(),
            &mut [0; falcon_tmpsize_verify(LOGN)],
        ) == 0)
}

fn random() -> Option<InnerShake256Context> {
    let mut seed = Zeroizing::new([0u8; 48]);
    getrandom::getrandom(&mut seed[..]).ok()?;
    let mut rng = InnerShake256Context::new();
    shake256_init_prng_from_seed(&mut rng, &seed[..]);
    Some(rng)
}

/// Secret bytes never enter a transaction or an RPC request.
pub struct WalletKey {
    secret: Zeroizing<Vec<u8>>,
    public: Public,
}

impl WalletKey {
    pub fn generate() -> Option<Self> {
        let mut secret = Zeroizing::new(vec![0; SECRET_SIZE]);
        let mut public = [0; 897];
        let mut tmp = Zeroizing::new(vec![0; falcon_tmpsize_keygen(LOGN)]);
        (falcon_keygen_make(
            &mut random()?,
            LOGN,
            &mut secret,
            Some(&mut public),
            &mut tmp,
        ) == 0)
            .then_some(Self { secret, public })
    }
    pub fn open(secret: Zeroizing<Vec<u8>>) -> Option<Self> {
        if secret.len() != SECRET_SIZE || secret[0] != 0x59 {
            return None;
        }
        let mut public = [0; 897];
        let mut tmp = Zeroizing::new(vec![0; falcon_tmpsize_makepub(LOGN)]);
        (falcon_make_public(&mut public, &secret, &mut tmp) == 0).then_some(Self { secret, public })
    }
    pub fn secret_for_storage(&self) -> &[u8] {
        &self.secret
    }
    pub fn public(&self) -> &Public {
        &self.public
    }
    fn sign(&self, digest: Hash64) -> Option<Signature> {
        let mut out = [0; 666];
        let mut len = out.len();
        let mut tmp = Zeroizing::new(vec![0; falcon_tmpsize_signdyn(LOGN)]);
        if falcon_sign_dyn(
            &mut random()?,
            &mut out,
            &mut len,
            FALCON_SIG_PADDED,
            &self.secret,
            digest.as_byte_slice(),
            &mut tmp,
        ) != 0
            || len != out.len()
            || !verify(&self.public, &out, digest)
        {
            return None;
        }
        Some(out)
    }
}

#[derive(Clone, Copy)]
pub struct Registration {
    pub schedule: Schedule,
    pub network: Hash64,
    pub chain_id: u64,
    pub account: AccountPolicy,
    pub address: [u8; 20],
    pub prior: Option<Binding>,
    pub expires: u64,
}

impl Registration {
    fn messages(self, public: &Public) -> Option<(Binding, Hash64, Hash64)> {
        if !self.schedule.valid(0)
            || self.account.require_both_for_spend
            || self.expires < self.schedule.register_from
            || self
                .prior
                .is_some_and(|b| b.key_digest == key_digest(public))
        {
            return None;
        }
        let next = Binding {
            generation: match self.prior {
                None => 0,
                Some(old) => old.generation.checked_add(1)?,
            },
            key_digest: key_digest(public),
        };
        let mut body = BIND.to_vec();
        body.extend(self.network.as_bytes());
        body.extend(self.schedule.genesis.as_bytes());
        body.extend(self.chain_id.to_be_bytes());
        body.extend(self.account.owner.as_bytes());
        body.extend(self.address);
        body.extend(self.account.generation.to_be_bytes());
        body.extend(self.schedule.generation.to_be_bytes());
        body.extend(self.schedule.suite.to_be_bytes());
        body.push(u8::from(self.prior.is_some()));
        if let Some(old) = self.prior {
            body.extend(old.generation.to_be_bytes());
            body.extend(old.key_digest.as_bytes());
        }
        body.extend(next.generation.to_be_bytes());
        body.extend(public);
        body.extend(self.expires.to_be_bytes());
        Some((
            next,
            self.account
                .operation_message(blake2b_512_keyed(MANAGE, &body)),
            blake2b_512_keyed(POP, &body),
        ))
    }

    pub fn management_digest(self, public: &Public) -> Option<Hash64> {
        Some(self.messages(public)?.1)
    }

    pub fn command(self, wallet: &WalletKey, keys: &[u8], approval: &[u8]) -> Option<Vec<u8>> {
        let (_, message, possession) = self.messages(wallet.public())?;
        if !self.account.matches_keys(keys)
            || !crate::verify(
                crate::SignaturePolicy::Both,
                keys,
                approval,
                message.as_byte_slice(),
                MANAGE,
            )
        {
            return None;
        }
        let mut raw = BIND.to_vec();
        raw.extend(self.account.owner.as_bytes());
        raw.extend(self.expires.to_be_bytes());
        raw.extend(wallet.public());
        raw.extend(keys);
        raw.extend(approval);
        raw.extend(wallet.sign(possession)?);
        Some(raw)
    }

    pub fn header(raw: &[u8]) -> Option<(Hash64, u64)> {
        let mut input = raw.strip_prefix(BIND)?;
        Some((
            Hash64::from_bytes(*take(&mut input)?),
            u64::from_be_bytes(*take(&mut input)?),
        ))
    }
    pub fn verify(self, raw: &[u8], daa: u64) -> Option<Binding> {
        if Self::header(raw)? != (self.account.owner, self.expires)
            || daa < self.schedule.register_from
            || daa > self.expires
        {
            return None;
        }
        let mut input = &raw[8 + 64 + 8..];
        let public = take(&mut input)?;
        let keys = take::<KEY_PAIR_BYTES>(&mut input)?;
        let signatures = take::<SIGNATURE_PAIR_BYTES>(&mut input)?;
        let pop = take(&mut input)?;
        if !input.is_empty() || !self.account.matches_keys(keys) {
            return None;
        }
        let (next, message, proof) = self.messages(public)?;
        (verify(public, pop, proof)
            && crate::verify(
                crate::SignaturePolicy::Both,
                keys,
                signatures,
                message.as_byte_slice(),
                MANAGE,
            ))
        .then_some(next)
    }
}

pub(super) fn parse<'a>(
    raw: &'a [u8],
    schedule: Schedule,
    chain: u64,
    daa: u64,
    ctx: Option<&SpendContext>,
) -> Option<EvmRequest<'a>> {
    if daa < schedule.spend_from {
        return None;
    }
    let layout = super::metered::header(raw);
    let (magic, domain) = match layout {
        Some(f) if f.schedule == schedule && f.chain == chain && daa >= f.from_daa => (f.magic, f.domain),
        Some(_) => return None,
        None => (MAGIC, SPEND),
    };
    let mut b = raw.strip_prefix(magic)?;
    if take(&mut b)? != &schedule.genesis.as_bytes()
        || u64::from_be_bytes(*take(&mut b)?) != chain
        || u64::from_be_bytes(*take(&mut b)?) != schedule.generation
        || u32::from_be_bytes(*take(&mut b)?) != schedule.suite
    {
        return None;
    }
    let owner = Hash64::from_bytes(*take(&mut b)?);
    let account = u64::from_be_bytes(*take(&mut b)?);
    let generation = u64::from_be_bytes(*take(&mut b)?);
    let sender = *take::<20>(&mut b)?;
    let nonce = u64::from_be_bytes(*take(&mut b)?);
    let expires = u64::from_be_bytes(*take(&mut b)?);
    if expires < daa || take::<1>(&mut b)? != &[1] {
        return None;
    }
    let destination = Some(*take(&mut b)?);
    let value = *take(&mut b)?;
    let gas_limit = u64::from_be_bytes(*take(&mut b)?);
    let max_fee = u128::from_be_bytes(*take(&mut b)?);
    let priority_fee = u128::from_be_bytes(*take(&mut b)?);
    let size = u32::from_be_bytes(*take(&mut b)?) as usize;
    let (data, mut witness) = b.split_at_checked(size)?;
    if layout.is_some() {
        super::metered::Budget::read(*take(&mut witness)?)?;
    }
    let pk: &Public = take(&mut witness)?;
    let sig: &Signature = take(&mut witness)?;
    if !witness.is_empty() || priority_fee > max_fee {
        return None;
    }
    if let Some(ctx) = ctx {
        if ctx.policy.require_both_for_spend
            || ctx.policy.owner != owner
            || ctx.policy.generation != account
            || ctx.sender != sender
            || ctx.falcon_key
                != Some(Binding {
                    generation,
                    key_digest: key_digest(pk),
                })
        {
            return None;
        }
    }
    let digest = blake2b_512_keyed(domain, &raw[..raw.len() - sig.len()]);
    let scope = match layout {
        None => crate::market_cache::Scope::EvmFalconPadded512V2 {
            genesis: schedule.genesis,
            chain,
            generation: schedule.generation,
            suite: schedule.suite,
        },
        Some(f) => crate::market_cache::Scope::EvmMeteredFalcon { schedule, chain, from_daa: f.from_daa },
    };
    crate::market_cache::cached(scope, domain, pk, digest, sig, || verify(pk, sig, digest)).valid().then_some(EvmRequest {
        nonce,
        destination,
        value,
        gas_limit,
        max_fee,
        priority_fee,
        data,
    })
}

/// Exact wire and verification counts for the ordinary V2 CALL envelope.
/// The Shanghai intrinsic gas excludes signature verification. It must not
/// be mistaken for a separately scheduled verification tariff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallResources {
    pub wire_bytes: usize,
    pub signature_bytes: usize,
    pub verifications: u32,
    pub intrinsic_gas: u64,
}

impl CallResources {
    pub fn measure_metered(request: &EvmRequest<'_>, limit: usize) -> Option<Self> {
        let mut resources = Self::measure(request, limit.checked_sub(48)?)?;
        resources.wire_bytes = resources.wire_bytes.checked_add(48)?;
        Some(resources)
    }

    pub fn measure(request: &EvmRequest<'_>, limit: usize) -> Option<Self> {
        request.destination?;
        let data_len = u32::try_from(request.data.len()).ok()?;
        // Through sender (192), nonce, expiry, destination, value, gas,
        // both fees, calldata length and the padded authentication pair.
        const FIXED: usize = 192 + 8 + 8 + 21 + 32 + 8 + 32 + 4 + 897 + 666;
        let wire_bytes = FIXED.checked_add(request.data.len())?;
        if wire_bytes > limit || request.priority_fee > request.max_fee {
            return None;
        }
        let nonzero = request.data.iter().filter(|&&b| b != 0).count() as u64;
        let intrinsic_gas = 21_000 + u64::from(data_len) * 4 + nonzero * 12;
        Some(Self { wire_bytes, signature_bytes: 666, verifications: 1, intrinsic_gas })
    }
}

impl WalletKey {
    pub fn sign_call(&self, ctx: &SpendContext, request: &EvmRequest<'_>, expires: u64, limit: usize) -> Option<Vec<u8>> {
        self.sign_call_body(ctx, request, expires, limit, None)
    }

    /// The caller supplies only resource quantities. Identifiers, profile
    /// and domain are selected by the reviewed network at the execution DAA.
    pub fn sign_metered_call(
        &self,
        ctx: &SpendContext,
        request: &EvmRequest<'_>,
        expires: u64,
        limit: usize,
        budget: super::metered::Budget,
    ) -> Option<Vec<u8>> {
        self.sign_call_body(ctx, request, expires, limit, Some(budget))
    }

    fn sign_call_body(
        &self,
        ctx: &SpendContext,
        request: &EvmRequest<'_>,
        expires: u64,
        limit: usize,
        budget: Option<super::metered::Budget>,
    ) -> Option<Vec<u8>> {
        let profile = ctx.falcon?;
        let binding = ctx.falcon_key?;
        let (magic, domain, resources) = if budget.is_some() {
            let f = super::metered::for_call(profile, ctx.chain_id, ctx.daa)?;
            (f.magic, f.domain, CallResources::measure_metered(request, limit)?)
        } else {
            (MAGIC, SPEND, CallResources::measure(request, limit)?)
        };
        if request.gas_limit < resources.intrinsic_gas
            || !profile.valid(0)
            || ctx.daa < profile.spend_from
            || ctx.genesis != profile.genesis
            || !ctx.normal_active
            || ctx.policy.require_both_for_spend
            || binding.key_digest != key_digest(&self.public)
            || expires < ctx.daa
        {
            return None;
        }
        let mut raw = magic.to_vec();
        raw.extend(ctx.genesis.as_bytes());
        raw.extend(ctx.chain_id.to_be_bytes());
        raw.extend(profile.generation.to_be_bytes());
        raw.extend(profile.suite.to_be_bytes());
        raw.extend(ctx.policy.owner.as_bytes());
        raw.extend(ctx.policy.generation.to_be_bytes());
        raw.extend(binding.generation.to_be_bytes());
        raw.extend(ctx.sender);
        raw.extend(request.nonce.to_be_bytes());
        raw.extend(expires.to_be_bytes());
        raw.push(1);
        raw.extend(request.destination?);
        raw.extend(request.value);
        raw.extend(request.gas_limit.to_be_bytes());
        raw.extend(request.max_fee.to_be_bytes());
        raw.extend(request.priority_fee.to_be_bytes());
        raw.extend(u32::try_from(request.data.len()).ok()?.to_be_bytes());
        raw.extend(request.data);
        if let Some(fields) = budget {
            raw.extend_from_slice(fields.as_bytes());
        }
        raw.extend(self.public);
        if raw.len().checked_add(resources.signature_bytes)? != resources.wire_bytes {
            return None;
        }
        raw.extend(self.sign(blake2b_512_keyed(domain, &raw))?);
        super::authorize(&raw, ctx, limit)?;
        Some(raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fips205::{
        slh_dsa_shake_256s as slh,
        traits::{KeyGen, SerDes, Signer},
    };
    use fn_dsa_vrfy::{DOMAIN_NONE, HASH_ID_ORIGINAL_FALCON, VerifyingKey, VerifyingKeyStandard};
    use rand_core::SeedableRng;

    #[test]
    fn registered_call_cutover_and_external_verification() {
        let ml = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([1; 32]);
        let (pk, sk) = slh::KG::keygen_from_seed(&[3; 32], &[4; 32], &[5; 32]);
        let keys = [ml.verification_key.as_slice(), &pk.into_bytes()].concat();
        let owner = kaspa_hashes::blake2b_512_address_payload(ml.verification_key.as_slice());
        let genesis = Hash64::from_bytes([9; 64]);
        let (account, _) = AccountPolicy::prepare(genesis, owner, None, &keys, false).unwrap();
        let schedule = Schedule {
            genesis,
            generation: 4,
            suite: 42,
            register_from: 4,
            spend_from: 10,
        };
        let reg = Registration {
            schedule,
            network: Hash64::from_bytes([5; 64]),
            chain_id: 7,
            account,
            address: [13; 20],
            prior: None,
            expires: 9,
        };
        let key = WalletKey::generate().unwrap();
        let digest = reg.management_digest(key.public()).unwrap();
        let a = libcrux_ml_dsa::ml_dsa_87::sign(
            &ml.signing_key,
            digest.as_byte_slice(),
            MANAGE,
            [2; 32],
        )
        .unwrap();
        let mut rng = rand_chacha::ChaCha20Rng::from_seed([8; 32]);
        let b = sk
            .try_sign_with_rng(&mut rng, digest.as_byte_slice(), MANAGE, false)
            .unwrap();
        let approval = [a.as_slice(), &b].concat();
        let raw = reg.command(&key, &keys, &approval).unwrap();
        assert!(reg.verify(&raw, 3).is_none());
        assert!(reg.verify(&raw, 10).is_none());
        let binding = reg.verify(&raw, 4).unwrap();
        assert!(
            Registration {
                prior: Some(binding),
                ..reg
            }
            .verify(&raw, 5)
            .is_none()
        );
        let key = WalletKey::open(Zeroizing::new(key.secret_for_storage().to_vec())).unwrap();
        let mut ctx = SpendContext {
            genesis,
            chain_id: 7,
            daa: 10,
            sender: reg.address,
            policy: account,
            normal_active: true,
            falcon: Some(schedule),
            falcon_key: Some(binding),
        };
        let request = EvmRequest {
            nonce: 117,
            destination: Some([3; 20]),
            value: [0; 32],
            gas_limit: 90000,
            max_fee: 5,
            priority_fee: 1,
            data: b"bid",
        };
        for invalid in [
            Schedule { suite: 0, ..schedule },
            Schedule { register_from: 10, ..schedule },
            Schedule { spend_from: u64::MAX, ..schedule },
        ] {
            ctx.falcon = Some(invalid);
            assert!(key.sign_call(&ctx, &request, 11, 4096).is_none());
        }
        ctx.falcon = Some(schedule);
        let raw = key.sign_call(&ctx, &request, 11, 4096).unwrap();
        let cost = CallResources::measure(&request, raw.len()).unwrap();
        assert_eq!((cost.wire_bytes, cost.signature_bytes, cost.verifications, cost.intrinsic_gas), (raw.len(), 666, 1, 21_048));
        assert!(CallResources::measure_metered(&request, raw.len() + 47).is_none());
        assert_eq!(
            CallResources::measure_metered(&request, raw.len() + 48),
            Some(CallResources { wire_bytes: raw.len() + 48, ..cost })
        );
        let zero = super::super::metered::Budget::new([0; 3], [0; 3]).unwrap();
        assert!(key.sign_metered_call(&ctx, &request, 11, 4096, zero).is_none());
        let low = EvmRequest { data: &[0, 1], gas_limit: 21_019, ..request };
        assert_eq!(CallResources::measure(&low, 4096).unwrap().intrinsic_gas, 21_020);
        assert!(key.sign_call(&ctx, &low, 11, 4096).is_none());
        assert!(key.sign_call(&ctx, &request, 11, raw.len() - 1).is_none());
        assert!(key.sign_call(&ctx, &request, 9, 4096).is_none());
        ctx.falcon_key = Some(Binding { generation: 0, key_digest: Hash64::default() });
        assert!(key.sign_call(&ctx, &request, 11, 4096).is_none());
        ctx.falcon_key = Some(binding);
        assert_eq!(
            crate::evm::claimed_binding(&raw),
            Some((owner, reg.address))
        );
        let ok = |raw: &[u8], ctx: &SpendContext| {
            crate::evm::authorize(raw, ctx, 4096)
                .is_some_and(|r| r.nonce == 117 && r.data == b"bid")
        };
        assert!(ok(&raw, &ctx));
        for n in [9, 10, 11, 12] {
            ctx.daa = n;
            assert_eq!(ok(&raw, &ctx), (10..=11).contains(&n));
            assert_eq!(
                crate::evm::verify_at(&raw, genesis, 7, n, 4096, Some(schedule)).is_some(),
                (10..=11).contains(&n)
            );
        }
        ctx.daa = 10;
        let body = raw.len() - 666;
        let digest = blake2b_512_keyed(SPEND, &raw[..body]);
        let vk = VerifyingKeyStandard::decode(key.public()).unwrap();
        let sig = &raw[body..];
        assert!(vk.verify(sig, &DOMAIN_NONE, &HASH_ID_ORIGINAL_FALCON, digest.as_byte_slice()));
        assert!(!vk.verify(&sig[..sig.len() - 1], &DOMAIN_NONE, &HASH_ID_ORIGINAL_FALCON, digest.as_byte_slice()));
        for i in [
            8,
            72,
            80,
            88,
            92,
            156,
            164,
            172,
            192,
            body - 898,
            body - 1,
            body,
            raw.len() - 1,
        ] {
            let mut bad = raw.clone();
            bad[i] ^= 1;
            assert!(!ok(&bad, &ctx));
        }
        assert!(!ok(&raw[..raw.len() - 1], &ctx));
        assert!(!ok(&[raw.as_slice(), &[0]].concat(), &ctx));
        ctx.falcon_key = None;
        assert!(!ok(&raw, &ctx));
        ctx.falcon_key = Some(binding);
        ctx.policy.require_both_for_spend = true;
        assert!(!ok(&raw, &ctx));
        ctx.policy.require_both_for_spend = false;
        ctx.policy.generation += 1;
        assert!(!ok(&raw, &ctx));
        ctx.policy = account;
        ctx.normal_active = false;
        assert!(!ok(&raw, &ctx));
    }
}
