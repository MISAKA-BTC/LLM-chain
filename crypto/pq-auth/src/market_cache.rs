//! Process-local successful cryptographic checks. Never cache a transaction
//! verdict. Cache contents cannot be supplied by a caller or a checkpoint.
use kaspa_hashes::Hash64;
use std::sync::{LazyLock, Mutex};
const SLOTS: usize = 256;
const ML_DOMAIN: &[u8] = b"kaspa-pq-v2/tx/mldsa87";
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Scope {
    MarketMlDsa87V1(Hash64),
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
    check(&CACHE[usize::from(digest.as_byte_slice()[0])], scope, domain, key, digest, signature, verify)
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
