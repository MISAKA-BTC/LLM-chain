//! Compare the post-refill local filter with its former zip/filter/unzip implementation.
//! Neither path selects a winner or changes the reservation check.
use super::{defer_packet_rows, defer_service_rows};
use kaspa_consensus_core::{
    subnets::{SUBNETWORK_ID_NATIVE, SUBNETWORK_ID_PALW_LIFECYCLE},
    tx::{Transaction, TransactionId},
};
use std::{collections::BTreeSet, hint::black_box, time::Instant};

type Body = (Vec<Transaction>, Vec<u64>);

fn fixture(n: usize, stride: usize) -> (Body, BTreeSet<TransactionId>) {
    let mut candidates = BTreeSet::new();
    let body = (0..n)
        .map(|i| {
            let service = i % stride == 0;
            let subnet = if service { SUBNETWORK_ID_PALW_LIFECYCLE } else { SUBNETWORK_ID_NATIVE };
            let tx = Transaction::new(0, vec![], vec![], i as u64, subnet, 0, vec![]);
            if service {
                candidates.insert(tx.id());
            }
            (tx, 1000 + i as u64)
        })
        .unzip();
    (body, candidates)
}

fn previous((txs, fees): Body, candidates: &BTreeSet<TransactionId>, winner: Option<TransactionId>) -> Body {
    txs.into_iter().zip(fees).filter(|(tx, _)| !candidates.contains(&tx.id()) || Some(tx.id()) == winner).unzip()
}

#[test]
fn service_filter_preserves_order_fees_and_background_rejection() {
    for n in 0..=16 {
        for stride in [1, 2, 5, 32] {
            let ((mut txs, mut fees), candidates) = fixture(n, stride);
            if n > 0 {
                txs.push(txs[0].clone());
                fees.push(1);
            }
            for winner in std::iter::once(None).chain(candidates.iter().copied().map(Some)) {
                let mut body = (txs.clone(), fees.clone());
                let buffers = (body.0.as_ptr(), body.1.as_ptr());
                let expected = previous(body.clone(), &candidates, winner);
                defer_service_rows(&mut body.0, &mut body.1, &candidates, winner);
                assert_eq!(body, expected);
                if let Some(id) = winner {
                    // No room after computing the shared bandwidth of the surviving body.
                    defer_packet_rows(&mut body.0, &mut body.1, |tx| tx.id() == id);
                    let rejected: Body = expected.0.into_iter().zip(expected.1).filter(|(tx, _)| tx.id() != id).unzip();
                    assert_eq!(body, rejected);
                }
                assert_eq!((body.0.as_ptr(), body.1.as_ptr()), buffers);
            }
        }
    }
}

#[test]
#[ignore = "local timing comparison, run with --ignored --nocapture"]
fn service_filter_cost() {
    for stride in [1024, 16] {
        let (body, candidates) = fixture(1024, stride);
        let winner = candidates.first().copied();
        let mut nanos = [Vec::new(), Vec::new()];
        for round in 0..256 {
            for index in [round % 2, 1 - round % 2] {
                let mut input = black_box(body.clone());
                let start = Instant::now();
                if index == 0 {
                    input = previous(input, &candidates, winner);
                } else {
                    defer_service_rows(&mut input.0, &mut input.1, &candidates, winner);
                }
                black_box(&input);
                nanos[index].push(start.elapsed().as_nanos());
                assert_eq!(input.0.len(), 1025 - candidates.len());
            }
        }
        for (variant, values) in ["previous", "in_place"].into_iter().zip(&mut nanos) {
            values.sort_unstable();
            eprintln!(
                "service_filter variant={variant} rows=1024 candidates={} samples=256 p50_ns={} p95_ns={} p99_ns={}",
                candidates.len(),
                values[127],
                values[243],
                values[253]
            );
        }
    }
}

#[test]
fn annex_defers_only_book_actions_to_transaction_templates() {
    use kaspa_consensus_core::{Hash64, palw_state_v2::moe3_order::{Order, Side}};
    let h = Hash64::from_u64_word;
    let make = |side| {
        let order = Order { genesis: h(1), model: h(2), bond: None, deadline: 100, side };
        Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, order.payload())
    };
    let limit = make(Side::Limit { buy: true, period: 1, tick: 1, lots: 1, max_fee: 5, expires_ms: 100, nonce: 1 });
    let cancel = make(Side::Cancel { period: 1, target: limit.id(), nonce: 2 });
    let replace = make(Side::Replace {
        target: limit.id(), buy: true, period: 1, tick: 2, lots: 2, max_fee: 5, expires_ms: 100, nonce: 3,
    });
    for tx in [&limit, &cancel, &replace] {
        assert!(super::defer_book_order(tx, true, false));
        assert!(!super::defer_book_order(tx, true, true));
        assert!(!super::defer_book_order(tx, false, false));
        assert!(!super::defer_book_order(tx, false, true));
    }
    let mut other = limit;
    other.subnetwork_id = SUBNETWORK_ID_NATIVE;
    assert!(!super::defer_book_order(&other, true, false));
    for side in [
        Side::Transfer { recipient: h(3), atoms: 1, nonce: 1 },
        Side::Buy { gross: 100, min_atoms: 1, sink_index: 0 },
        Side::ClaimLegacy,
    ] {
        assert!(!super::defer_book_order(&make(side), true, false));
    }
}

#[test]
fn market_exec_selection_never_inherits_a_base_cooldown_or_bypasses_its_own_floor() {
    use super::base_recovery_stamp;
    let recovery = || Ok::<u64, ()>(180_000);
    // 180 s can exceed the clock lead cap while an already purchased
    // one-second slot remains usable. Preserve the independent floor.
    assert_eq!(base_recovery_stamp(9_000, true, true, true, || Err(())), Ok(9_000));
    assert_eq!(base_recovery_stamp(9_000, true, true, false, recovery), Ok(180_000));
    assert_eq!(base_recovery_stamp(9_000, true, false, true, recovery), Ok(180_000));
    assert_eq!(base_recovery_stamp(181_000, true, true, false, recovery), Ok(181_000));
    assert_eq!(base_recovery_stamp(9_000, false, true, false, || Err(())), Ok(9_000));
    assert_eq!(base_recovery_stamp(9_000, true, true, false, || Err(())), Err(()));
}
