//! TX-09 producer timestamps. A generated candidate may still lose its parent,
//! fail publication or never be selected. Join by full hash on the observed chain.
use kaspa_consensus_core::{BlockHash, header::Header, palw_state_v2::exec_carrier::PlannedPermit};
use misaka_palw_remote::host_monotonic_ns as monotonic_ns;
use std::sync::LazyLock;

static ENABLED: LazyLock<bool> = LazyLock::new(|| std::env::var("MISAKA_TX09_GENERATED").as_deref() == Ok("1"));

/// Keep diagnostic probes out of TX09_GENERATED. A probe is not evidence
/// of a signature, a submission, a selected block or a settled trade.
pub(crate) fn exec_poll(sample: impl FnOnce() -> serde_json::Value) {
    if !*ENABLED {
        return;
    }
    let Some(ns) = monotonic_ns() else {
        kaspa_core::warn!("TX09_CLOCK_UNAVAILABLE realtime EXEC poll");
        return;
    };
    let mut row = sample();
    row["ns"] = ns.into();
    kaspa_core::info!("TX09_EXEC_POLL {row}");
}

pub(crate) fn record(header: &Header, kind: &str, plan: Option<&PlannedPermit>) {
    if !*ENABLED {
        return;
    }
    let Some(ns) = monotonic_ns() else {
        kaspa_core::warn!("TX09_CLOCK_UNAVAILABLE block={}", header.hash);
        return;
    };
    let permit = plan.map(|p| (p.work, p.slot, p.signed_round, p.index));
    kaspa_core::info!("TX09_GENERATED {}", event(header.hash, header.pow_algo_id, kind, ns, permit));
}

fn event(block: BlockHash, algo: u8, kind: &str, ns: u64, permit: Option<(BlockHash, u64, u64, u16)>) -> serde_json::Value {
    let mut row = serde_json::json!({"block": block.to_string(), "ns": ns, "algo": algo, "kind": kind});
    if let Some((work, slot, round, index)) = permit {
        // TX budget children identify the source by their first 62 bytes.
        // The last two bytes are the child ordinal, distinct from the lane index.
        row["work"] = work.to_string().into();
        row["slot"] = slot.into();
        row["round"] = round.into();
        row["permitIndex"] = index.into();
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn tx09_host_clock_is_monotonic() {
        let before = monotonic_ns().unwrap();
        assert!(before > 0 && monotonic_ns().unwrap() >= before);
    }

    #[test]
    fn tx09_generation_keeps_full_hashes_integer_time_and_permit_coordinates() {
        let block = BlockHash::from_bytes([0xab; 64]);
        let work = BlockHash::from_bytes([0xcd; 64]);
        let ns = (1u64 << 54) + 1;
        let row = event(block, 10, "execTx", ns, Some((work, 77, 21, 4)));
        assert_eq!(
            row,
            serde_json::json!({
                "block": "ab".repeat(64), "ns": ns, "algo": 10, "kind": "execTx",
                "work": "cd".repeat(64), "slot": 77, "round": 21, "permitIndex": 4
            })
        );
        for (algo, kind) in [(6, "palw"), (9, "palw"), (8, "heartbeat"), (7, "receipt"), (10, "slice"), (10, "round")] {
            let plain = event(block, algo, kind, ns, None);
            assert_eq!(plain, serde_json::json!({"block": "ab".repeat(64), "ns": ns, "algo": algo, "kind": kind}));
        }
    }
}
