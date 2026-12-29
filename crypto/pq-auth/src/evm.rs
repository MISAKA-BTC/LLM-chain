//! Launch-format EVM authorization. Existing integers and lengths are big-endian.
//! Only the separately versioned AUTH_LIMITS_V1 triples are little-endian. Fixed
//! fields and one length-prefixed calldata item precede the unambiguous witness.
use crate::account::AccountPolicy;
use kaspa_hashes::{Hash64, blake2b_512_keyed};

pub mod falcon512;
pub mod metered;

pub const DOMAIN: &[u8] = b"MISAKA/evm/spend/v1";
const MAGIC: &[u8; 8] = b"LMC-EVM1";
const KEYS: usize = 2592 + 64;

fn take<'a, const N: usize>(bytes: &mut &'a [u8]) -> Option<&'a [u8; N]> {
    let (head, tail) = bytes.split_first_chunk::<N>()?;
    *bytes = tail;
    Some(head)
}

/// Values read from one branch at the point of execution. The registry lookup
/// must verify the unique internal-address binding for the returned policy.
pub struct SpendContext {
    pub genesis: Hash64,
    pub chain_id: u64,
    pub daa: u64,
    pub sender: [u8; 20],
    pub policy: AccountPolicy,
    pub normal_active: bool,
    pub falcon: Option<falcon512::Schedule>,
    pub falcon_key: Option<falcon512::Binding>,
}

/// Read the claimed owner and internal address for a branch registry lookup.
/// Returned values are lookup keys only. Execution still requires authorize.
pub fn claimed_binding(raw: &[u8]) -> Option<(Hash64, [u8; 20])> {
    let (owner, sender, _) = claimed_prefix(raw)?;
    Some((owner, sender))
}

/// Untrusted until the same bytes pass authorize. Keep both versions' offsets
/// in one place so the local queue never extends the signed expiry.
pub fn claimed_nonce_and_deadline(raw: &[u8]) -> Option<(u64, u64)> {
    let (_, _, mut rest) = claimed_prefix(raw)?;
    Some((u64::from_be_bytes(*take(&mut rest)?), u64::from_be_bytes(*take(&mut rest)?)))
}

fn claimed_prefix(raw: &[u8]) -> Option<(Hash64, [u8; 20], &[u8])> {
    prefix_for(raw, metered::header(raw))
}

fn prefix_for(raw: &[u8], format: Option<metered::Format>) -> Option<(Hash64, [u8; 20], &[u8])> {
    let mut bytes = raw;
    let magic = take(&mut bytes)?;
    let v2 = magic == falcon512::MAGIC || format.is_some_and(|f| f.magic == magic);
    if !v2 && magic != MAGIC {
        return None;
    }
    take::<64>(&mut bytes)?; // genesis
    take::<8>(&mut bytes)?; // chain ID
    if v2 {
        take::<12>(&mut bytes)?;
    }
    let owner = Hash64::from_bytes(*take(&mut bytes)?);
    if v2 {
        take::<8>(&mut bytes)?;
    }
    take::<8>(&mut bytes)?; // generation
    Some((owner, *take(&mut bytes)?, bytes))
}

/// Structural observation only. It does not establish authority, policy,
/// freshness or sufficient gas. Both callers must still verify the original.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpendWitness {
    Ml,
    Dual,
    Falcon,
    MeteredFalcon { genesis: Hash64, chain: u64, from_daa: u64, budget: metered::Budget },
}

/// Read the original layout without copying calldata or allocating the
/// signature. No trailing declaration is accepted in either existing version.
pub fn spend_shape(raw: &[u8]) -> Option<(SpendWitness, u64)> {
    shape_for(raw, metered::header(raw))
}

fn shape_for(raw: &[u8], layout: Option<metered::Format>) -> Option<(SpendWitness, u64)> {
    let (_, _, mut bytes) = prefix_for(raw, layout)?;
    let falcon = raw.starts_with(falcon512::MAGIC);
    take::<16>(&mut bytes)?; // nonce, expiry
    // The reviewed execution lane has no constructor authorization.
    if *take::<1>(&mut bytes)? != [1] {
        return None;
    }
    take::<20>(&mut bytes)?;
    take::<32>(&mut bytes)?; // value
    let gas_limit = u64::from_be_bytes(*take(&mut bytes)?);
    take::<32>(&mut bytes)?; // two fees
    let data = u32::from_be_bytes(*take(&mut bytes)?) as usize;
    let (_, witness) = bytes.split_at_checked(data)?;
    if let Some(format) = layout {
        let (declared, pair) = witness.split_first_chunk::<48>()?;
        if pair.len() != 897 + 666 {
            return None;
        }
        let budget = metered::Budget::read(*declared)?;
        return Some((
            SpendWitness::MeteredFalcon { genesis: format.schedule.genesis, chain: format.chain, from_daa: format.from_daa, budget },
            gas_limit,
        ));
    }
    let scheme = match (falcon, witness.len()) {
        (true, n) if n == 897 + 666 => SpendWitness::Falcon,
        (false, n) if n == KEYS + 4627 => SpendWitness::Ml,
        (false, n) if n == KEYS + 4627 + 29792 => SpendWitness::Dual,
        _ => return None,
    };
    Some((scheme, gas_limit))
}

