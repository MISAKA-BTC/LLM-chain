//! A recovery eligibility rule shared by native history and production.
//! Neither the producer's mempool nor a local clock determines admissibility.
use super::VirtualStateProcessor;
use crate::model::stores::{ghostdag::GhostdagStoreReader, headers::HeaderStoreReader};
use kaspa_consensus_core::{
    BlockHash, errors::block::RuleError, palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
    palw_state_v2::exec_carrier::LookupError, palw_tx_profile::{RecoveryPolicy, is_recovery},
    palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy,
};

#[derive(Clone, Copy)]
struct RecoveryPoint {
    daa: u64,
    blue: u64,
    algo: u8,
    stamp: u64,
}

// Only the v7 contract uses this stricter reader. The supplied prefix is
// the authenticated RateClock of the selected parent, never the proposed
// timestamp. Every admitted recovery must itself advance that prefix.
// A local failure must not classify a peer's block as invalid.
fn market_floor(
    parent: BlockHash,
    genesis: BlockHash,
    activation: u64,
    daa: u64,
    origin: u64,
    elapsed: u64,
    mut read: impl FnMut(BlockHash) -> Result<RecoveryPoint, LookupError>,
    mut predecessor: impl FnMut(BlockHash) -> Result<BlockHash, LookupError>,
) -> Result<u64, LookupError> {
    let missing = || LookupError::Local(HistoryUnavailable);
    let prefix = origin.checked_add(elapsed).ok_or_else(missing)?;
    let policy = RecoveryPolicy::T13_MARKET_1;
    let mut cursor = parent;
    let mut newer: Option<RecoveryPoint> = None;
    policy.earliest(prefix, || {
        // Lazy walk. At most four inspected positions and three links.
        if newer.is_some() {
            cursor = predecessor(cursor)?;
        }
        if cursor == genesis {
            return Ok(None);
        }
        let point = read(cursor)?;
        if point.daa > daa || newer.is_some_and(|n| point.daa > n.daa || point.blue >= n.blue) {
            return Err(missing());
        }
        if point.daa < activation || !is_recovery(point.algo) {
            return Ok(None);
        }
        if point.stamp < origin || match newer {
            None => point.stamp != prefix,
            Some(n) => n.stamp.checked_sub(point.stamp).is_none_or(|gap| gap < policy.interval_ms),
        } {
            return Err(missing());
        }
        newer = Some(point);
        Ok(Some(point.stamp))
    })?.ok_or_else(missing)
}

impl VirtualStateProcessor {
    pub(crate) fn tx_recovery_earliest(
        &self,
        parent: BlockHash,
        daa: u64,
        policy: &SchedulePolicy,
        elapsed: u64,
    ) -> Result<u64, LookupError> {
        let params = &self.native_redemption_params_v33;
        let Some(profile) = params.palw_tx_profile_at(daa) else { return Ok(0) };
        if !profile.matches_schedule(policy) {
            return Err(LookupError::Invalid("recovery profile mismatch"));
        }
        if profile.t13_market_1.is_some() {
            let missing = |_| LookupError::Local(HistoryUnavailable);
            let view = self.palw_historical_view_capture_v1().map_err(missing)?;
            let floor = market_floor(
                parent, params.genesis.hash, profile.activation_daa, daa, policy.rate_clock.origin_ms(), elapsed,
                |cursor| {
                    let header = self.headers_store.get_header(cursor).map_err(|_| LookupError::Local(HistoryUnavailable))?;
                    super::gc2_history_checked_v1::check_history_header_v1(&header, cursor).map_err(missing)?;
                    Ok(RecoveryPoint {
                        daa: header.daa_score, blue: header.blue_score, algo: header.pow_algo_id, stamp: header.timestamp,
                    })
                },
                // Follow the accepted SecurityParent, including when the
                // physical DAG's local selected parent is different.
                |cursor| self.gc2_security_parent_inner_checked_v1(cursor).map_err(missing),
            );
            self.check_palw_historical_capture_v1(&view).map_err(missing)?;
            return floor;
        }
        let prefix = policy.rate_clock.origin_ms().checked_add(elapsed).ok_or(LookupError::Invalid("recovery origin overflow"))?;
        let mut cursor = parent;
        let mut first = true;
        profile
            .recovery
            .earliest(prefix, || {
                if !first {
                    // Lazy traversal avoids reading an extra parent at the history bound.
                    cursor = if params.isolated_gc2_profile_at(daa).is_some_and(|p| p.exec_annex_at(daa)) {
                        self.gc2_security_parent_inner_checked_v1(cursor).map_err(|_| LookupError::Local(HistoryUnavailable))?
                    } else {
                        self.ghostdag_store.get_selected_parent(cursor).map_err(|_| LookupError::Local(HistoryUnavailable))?
                    };
                }
                first = false;
                if cursor == params.genesis.hash {
                    return Ok(None);
                }
                let h = self.headers_store.get_header(cursor).map_err(|_| LookupError::Local(HistoryUnavailable))?;
                Ok::<_, LookupError>((h.daa_score >= profile.activation_daa && is_recovery(h.pow_algo_id)).then_some(h.timestamp))
            })?
            .ok_or(LookupError::Invalid("invalid recovery policy or timestamp overflow"))
    }

