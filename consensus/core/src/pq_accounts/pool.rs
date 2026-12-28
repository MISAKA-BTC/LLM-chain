//! Ephemeral evidence for rechecking already authenticated immutable pool bytes.
//! No persisted authority or alternate execution path.
use super::{AccountPolicy, FalconSchedule, Hash64, SpendContext};
pub use misaka_pq_auth::evm::claimed_nonce_and_deadline;
use misaka_pq_auth::evm::falcon512::Binding;

pub struct View {
    pub generation: u64,
    pub import_epoch: u64,
    pub tip: Hash64,
    pub daa: u64,
    /// In caller order. Missing or inactive owners cannot authorize a spend.
    pub contexts: Vec<Option<SpendContext>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Permit {
    genesis: Hash64,
    chain: u64,
    sender: [u8; 20],
    policy: AccountPolicy,
    falcon: Option<(FalconSchedule, Binding)>,
    expires: u64,
}

impl Permit {
    /// Compare only the suite actually required at execution. Pre-registration
    /// must not evict a still-valid dual or pre-cut spend.
    pub fn for_context(ctx: &SpendContext, raw: &[u8]) -> Option<Self> {
        let (_, expires) = claimed_nonce_and_deadline(raw)?;
        if !ctx.normal_active || ctx.daa > expires {
            return None;
        }
        let falcon = match ctx.falcon {
            Some(s) if ctx.daa >= s.spend_from && !ctx.policy.require_both_for_spend => Some((s, ctx.falcon_key?)),
            _ => None,
        };
        Some(Self { genesis: ctx.genesis, chain: ctx.chain_id, sender: ctx.sender, policy: ctx.policy, falcon, expires })
    }

    pub fn binding(self) -> (Hash64, [u8; 20]) {
        (self.policy.owner, self.sender)
    }

    pub fn competes_with(self, incoming: Self, daa: u64) -> bool {
        self.expires >= daa && Self { expires: incoming.expires, ..self } == incoming
    }

    pub fn still_valid(self, ctx: &SpendContext, raw: &[u8]) -> bool {
        Self::for_context(ctx, raw) == Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (SpendContext, Vec<u8>) {
        let h = Hash64::from_u64_word;
        let ctx = SpendContext {
            genesis: h(1),
            chain_id: 9,
            daa: 11,
            sender: [4; 20],
            policy: AccountPolicy { owner: h(2), generation: 5, key_commitment: h(3), require_both_for_spend: false },
            normal_active: true,
            falcon: Some(FalconSchedule { genesis: h(1), generation: 2, suite: 42, register_from: 5, spend_from: 10 }),
            falcon_key: Some(Binding { generation: 6, key_digest: h(7) }),
        };
        // Only metadata is exercised. This prefix cannot pass authorization.
        let mut raw = b"LMC-EVM2".to_vec();
        raw.resize(192, 0);
        raw.extend(37u64.to_be_bytes());
        raw.extend(12u64.to_be_bytes());
        (ctx, raw)
    }

    #[test]
    fn permit_distinguishes_key_replacement_on_a_sibling_at_the_same_generation() {
        let (mut ctx, raw) = fixture();
        let p = Permit::for_context(&ctx, &raw).unwrap();
        ctx.falcon_key.as_mut().unwrap().key_digest = Hash64::from_u64_word(8);
        assert!(!p.still_valid(&ctx, &raw));
        ctx.falcon_key = None;
        assert!(Permit::for_context(&ctx, &raw).is_none());
        ctx.policy.require_both_for_spend = true;
        assert!(!p.still_valid(&ctx, &raw));
    }

    #[test]
    fn permit_tracks_cut_freeze_genesis_and_inclusive_expiry() {
        let (mut ctx, raw) = fixture();
        let p = Permit::for_context(&ctx, &raw).unwrap();
        assert_eq!(claimed_nonce_and_deadline(&raw), Some((37, 12)));
        ctx.daa = 9;
        assert!(!p.still_valid(&ctx, &raw));
        ctx.daa = 12;
        assert!(p.still_valid(&ctx, &raw));
        ctx.daa = 13;
        assert!(!p.still_valid(&ctx, &raw));
        ctx.daa = 10;
        ctx.normal_active = false;
        assert!(!p.still_valid(&ctx, &raw));
        ctx.normal_active = true;
        ctx.genesis = Hash64::from_u64_word(8);
        assert!(!p.still_valid(&ctx, &raw));
        assert!(Permit::for_context(&ctx, &raw[..207]).is_none());
    }
}