pub struct EvmRequest<'a> {
    pub nonce: u64,
    pub destination: Option<[u8; 20]>,
    pub value: [u8; 32],
    pub gas_limit: u64,
    pub max_fee: u128,
    pub priority_fee: u128,
    pub data: &'a [u8],
}

/// Validate the self-contained envelope at body admission. This proves
/// possession of the presented keys only. Execution also requires the branch
/// registry to bind those keys to this owner, generation and sender.
pub fn verify_payload<'a>(
    raw: &'a [u8],
    genesis: Hash64,
    chain_id: u64,
    daa: u64,
    payload_limit: usize,
) -> Option<EvmRequest<'a>> {
    check(raw, genesis, chain_id, daa, payload_limit, None, false)
}

pub fn verify_at<'a>(
    raw: &'a [u8],
    genesis: Hash64,
    chain_id: u64,
    daa: u64,
    payload_limit: usize,
    schedule: Option<falcon512::Schedule>,
) -> Option<EvmRequest<'a>> {
    if raw.len() > payload_limit {
        return None;
    }
    if let Some(s) = schedule {
        if !s.valid(0) || s.genesis != genesis {
            return None;
        }
        if daa >= s.spend_from {
            if raw.starts_with(falcon512::MAGIC) || metered::header(raw).is_some() {
                return falcon512::parse(raw, s, chain_id, daa, None);
            }
            // Only a V1 dual witness can still authorize high-protection accounts.
            return check(raw, genesis, chain_id, daa, payload_limit, None, true);
        }
    }
    verify_payload(raw, genesis, chain_id, daa, payload_limit)
}

pub fn authorize<'a>(
    raw: &'a [u8],
    ctx: &SpendContext,
    payload_limit: usize,
) -> Option<EvmRequest<'a>> {
    if !ctx.normal_active {
        return None;
    }
    if raw.len() > payload_limit {
        return None;
    }
    if let Some(s) = ctx.falcon {
        if !s.valid(0) || ctx.genesis != s.genesis {
            return None;
        }
        if ctx.daa >= s.spend_from && !ctx.policy.require_both_for_spend {
            return falcon512::parse(raw, s, ctx.chain_id, ctx.daa, Some(ctx));
        }
    }
    check(
        raw,
        ctx.genesis,
        ctx.chain_id,
        ctx.daa,
        payload_limit,
        Some(ctx),
        false,
    )
}