    pub(super) fn tx_template_time_error(error: LookupError) -> RuleError {
        match error {
            LookupError::Invalid(reason) => RuleError::BadPalwCommitmentShape(reason.into()),
            LookupError::Local(fault) => RuleError::LocalNativeStateContextUnavailable(fault),
        }
    }

    pub(super) fn tx_template_recovery_floor(&self, parent: BlockHash, daa: u64) -> Result<u64, RuleError> {
        if self.native_redemption_params_v33.palw_tx_profile_at(daa).is_none() {
            return Ok(0);
        }
        let policy =
            self.exec_schedule_policy_at(daa).ok_or_else(|| RuleError::BadPalwCommitmentShape("missing recovery schedule".into()))?;
        let elapsed = self.exec_rate_clock_ms(parent, &policy).map_err(Self::tx_template_time_error)?;
        self.tx_recovery_earliest(parent, daa, &policy, elapsed).map_err(Self::tx_template_time_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::pow_layer0::{
        POW_ALGO_ID_KHEAVYHASH as BASE, POW_ALGO_ID_HEARTBEAT_V1 as HEARTBEAT, POW_ALGO_ID_PALW_ROUND_V1 as EXEC,
    };

    const ORIGIN: u64 = 10_000;
    const NOW: u64 = 1_000_000;

    fn point(i: u64, algo: u8) -> RecoveryPoint {
        RecoveryPoint { daa: 23, blue: 90 - i, algo, stamp: NOW - i * 120_000 }
    }

    fn floor(history: &[RecoveryPoint]) -> Result<u64, LookupError> {
        let mut next = history.iter().copied();
        let mut links = 0;
        let result = market_floor(
            BlockHash::from_u64_word(1), BlockHash::default(), 23, 23, ORIGIN, NOW - ORIGIN,
            |_| next.next().ok_or(LookupError::Local(HistoryUnavailable)),
            |_| {
                links += 1;
                assert!(links <= 3);
                Ok(BlockHash::from_u64_word(links + 1))
            },
        );
        result
    }

    #[test]
    fn market_recovers_on_one_clock_for_mixed_base_and_heartbeat_at_the_same_daa() {
        let mut chain = Vec::new();
        for i in 0..4 {
            chain.push(point(i, EXEC));
            assert_eq!(floor(&chain).unwrap(), NOW + 120_000);
            chain.pop();
            chain.push(point(i, if i % 2 == 0 { BASE } else { HEARTBEAT }));
        }
        assert_eq!(floor(&chain).unwrap(), NOW + 180_000);
        chain[3].stamp -= 59_999;
        assert_eq!(floor(&chain).unwrap(), NOW + 180_000);
        chain[3].stamp -= 1;
        assert_eq!(floor(&chain).unwrap(), NOW + 120_000);
        chain[3].stamp += 60_000;
        chain[3].daa -= 1;
        assert_eq!(floor(&chain).unwrap(), NOW + 120_000);
    }

    #[test]
    fn recovery_holds_incomplete_or_incoherent_history_without_resetting_the_burst() {
        let parent = point(0, HEARTBEAT);
        let older = point(1, BASE);
        for bad in [
            RecoveryPoint { stamp: NOW + 1, ..older },
            RecoveryPoint { stamp: older.stamp + 1, ..older },
            RecoveryPoint { blue: parent.blue, ..older },
            RecoveryPoint { daa: parent.daa + 1, ..older },
        ] {
            assert!(matches!(floor(&[parent, bad, point(2, EXEC)]), Err(LookupError::Local(_))));
        }
        assert!(matches!(floor(&[parent, older]), Err(LookupError::Local(_))));
        assert!(matches!(floor(&[RecoveryPoint { stamp: NOW - 1, ..parent }, point(1, EXEC)]), Err(LookupError::Local(_))));
        let h = BlockHash::from_u64_word(1);
        for (origin, elapsed) in [(1, u64::MAX), (0, u64::MAX - 119_999)] {
            assert!(matches!(market_floor(h, h, 0, 0, origin, elapsed, |_| unreachable!(), |_| unreachable!()),
                Err(LookupError::Local(_))));
        }
        assert_eq!(market_floor(h, h, 0, 0, 0, 0, |_| unreachable!(), |_| unreachable!()).unwrap(), 120_000);
        assert!(matches!(market_floor(h, BlockHash::default(), 23, 23, ORIGIN, NOW - ORIGIN,
            |_| Ok(parent), |_| Err(LookupError::Local(HistoryUnavailable))), Err(LookupError::Local(_))));
    }
}
