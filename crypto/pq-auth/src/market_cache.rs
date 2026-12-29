//! Process-local successful cryptographic checks. Never cache a transaction
//! verdict. Cache contents cannot be supplied by a caller or a checkpoint.
use kaspa_hashes::Hash64;
use std::sync::{LazyLock, Mutex};
// A dual witness can be much larger than a market input. Keep the
// aggregate resident key + signature bytes within the original envelope.
// These are local cache dimensions, never transaction admission limits.
const SLOTS: usize = 224;
const DUAL_SLOTS: usize = 4;
const MAX_SMALL: usize = crate::account::KEY_PAIR_BYTES + 4627;
const MAX_DUAL: usize = crate::account::KEY_PAIR_BYTES + crate::account::SIGNATURE_PAIR_BYTES;
const _: () = assert!(SLOTS * MAX_SMALL + DUAL_SLOTS * MAX_DUAL <= 256 * (2592 + 4627));
const ML_DOMAIN: &[u8] = b"kaspa-pq-v2/tx/mldsa87";
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Scope {
    MarketMlDsa87V1(Hash64),
    EvmAccountV1 { genesis: Hash64, chain: u64, generation: u64, both: bool },
    EvmFalconPadded512V2 { genesis: Hash64, chain: u64, generation: u64, suite: u32 },
    EvmMeteredFalcon { schedule: crate::evm::falcon512::Schedule, chain: u64, from_daa: u64 },
}
struct Success {
    scope: Scope,
    domain: &'static [u8],
    key: Box<[u8]>,
    digest: Hash64,
    signature: Box<[u8]>,
}
static CACHE: LazyLock<[Mutex<Option<Success>>; SLOTS]> = LazyLock::new(|| std::array::from_fn(|_| Mutex::new(None)));

static DUAL_CACHE: LazyLock<[Mutex<Option<Success>>; DUAL_SLOTS]> = LazyLock::new(|| std::array::from_fn(|_| Mutex::new(None)));
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verification {
    Invalid,
    Verified,
    Reused,
}
impl Verification {
    pub fn valid(self) -> bool {
        self != Self::Invalid
    }
}

// A collision can only evict a cached success. Comparing the *full* bytes
// protects against false hits. Never hold a lock during verification.
fn check(
    slot: &Mutex<Option<Success>>,
    scope: Scope,
    domain: &'static [u8],
    key: &[u8],
    digest: Hash64,
    signature: &[u8],
    verify: impl FnOnce() -> bool,
) -> Verification {
    if let Ok(guard) = slot.try_lock() {
        if guard.as_ref().is_some_and(|e| {
            e.scope == scope && e.domain == domain && e.digest == digest && e.key.as_ref() == key && e.signature.as_ref() == signature
        }) {
            return Verification::Reused;
        }
    }
    if !verify() {
        return Verification::Invalid;
    }
    if let Ok(mut guard) = slot.try_lock() {
        // Release the evicted witness before allocating either replacement.
        drop(guard.take());
        *guard = Some(Success { scope, domain, key: key.into(), digest, signature: signature.into() });
    }
    Verification::Verified
}
pub(crate) fn cached(
    scope: Scope,
    domain: &'static [u8],
    key: &[u8],
    digest: Hash64,
    signature: &[u8],
    verify: impl FnOnce() -> bool,
) -> Verification {
    let bytes = digest.as_byte_slice();
    let index = usize::from(u16::from_be_bytes([bytes[0], bytes[1]]));
    let (slot, limit) = if matches!(scope, Scope::EvmAccountV1 { both: true, .. }) {
        (&DUAL_CACHE[index % DUAL_SLOTS], MAX_DUAL)
    } else {
        (&CACHE[index % SLOTS], MAX_SMALL)
    };
    if key.len().checked_add(signature.len()).is_none_or(|n| n > limit) {
        return if verify() { Verification::Verified } else { Verification::Invalid };
    }
    check(slot, scope, domain, key, digest, signature, verify)
}
pub fn verify_input(genesis: Hash64, key: &[u8], digest: Hash64, signature: &[u8]) -> Verification {
    if key.len() != 2592 || signature.len() != 4627 {
        return Verification::Invalid;
    }
    cached(Scope::MarketMlDsa87V1(genesis), ML_DOMAIN, key, digest, signature, || {
        crate::verify(crate::SignaturePolicy::MlDsa87, key, signature, digest.as_byte_slice(), ML_DOMAIN)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_success_is_bound_to_both_policy_and_full_chain_scope() {
        let h = Hash64::from_u64_word;
        let slot = Mutex::new(None);
        let verify = |genesis, chain, generation, both, ok| {
            let scope = Scope::EvmAccountV1 { genesis, chain, generation, both };
            check(&slot, scope, b"evm", b"keys", h(7), b"signature", || ok)
        };
        assert_eq!(verify(h(1), 2, 3, false, true), Verification::Verified);
        assert_eq!(verify(h(1), 2, 3, true, false), Verification::Invalid);
        assert_eq!(verify(h(1), 2, 3, true, true), Verification::Verified);
        assert_eq!(verify(h(1), 2, 3, true, false), Verification::Reused);
        for args in [(h(4), 2, 3, true), (h(1), 4, 3, true), (h(1), 2, 4, true), (h(1), 2, 3, false)] {
            assert_eq!(verify(args.0, args.1, args.2, args.3, false), Verification::Invalid);
        }
    }

    #[test]
    fn oversized_local_cache_entry_still_executes_the_verifier_each_time() {
        let scope = Scope::MarketMlDsa87V1(Hash64::default());
        let key = vec![0; MAX_SMALL + 1];
        let call = |ok| cached(scope, b"test", &key, Hash64::default(), b"", || ok);
        assert_eq!(call(true), Verification::Verified);
        assert_eq!(call(false), Verification::Invalid);
    }

    #[test]
    fn full_identity_success_only_and_cold_restart() {
        let h = Hash64::from_u64_word;
        let scope = Scope::MarketMlDsa87V1(h(4));
        let slot = Mutex::new(None);
        let call = |s, d, k, m, sig, ok| check(&slot, s, d, k, m, sig, || ok);
        assert_eq!(call(scope, b"d", b"k", h(1), b"s", false), Verification::Invalid);
        assert_eq!(call(scope, b"d", b"k", h(1), b"s", true), Verification::Verified);
        assert_eq!(call(scope, b"d", b"k", h(1), b"s", false), Verification::Reused);
        assert!(!call(Scope::MarketMlDsa87V1(h(5)), b"d", b"k", h(1), b"s", false).valid());
        assert!(!call(scope, b"e", b"k", h(1), b"s", false).valid());
        assert!(!call(scope, b"d", b"q", h(1), b"s", false).valid());
        assert!(!call(scope, b"d", b"k", h(2), b"s", false).valid());
        assert!(!call(scope, b"d", b"k", h(1), b"t", false).valid());
        *slot.lock().unwrap() = None;
        assert!(!call(scope, b"d", b"k", h(1), b"s", false).valid());
    }
}
