//! RFC-0014..0020. No implicit activation or public defaults. The existing
//! SCHEDULE purpose domain commits to the entire comparison configuration.
use crate::{
    Hash64,
    palw_state_v2::moe3_order::provisional::MarketLimitsV1,
    palw_unified_carrier_and_eligibility_v1::schedule::{NativeRateClockPolicy, SchedulePolicy, allocation::tx_policy_id},
    pow_layer0::*,
};
use sha3::{Digest, Sha3_512};

mod market_1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TxProfile {
    pub activation_daa: u64,
    pub permits: u16,
    /// Only the issuance point of revocable TX rights changes.
    pub provisional: bool,
    pub market: MarketLimitsV1,
    pub recovery: RecoveryPolicy,
    /// RFC-0016 §11.7.1. The TX purpose commits to the network, Genesis
    /// and canonical listing profile. Absence preserves the old contract.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t13_market_1: Option<Hash64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_lock: Option<crate::market_external_v1::LockPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_payout: Option<crate::market_external_v2::PayoutPolicy>,
}

// Tags 0 and 1 are the original Borsh Option<LockPolicy> encoding.
// Tag 2 is unambiguous even when a TxProfile is embedded in a larger row.
#[derive(borsh::BorshSerialize, borsh::BorshDeserialize)]
enum ExitTerms {
    None,
    Receipt(crate::market_external_v1::LockPolicy),
    Payout(crate::market_external_v2::PayoutPolicy),
    // Tags 3 and 4 opt in explicitly. The legacy receipt has no T13 form.
    Market1(Hash64),
    Market1Payout(Hash64, crate::market_external_v2::PayoutPolicy),
}

impl borsh::BorshSerialize for TxProfile {
    fn serialize<W: std::io::Write>(&self, writer: &mut W) -> std::io::Result<()> {
        let exit = match (self.t13_market_1, self.external_lock, self.external_payout) {
            (None, None, None) => ExitTerms::None,
            (None, Some(policy), None) => ExitTerms::Receipt(policy),
            (None, None, Some(policy)) => ExitTerms::Payout(policy),
            (Some(id), None, None) => ExitTerms::Market1(id),
            (Some(id), None, Some(policy)) => ExitTerms::Market1Payout(id, policy),
            _ => return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "mixed market exit versions")),
        };
        borsh::BorshSerialize::serialize(
            &(self.activation_daa, self.permits, self.provisional, self.market, self.recovery, exit),
            writer,
        )
    }
}

impl borsh::BorshDeserialize for TxProfile {
    fn deserialize_reader<R: std::io::Read>(reader: &mut R) -> std::io::Result<Self> {
        let (activation_daa, permits, provisional, market, recovery, exit) = borsh::BorshDeserialize::deserialize_reader(reader)?;
        let (t13_market_1, external_lock, external_payout) = match exit {
            ExitTerms::None => (None, None, None),
            ExitTerms::Receipt(policy) => (None, Some(policy), None),
            ExitTerms::Payout(policy) => (None, None, Some(policy)),
            ExitTerms::Market1(id) => (Some(id), None, None),
            ExitTerms::Market1Payout(id, policy) => (Some(id), None, Some(policy)),
        };
        Ok(Self { activation_daa, permits, provisional, market, recovery, t13_market_1, external_lock, external_payout })
    }
}

impl TxProfile {
    pub fn id(&self) -> Hash64 {
        if let Some(policy) = self.external_payout {
            return policy.profile_id();
        }
        self.external_lock.map_or_else(|| self.base_id(), |lock| lock.profile_id())
    }

    pub fn base_id(&self) -> Hash64 {
        if let Some(book_id) = self.t13_market_1 {
            return self.market_1_base_id(book_id);
        }
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/PALW/TX-PROFILE/v1")
                .chain_update(
                    borsh::to_vec(&(self.activation_daa, self.permits, self.provisional, self.market, self.recovery))
                        .expect("fixed-size TX policy"),
                )
                .finalize()
                .into(),
        )
    }
    pub fn valid(&self) -> bool {
        self.activation_daa != u64::MAX
            && tx_policy_id(self.permits, self.provisional).is_some()
            && self.market.valid()
            && self.recovery.valid()
            && self.t13_market_1.is_none_or(|id| self.valid_market_1_terms(id))
            && !(self.external_lock.is_some() && self.external_payout.is_some())
            && self.external_payout.is_none_or(|policy| {
                policy.valid()
                    && policy.activation_daa == self.activation_daa
                    && policy.tx_profile == self.base_id()
                    && policy.max_bytes <= self.market.max_disk_bytes
            })
            && self.external_lock.is_none_or(|lock| {
                lock.valid()
                    && lock.activation_daa == self.activation_daa
                    && lock.tx_profile == self.base_id()
                    && lock.max_bytes <= self.market.max_disk_bytes
            })
    }
    pub fn matches_schedule(&self, policy: &SchedulePolicy) -> bool {
        self.valid()
            && self.activation_daa == policy.activation_daa
            && self.id() == policy.purpose_domain
            && (self.t13_market_1.is_none() || Self::valid_market_1_calendar(policy))
            && matches!(policy.rate_clock, NativeRateClockPolicy::SelectedPrefixMonotonicV2 { .. })
            && tx_policy_id(self.permits, self.provisional) == Some(policy.allocation_policy)
    }
}

