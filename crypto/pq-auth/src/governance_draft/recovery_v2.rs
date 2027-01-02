//! Independent vote domains for the isolated multi-block transport. A vote
//! authenticates one seat, while selected-history accounting decides quorum.
use super::{Authority, EmergencyPlan, FrozenDecision, Rejection, SignaturePolicy, verify};
use kaspa_hashes::{Hash64, blake2b_512_keyed};

pub const SIGNATURE_BYTES: usize = fips205::slh_dsa_shake_256s::SIG_LEN;
pub const FREEZE_DOMAIN: &[u8] = b"MISAKA/isolated/recovery-v2/freeze/yes";
pub const ACTIVATE_DOMAIN: &[u8] = b"MISAKA/isolated/recovery-v2/activate/yes";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ballot {
    id: Hash64,
    domain: &'static [u8],
}
impl Ballot {
    pub fn new(decision: &FrozenDecision<'_>, plan: &EmergencyPlan, enrolled: Hash64, daa: u64) -> Result<Self, Rejection> {
        decision.check_window(daa)?;
        let (body, _, _) = decision.transcript()?;
        let domain = match decision.authority {
            Authority::FreezeMlDsa87 { plan: declared }
                if declared == enrolled
                    && plan.commitment(decision)? == enrolled
                    && plan.frozen_policy != plan.successor_policy
                    && ![plan.frozen_policy, plan.successor_policy].contains(&decision.prior_policy) =>
            {
                FREEZE_DOMAIN
            }
            Authority::ActivateRecovery { plan: declared, successor_policy, successor_descriptor, .. }
                if declared == enrolled
                    && decision.prior_policy == plan.frozen_policy
                    && successor_policy == plan.successor_policy
                    && successor_descriptor == plan.successor_descriptor =>
            {
                ACTIVATE_DOMAIN
            }
            _ => return Err(Rejection::WrongRecoveryContext),
        };
        if decision.minimum_notice < plan.minimum_notice {
            return Err(Rejection::WrongRecoveryContext);
        }
        Ok(Self { id: blake2b_512_keyed(domain, body.as_byte_slice()), domain })
    }

    pub fn id(self) -> Hash64 {
        self.id
    }

    pub fn domain(self) -> &'static [u8] {
        self.domain
    }

    pub fn verify_seat(self, decision: &FrozenDecision<'_>, seat: u8, signature: &[u8]) -> bool {
        // Rebind the input roster to the transcript even for direct callers.
        let Ok((body, _, _)) = decision.transcript() else { return false };
        let domain = match decision.authority {
            Authority::FreezeMlDsa87 { .. } => FREEZE_DOMAIN,
            Authority::ActivateRecovery { .. } => ACTIVATE_DOMAIN,
            _ => return false,
        };
        if self.domain != domain || self.id != blake2b_512_keyed(domain, body.as_byte_slice()) {
            return false;
        }
        decision.roster.get(usize::from(seat)).is_some_and(|operator| {
            verify(SignaturePolicy::SlhDsaShake256s, operator.keys, signature, self.id.as_byte_slice(), domain)
        })
    }
}