fn check<'a>(
    raw: &'a [u8],
    genesis: Hash64,
    chain_id: u64,
    daa: u64,
    payload_limit: usize,
    authority: Option<&SpendContext>,
    dual_only: bool,
) -> Option<EvmRequest<'a>> {
    if raw.len() > payload_limit {
        return None;
    }
    let mut bytes = raw;
    if take(&mut bytes)? != MAGIC
        || take(&mut bytes)? != &genesis.as_bytes()
        || u64::from_be_bytes(*take(&mut bytes)?) != chain_id
    {
        return None;
    }
    let owner = Hash64::from_bytes(*take(&mut bytes)?);
    let generation = u64::from_be_bytes(*take(&mut bytes)?);
    let sender = *take::<20>(&mut bytes)?;
    let nonce = u64::from_be_bytes(*take(&mut bytes)?);
    let expires = u64::from_be_bytes(*take(&mut bytes)?);
    let destination = match *take::<1>(&mut bytes)? {
        [0] => None,
        [1] => Some(*take(&mut bytes)?),
        _ => return None,
    };
    let value = *take(&mut bytes)?;
    let gas_limit = u64::from_be_bytes(*take(&mut bytes)?);
    let max_fee = u128::from_be_bytes(*take(&mut bytes)?);
    let priority_fee = u128::from_be_bytes(*take(&mut bytes)?);
    if daa > expires || priority_fee > max_fee {
        return None;
    }
    let size = u32::from_be_bytes(*take(&mut bytes)?) as usize;
    let (data, witness) = bytes.split_at_checked(size)?;
    let (keys, signature) = witness.split_at_checked(KEYS)?;
    let digest = blake2b_512_keyed(DOMAIN, &raw[..raw.len() - witness.len()]);
    let require_both_for_spend = match signature.len() {
        4627 if !dual_only => false,
        n if n == 4627 + 29792 => true,
        _ => return None,
    };
    let policy = AccountPolicy {
        owner,
        generation,
        key_commitment: crate::account::commitment(keys)?,
        require_both_for_spend,
    };
    if authority.is_some_and(|ctx| ctx.sender != sender || ctx.policy != policy) {
        return None;
    }
    // Policy and sender were rebound above even after a successful ingress
    // check. Only the combined cryptographic verdict may be reused.
    let result = crate::market_cache::cached(
        crate::market_cache::Scope::EvmAccountV1 { genesis, chain: chain_id, generation, both: require_both_for_spend },
        DOMAIN,
        keys,
        policy.operation_message(digest),
        signature,
        || policy.authorizes_spend(keys, signature, digest, DOMAIN, true),
    );
    result.valid().then_some(EvmRequest { nonce, destination, value, gas_limit, max_fee, priority_fee, data })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_hashes::blake2b_512_address_payload;
    use libcrux_ml_dsa::ml_dsa_87::{generate_key_pair, sign};

    #[test]
    fn binds_call_fields_branch_policy_and_expiry() {
        let key = generate_key_pair([1; 32]);
        let keys = [key.verification_key.as_slice(), &[9; 64]].concat();
        let owner = blake2b_512_address_payload(key.verification_key.as_slice());
        let genesis = Hash64::from_bytes([42; 64]);
        let (policy, _) = AccountPolicy::prepare(genesis, owner, None, &keys, false).unwrap();
        let mut ctx = SpendContext {
            genesis,
            chain_id: 12,
            daa: 120,
            sender: [7; 20],
            policy,
            falcon: None,
            falcon_key: None,
            normal_active: true,
        };
        let mut raw = MAGIC.to_vec();
        raw.extend(genesis.as_bytes());
        raw.extend(ctx.chain_id.to_be_bytes());
        raw.extend(owner.as_bytes());
        raw.extend(policy.generation.to_be_bytes());
        raw.extend(ctx.sender);
        raw.extend(7u64.to_be_bytes());
        raw.extend(ctx.daa.to_be_bytes());
        raw.push(1);
        raw.extend([8; 20]);
        raw.extend([0; 32]);
        raw.extend(50000u64.to_be_bytes());
        raw.extend(10u128.to_be_bytes());
        raw.extend(1u128.to_be_bytes());
        raw.extend(3u32.to_be_bytes());
        raw.extend(b"abc");
        let end = raw.len();
        let msg = policy.operation_message(blake2b_512_keyed(DOMAIN, &raw));
        let sig = sign(&key.signing_key, msg.as_byte_slice(), DOMAIN, [5; 32]).unwrap();
        raw.extend(keys);
        raw.extend(sig.as_slice());
        let limit = raw.len();
        assert_eq!(claimed_binding(&raw), Some((owner, ctx.sender)));
        assert!(verify_payload(&raw, genesis, ctx.chain_id, ctx.daa, limit).is_some());
        assert!(authorize(&raw, &ctx, limit).is_some());
        ctx.sender[0] ^= 1;
        assert!(authorize(&raw, &ctx, limit).is_none());
        ctx.sender[0] ^= 1;
        ctx.policy.require_both_for_spend = true;
        assert!(authorize(&raw, &ctx, limit).is_none());
        ctx.policy.require_both_for_spend = false;
        raw[limit - 1] ^= 1;
        assert!(authorize(&raw, &ctx, limit).is_none());
        raw[limit - 1] ^= 1;
        // Re-evaluate the same unexpired V1 bytes across the cut and
        // rollback. No registered key means no ordinary fallback after it.
        let schedule = falcon512::Schedule {
            genesis, generation: 4, suite: 42, register_from: 118, spend_from: 120,
        };
        ctx.falcon = Some(schedule);
        for daa in [119, 120, 119] {
            ctx.daa = daa;
            assert_eq!(verify_at(&raw, genesis, ctx.chain_id, daa, limit, ctx.falcon).is_some(), daa < 120);
            assert_eq!(authorize(&raw, &ctx, limit).is_some(), daa < 120);
        }
        ctx.falcon = Some(falcon512::Schedule { suite: 0, ..schedule });
        assert!(authorize(&raw, &ctx, limit).is_none());
        assert!(verify_at(&raw, genesis, ctx.chain_id, ctx.daa, limit, ctx.falcon).is_none());
        ctx.falcon = None;
        ctx.daa = 120;
        ctx.policy.generation += 1;
        assert!(authorize(&raw, &ctx, limit).is_none());
        ctx.policy.generation -= 1;
        ctx.normal_active = false;
        assert!(authorize(&raw, &ctx, limit).is_none());
        ctx.normal_active = true;
        let request = authorize(&raw, &ctx, limit).unwrap();
        assert_eq!(
            (request.nonce, request.destination, request.data),
            (7, Some([8; 20]), b"abc".as_slice())
        );
        assert!(authorize(&raw, &ctx, limit - 1).is_none());
        ctx.daa += 1;
        assert!(authorize(&raw, &ctx, limit).is_none());
        ctx.daa -= 1;
        raw[end - 1] ^= 1;
        assert!(verify_payload(&raw, genesis, ctx.chain_id, ctx.daa, limit).is_none());
        assert!(authorize(&raw, &ctx, limit).is_none());
        raw[end - 1] ^= 1;
        raw.push(0);
        assert!(authorize(&raw, &ctx, limit + 1).is_none());
    }
}