pub fn is_base(algo: u8) -> bool {
    matches!(algo, POW_ALGO_ID_KHEAVYHASH | POW_ALGO_ID_ARGON2ID | POW_ALGO_ID_BLAKE2B_SHA3)
}

pub fn is_recovery(algo: u8) -> bool {
    algo == POW_ALGO_ID_HEARTBEAT_V1 || is_base(algo)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryPolicy {
    pub idle_ms: u64,
    pub interval_ms: u64,
    pub burst_limit: u16,
    pub cooldown_ms: u64,
    /// Monitoring bound under the RFC's connectivity assumptions. A partition
    /// exceeding this bound must not permanently disable recovery.
    pub max_inactivity_ms: u64,
}

impl RecoveryPolicy {
    pub fn valid(&self) -> bool {
        self.idle_ms > 1000
            && self.interval_ms > 1000
            && (1..=64).contains(&self.burst_limit)
            && self.cooldown_ms > self.interval_ms.max(self.idle_ms)
            && self.max_inactivity_ms >= self.cooldown_ms
            && self.max_inactivity_ms < u64::MAX
    }
    /// Count BASE and heartbeat together. History is selected-parent first.
    /// A cooldown ends a burst. Read no more than burst_limit actual headers.
    pub fn earliest<E>(&self, prefix_ms: u64, mut previous: impl FnMut() -> Result<Option<u64>, E>) -> Result<Option<u64>, E> {
        if !self.valid() {
            return Ok(None);
        }
        let mut newer: Option<u64> = None;
        let mut count = 0;
        while count < self.burst_limit {
            let Some(stamp) = previous()? else { break };
            if newer.is_some_and(|n| n.saturating_sub(stamp) >= self.cooldown_ms) {
                break;
            }
            count += 1;
            newer = Some(stamp);
        }
        let delay = if count == 0 {
            self.idle_ms
        } else if count == self.burst_limit {
            self.cooldown_ms
        } else {
            self.interval_ms
        };
        Ok(prefix_ms.checked_add(delay))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const POLICY: RecoveryPolicy =
        RecoveryPolicy { idle_ms: 3000, interval_ms: 2000, burst_limit: 2, cooldown_ms: 7000, max_inactivity_ms: 10000 };
    #[test]
    fn recovery_shares_one_burst_and_reopens_after_cooldown() {
        let at = |history: &[u64]| {
            let mut it = history.iter().copied();
            POLICY.earliest(25000, || Ok::<_, ()>(it.next())).unwrap()
        };
        assert_eq!(at(&[]), Some(28000));
        assert_eq!(at(&[25000]), Some(27000));
        assert_eq!(at(&[25000, 18001]), Some(32000));
        assert_eq!(at(&[25000, 18000]), Some(27000));
        assert!(is_recovery(POW_ALGO_ID_HEARTBEAT_V1) && is_recovery(POW_ALGO_ID_KHEAVYHASH));
        assert!(!is_recovery(POW_ALGO_ID_PALW_ROUND_V1) && !is_recovery(POW_ALGO_ID_PALW_EXEC_V3));
    }
    #[test]
    fn bounded_history_is_fail_closed() {
        let mut reads = 0;
        assert_eq!(
            POLICY.earliest(8000, || {
                reads += 1;
                Ok::<_, ()>(Some(7000))
            }),
            Ok(Some(15000))
        );
        assert_eq!(reads, 2);
        assert_eq!(POLICY.earliest(1, || Err("missing")), Err("missing"));
        assert_eq!(POLICY.earliest(u64::MAX, || Ok::<_, ()>(None)), Ok(None));
        assert!(!RecoveryPolicy { burst_limit: 0, ..POLICY }.valid());
        assert!(!RecoveryPolicy { interval_ms: 1000, ..POLICY }.valid());
    }
}
