//! Producer policy only. The peer can deliver the fee-paying reply,
//! reference and consent in distinct batches and in any order.
use kaspa_consensus_core::{
    Hash64,
    errors::block::RuleError,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_tb1::{
        candidate_carriage::is_court_transport_tag,
        fast_court_consent::{self, DutyRoleV1},
        panel_reply_carrier, qf1_original_carrier, qf1_work_carrier,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

pub(super) fn reply(tx: &Transaction) -> bool {
    tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(panel_reply_carrier::TAG)
}

pub(super) fn consent(tx: &Transaction) -> bool {
    tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
        && (tx.payload.starts_with(b"G14LOT01") || fast_court_consent::role(&tx.payload) == Some(DutyRoleV1::Panel))
}

pub(super) fn retain_complete(
    txs: &mut Vec<Transaction>,
    fees: &mut Vec<u64>,
    primary: impl Fn(&Transaction) -> Option<[u8; 8]>,
    awaiting: impl Fn(Hash64) -> bool,
    requires_consent: impl Fn(Hash64) -> bool,
    mut eligible: impl FnMut(Moe2AwardReference, bool, &[Transaction]) -> Result<bool, RuleError>,
) -> Result<(), RuleError> {
    if !txs.iter().any(|tx| reply(tx) || consent(tx) || Moe2AwardReference::is_carrier(tx)) {
        return Ok(());
    }
    let replies = txs.iter().filter(|tx| reply(tx)).count();
    let consents = txs.iter().filter(|tx| consent(tx)).count();
    if replies == 1 && consents <= 1
        && let Ok(reference) = Moe2AwardReference::from_transactions(txs.iter())
        && requires_consent(reference.claim) == (consents == 1)
        && eligible(reference, consents == 1, txs)?
    {
        return Ok(());
    }

    // A different Claim's lot or reply may have arrived in a refill.
    // A reply signs the selected duty, not its fee transaction's ordering.
    // Never choose between two references for one Claim. Check the exact
    // projected body, including background, against the usual GC2 budget.
    if replies != 0 && (replies > 1 || consents > 1 || txs.iter().filter(|tx| Moe2AwardReference::is_carrier(tx)).count() > 1)
        && let Some(ids) = select_competing(txs, requires_consent, eligible)?
    {
        super::defer_packet_rows(txs, fees, |tx| member(tx) && !ids.contains(&tx.id()));
        return Ok(());
    }

    // Other transitions also use these same wire references. Only hold a
    // standalone reference when its own parent has a pending PANEL draw.
    let shared = txs.iter().filter_map(primary).any(|tag| {
        is_court_transport_tag(&tag)
            || tag == *qf1_original_carrier::TAG
            || tag == *qf1_work_carrier::FINAL_TAG
            || tag == *kaspa_consensus_core::palw_state_v2::moe3_award::TAG
    });
    super::defer_packet_rows(txs, fees, |tx| {
        reply(tx) || consent(tx)
            || (!shared && Moe2AwardReference::is_carrier(tx)
                && (replies != 0 || Moe2AwardReference::from_transactions([tx]).is_ok_and(|r| awaiting(r.claim))))
    });
    Ok(())
}

fn member(tx: &Transaction) -> bool {
    reply(tx) || consent(tx) || Moe2AwardReference::is_carrier(tx)
}

/// Bound repeated signature and physical checks like the funded Original
/// selector. Exhaustion leaves every ambiguous candidate in the mempool.
fn select_competing(
    txs: &[Transaction],
    requires: impl Fn(Hash64) -> bool,
    mut eligible: impl FnMut(Moe2AwardReference, bool, &[Transaction]) -> Result<bool, RuleError>,
) -> Result<Option<Vec<kaspa_consensus_core::tx::TransactionId>>, RuleError> {
    let mut checks = 32usize;
    let refs = txs.iter().filter_map(|tx| Moe2AwardReference::from_transactions([tx]).ok().map(|r| (tx, r)));
    let mut counts = std::collections::HashMap::new();
    for (_, reference) in refs.clone() { *counts.entry(reference.claim).or_insert(0usize) += 1; }
    for (source, reference) in refs {
        if counts[&reference.claim] != 1 {
            continue;
        }
        let needs = requires(reference.claim);
        let mut winner = None;
        for response in txs.iter().filter(|tx| reply(tx)) {
            let lots = txs.iter().filter(|tx| consent(tx)).map(Some).chain(std::iter::once(None));
            for lot in lots.filter(|lot| lot.is_some() == needs) {
                if checks == 0 { return Ok(None); }
                checks -= 1;
                let mut ids = vec![source.id(), response.id()];
                if let Some(tx) = lot { ids.push(tx.id()); }
                let body: Vec<_> = txs.iter().filter(|tx| !member(tx) || ids.contains(&tx.id())).cloned().collect();
                if eligible(reference, needs, &body)? && winner.replace(ids).is_some() {
                    // Two authenticated responses or consents for one duty.
                    return Ok(None);
                }
            }
        }
        if winner.is_some() { return Ok(winner); }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_tb1::candidate_carriage::transaction_primary_tag;

    fn row(payload: &[u8], nonce: u64) -> Transaction {
        Transaction::new(0, vec![], vec![], nonce, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload.to_vec())
    }

    fn reference() -> Moe2AwardReference {
        Moe2AwardReference {
            claim: Hash64::from_u64_word(1),
            attempt: [2; 32],
            close: Hash64::from_u64_word(3),
            slot: 4,
            reservation: Hash64::from_u64_word(5),
        }
    }

    fn filter(rows: &[Transaction], requires: bool, valid: bool) -> Vec<u64> {
        let mut txs = rows.to_vec();
        let mut fees: Vec<_> = txs.iter().map(|tx| tx.lock_time + 10).collect();
        retain_complete(
            &mut txs,
            &mut fees,
            |tx| transaction_primary_tag(tx, true, true, true, true, true).copied(),
            |claim| claim == reference().claim,
            |_| requires,
            |source, has_consent, _| {
                assert_eq!(source, reference());
                assert_eq!(requires, has_consent);
                Ok(valid)
            },
        ).unwrap();
        assert_eq!(fees, txs.iter().map(|tx| tx.lock_time + 10).collect::<Vec<_>>());
        fees
    }

    #[test]
    fn paid_g14_defers_every_fragment_and_preserves_fee_order_after_refill() {
        for tag in [b"G14LOT01", b"FCMSPAN1"] {
            let packet = [row(panel_reply_carrier::TAG, 1), row(&reference().encode(), 2), row(tag, 3)];
            for order in [[0,1,2], [0,2,1], [1,0,2], [1,2,0], [2,0,1], [2,1,0]] {
                let mut batch = vec![row(b"other", 4)];
                for index in order {
                    batch.push(packet[index].clone());
                    if batch.len() < 4 {
                        assert_eq!(filter(&batch, true, true), [14]);
                    }
                }
                batch.insert(2, row(b"background", 5));
                assert_eq!(filter(&batch, true, true), [14, 11 + order[0] as u64, 15, 11 + order[1] as u64, 11 + order[2] as u64]);
                assert_eq!(filter(&batch, true, false), [14, 15]);
                for duplicate in &packet {
                    let mut invalid = batch.clone();
                    invalid.push(duplicate.clone());
                    assert_eq!(filter(&invalid, true, true), [14, 15]);
                }
            }
        }
    }

    #[test]
    fn interleaved_duties_use_only_their_own_reply_and_lot_after_refill() {
        let a = reference();
        let b = Moe2AwardReference { claim: Hash64::from_u64_word(9), ..a };
        let batch = [
            row(panel_reply_carrier::TAG, 1), row(&b.encode(), 5), row(b"other", 7),
            row(b"G14LOT01", 3), row(panel_reply_carrier::TAG, 4), row(&a.encode(), 2), row(b"FCMSPAN1", 6),
        ];
        for reverse in [false, true] {
            for missing in 0..=6 {
                let mut txs: Vec<_> = batch.iter().filter(|tx| tx.lock_time != missing).cloned().collect();
                if reverse { txs.reverse(); }
                let mut fees: Vec<_> = txs.iter().map(|tx| tx.lock_time).collect();
                let before = fees.clone();
                retain_complete(
                    &mut txs, &mut fees,
                    |tx| transaction_primary_tag(tx, true, true, true, true, true).copied(),
                    |_| true, |_| true,
                    |job, has_lot, body| {
                        assert!(has_lot);
                        assert_eq!(Moe2AwardReference::from_transactions(body.iter()).unwrap(), job);
                        assert_eq!(body.len(), 4);
                        let ids = if job == a { [1, 2, 3, 7] } else { [4, 5, 6, 7] };
                        Ok(body.iter().all(|tx| ids.contains(&tx.lock_time)))
                    },
                ).unwrap();
                let keep_a = missing > 3 || (missing == 0 && reverse);
                let expected: Vec<_> = before.into_iter().filter(|&n| n == 7 || ((n <= 3) == keep_a)).collect();
                assert_eq!(fees, expected);
                assert_eq!(fees, txs.iter().map(|tx| tx.lock_time).collect::<Vec<_>>());
            }
        }
        let conflict = Moe2AwardReference { slot: a.slot + 1, ..a };
        assert!(filter(&[batch[0].clone(), batch[3].clone(), batch[5].clone(), row(&conflict.encode(), 8)], true, true).is_empty());
    }

    #[test]
    fn legacy_pair_and_shared_references_keep_their_own_contract() {
        let reply = row(panel_reply_carrier::TAG, 1);
        let lot = row(b"G14LOT01", 3);
        let reference_tx = row(&reference().encode(), 2);
        assert_eq!(filter(&[reference_tx.clone(), reply.clone()], false, true), [12, 11]);
        assert!(filter(&[reference_tx.clone(), lot.clone(), reply], false, true).is_empty());
        for tx in [reference_tx, row(&reference().encode_with_registration(&[1]).unwrap(), 2)] {
            for tag in [qf1_original_carrier::TAG, qf1_work_carrier::FINAL_TAG,
                        kaspa_consensus_core::palw_tb1::panel_material::REQUEST_TAG,
                        kaspa_consensus_core::palw_tb1::panel_material::REPLY_TAG,
                        kaspa_consensus_core::palw_state_v2::moe3_award::TAG] {
                assert_eq!(filter(&[tx.clone(), lot.clone(), row(tag, 4)], true, false), [12, 14]);
            }
        }
        let unrelated = Moe2AwardReference { claim: Hash64::from_u64_word(9), ..reference() };
        assert_eq!(filter(&[row(&unrelated.encode(), 6)], true, false), [16]);
    }
}
