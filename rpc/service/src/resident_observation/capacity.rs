//! One selected market replay, optionally paired with the permit budget
//! of one exact Claim. Never fall back to a different branch or a live-only list.
use super::{ConsensusApi, Params, Value, bad, pending};
use kaspa_rpc_core::market_capacity::{Observation, Query, document};
use std::io::{self, ErrorKind};

fn sample(api: &dyn ConsensusApi, daa: u64, q: Query) -> io::Result<Observation> {
    let first @ (generation, tip, prefix) = api.palw_order_publication_v1()?;
    if tip != q.tip {
        return Err(pending("market publication moved"));
    }
    let result = (|| {
        let capacity = api.palw_market_capacity_v1(first)?;
        if capacity.checkpoint.block != prefix {
            return Err(bad("different protected market checkpoint"));
        }
        let budget = match q.claim {
            Some(claim) => {
                let (at, b) = api.palw_exec_tx_budget(tip, claim)?;
                if at != daa {
                    return Err(bad("different market permit observation"));
                }
                b
            }
            None => None,
        };
        Ok(Observation::Observed { generation, capacity, budget })
    })();
    if api.palw_order_publication_v1()? != first {
        return Err(pending("market publication changed during replay"));
    }
    result
}

pub(super) fn observe(api: &dyn ConsensusApi, params: &Params, daa: u64, q: Query) -> io::Result<Value> {
    let observation = match sample(api, daa, q) {
        Ok(v) => v,
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::NotFound) => Observation::Pending,
        Err(e) if e.kind() == ErrorKind::InvalidData => Observation::SafetyStop,
        Err(e) => return Err(e),
    };
    document(params, daa, q, observation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        Hash64,
        palw_state_v2::moe3_order::provisional::{MarketCapacityV1, MarketCheckpointV1},
    };
    use std::sync::atomic::{AtomicU64, Ordering};
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    struct Reader(AtomicU64, bool);
    impl ConsensusApi for Reader {
        fn palw_order_publication_v1(&self) -> io::Result<(u64, Hash64, Hash64)> {
            Ok((self.0.fetch_add(u64::from(self.1), Ordering::Relaxed), h(1), h(2)))
        }
        fn palw_market_capacity_v1(&self, expected: (u64, Hash64, Hash64)) -> io::Result<MarketCapacityV1> {
            assert_eq!(expected, (7, h(1), h(2)));
            Ok(MarketCapacityV1 {
                checkpoint: MarketCheckpointV1 {
                    profile: h(5),
                    block: h(2),
                    state_root: h(3),
                    utxo_root: h(6),
                    evm_root: h(7),
                    accounting: h(8),
                },
                latest_root: h(4),
                suffix_blocks: 1,
                market_blocks: 0,
                orders: 0,
                cash_flows: 0,
                delta_bytes: 0,
                changed_keys: 0,
                disk_bytes: 0,
                peak_account_bucket: 0,
                peak_model_bucket: 0,
                carriers: None,
            })
        }
    }
    #[test]
    fn same_tip_republication_discards_the_complete_sample() {
        let q = Query { tip: h(1), claim: None };
        assert!(matches!(sample(&Reader(AtomicU64::new(7), false), 3, q), Ok(Observation::Observed { generation: 7, .. })));
        assert!(matches!(sample(&Reader(AtomicU64::new(7),true),3,q),Err(e) if e.kind()==ErrorKind::WouldBlock));
    }
}
