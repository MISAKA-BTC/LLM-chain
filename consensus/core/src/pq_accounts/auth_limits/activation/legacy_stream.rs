//! Compatibility check for legacy PQ envelopes, never an unsigned
//! execution permit. Gas-pool v2 can discard state after a child ran
//! without debiting the pool. In both versions even a skipped candidate
//! retains its authorization reservation.
use super::{Params, legacy_f003_usage_bound};
use crate::{
    evm::{EvmExecutionPayload, MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK, MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK},
    pq_accounts::auth_limits::{BLOCK_MAX, F003_BLOCK_MAX, Scheme, Usage, dual},
};

const OVERFLOW: &str = "legacy EVM authorization stream bound overflow";

// The selected parent is already in the ordinary merge limit. Rounds
// have an independent allowance, including before the no-payload fence.
// GC2 uses an alternative order bounded by HistoryLimits, annex included.
// The accepting block also has its own source admission reservation.
fn source_count(ordinary: u64, rounds: u64, gc2: u64) -> Result<u64, &'static str> {
    ordinary.checked_add(rounds).and_then(|n| n.max(gc2).checked_add(1)).ok_or(OVERFLOW)
}

// Borsh length, magic, Genesis, chain, owner, generation, sender,
// nonce/expiry, CALL tag, destination, value, gas, fees, calldata length.
// EVM2 adds the schedule and key generation. V1 sends both public
// keys even for ML-only. No signed fields are appended to either form.
const V1: u64 = 4 + 8 + 64 + 8 + 64 + 8 + 20 + 16 + 1 + 20 + 32 + 8 + 32 + 4;
const V2: u64 = V1 + 12 + 8;

fn payload_bound() -> Result<(u64, Usage), &'static str> {
    let empty = borsh::object_length(&EvmExecutionPayload::default()).map_err(|_| OVERFLOW)?;
    let room = MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK.checked_sub(empty).ok_or(OVERFLOW)? as u64;
    let ml = Scheme::MlDsa87.cost();
    let falcon = Scheme::Falcon512.cost();
    let mut rows = 0;
    let mut outer = Usage::default();
    for (width, price) in [(V1 + 64 + ml.auth_bytes, ml), (V1 + dual().auth_bytes, dual()), (V2 + falcon.auth_bytes, falcon)] {
        // For each axis the highest cost per wire byte bounds every mix.
        // Multiply before dividing so fractional contributions from
        // different rows cannot be rounded away.
        let scaled = price.times(room).map_err(|_| OVERFLOW)?;
        rows = rows.max(room / width);
        outer.checks = outer.checks.max(scaled.checks / width);
        outer.auth_bytes = outer.auth_bytes.max(scaled.auth_bytes / width);
        outer.units = outer.units.max(scaled.units / width);
    }
    Ok((rows, outer))
}

// Give EACH row its full individual gas domain regardless of refunds,
// shared senders, nonces or the eventual acceptance bit. Keep F003 as
// a subset of the shared reservation, never a second debit.
fn stream_bound(sources: u64) -> Result<(Usage, Usage), &'static str> {
    let (rows, outer) = payload_bound()?;
    let count = sources.checked_mul(rows).ok_or(OVERFLOW)?;
    let f003 = legacy_f003_usage_bound(MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK)?.times(count).map_err(|_| OVERFLOW)?;
    let all = outer.times(sources).and_then(|cost| cost.add_checked(f003)).map_err(|_| OVERFLOW)?;
    Ok((all, f003))
}

pub(super) fn capacity(params: &Params) -> Result<(), &'static str> {
    let sources = source_count(
        params.mergeset_size_limit_history().upper_bound(),
        params.palw_execution_lane_fence().map_or(0, |lane| lane.max_per_mergeset),
        params.isolated_gc2_profile().map_or(0, |profile| u64::from(profile.manifest().history.max_merge_groups)),
    )?;
    let (all, f003) = stream_bound(sources)?;
    if !f003.fits(F003_BLOCK_MAX) {
        return Err("legacy F003 accepted stream including skipped candidates cannot be guaranteed within its block allowance");
    }
    if !all.fits(BLOCK_MAX) {
        return Err("legacy PQ outer and internal authorization stream cannot be guaranteed within the shared block allowance");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_payload_bound_matches_each_layout_and_the_last_fitting_falcon() {
        use crate::pq_accounts::auth_limits::evm_static;
        let (rows, outer) = payload_bound().unwrap();
        for (v2, tail, cost) in [
            (false, 2656 + 4627, Scheme::MlDsa87.cost()),
            (false, 2656 + 4627 + 29792, dual()),
            (true, 897 + 666, Scheme::Falcon512.cost()),
        ] {
            let mut raw = if v2 { b"LMC-EVM2".to_vec() } else { b"LMC-EVM1".to_vec() };
            raw.resize(if v2 { 208 } else { 188 }, 0);
            raw.push(1);
            raw.extend([0; 20 + 32]);
            raw.extend(MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK.to_be_bytes());
            raw.resize(raw.len() + 32 + 4 + tail, 0);
            assert_eq!(evm_static(&raw).unwrap().0, cost);
            assert_eq!((raw.len() + 4 - tail) as u64, if v2 { V2 } else { V1 });
            let mut payload = EvmExecutionPayload::default();
            let n = (MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK - payload.payload_bytes().len()) / (raw.len() + 4);
            payload.transactions = vec![raw.clone(); n];
            assert!(payload.payload_bytes().len() <= MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK);
            assert!(cost.times(n as u64).unwrap().fits(outer));
            assert_eq!(rows == n as u64, v2);
            payload.transactions.push(raw);
            assert!(payload.payload_bytes().len() > MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK);
        }
    }

    #[test]
    fn skipped_work_is_bounded_by_all_source_payloads_not_remaining_gas() {
        assert_eq!(source_count(180, 120, 64), Ok(301));
        assert_eq!(source_count(180, 120, 512), Ok(513));
        assert!(source_count(u64::MAX, 1, 0).is_err());
        assert!(source_count(1, 0, u64::MAX).is_err());
        let (all, f003) = stream_bound(1).unwrap();
        let (rows, outer) = payload_bound().unwrap();
        assert_eq!(rows, 70);
        let single = legacy_f003_usage_bound(30_000_000).unwrap();
        assert_eq!(f003, single.times(rows).unwrap());
        assert_eq!(all, outer.add_checked(f003).unwrap());
        assert!(!f003.fits(F003_BLOCK_MAX));
        assert!(!all.fits(BLOCK_MAX));
        // Refunded or unspent execution gas cannot contract the suffix.
        let (both, calls) = stream_bound(2).unwrap();
        assert_eq!(both, all.times(2).unwrap());
        assert_eq!(calls, f003.times(2).unwrap());
        assert!(stream_bound(u64::MAX).is_err());
        assert!(stream_bound(u64::MAX / rows).is_err());
        assert!(capacity(&crate::config::params::MAINNET_PARAMS).unwrap_err().contains("skipped"));
    }
}
