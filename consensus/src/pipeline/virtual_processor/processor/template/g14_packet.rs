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

fn reply(tx: &Transaction) -> bool {
    tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(panel_reply_carrier::TAG)
}

fn consent(tx: &Transaction) -> bool {
    tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
        && (tx.payload.starts_with(b"G14LOT01") || fast_court_consent::role(&tx.payload) == Some(DutyRoleV1::Panel))
}

pub(super) fn retain_complete(
    txs: &mut Vec<Transaction>,
    fees: &mut Vec<u64>,
    primary: impl Fn(&Transaction) -> Option<[u8; 8]>,
    awaiting: impl Fn(Hash64) -> bool,
    requires_consent: impl Fn(Hash64) -> bool,
    eligible: impl FnOnce(Moe2AwardReference, bool, &[Transaction]) -> Result<bool, RuleError>,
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
    fn legacy_pair_and_shared_references_keep_their_own_contract() {
        let reply = row(panel_reply_carrier::TAG, 1);
        let lot = row(b"G14LOT01", 3);
        let reference_tx = row(&reference().encode(), 2);
        assert_eq!(filter(&[reference_tx.clone(), reply.clone()], false, true), [12, 11]);
        assert!(filter(&[reference_tx.clone(), lot.clone(), reply], false, true).is_empty());
        for tx in [reference_tx, row(&reference().encode_with_registration(&[1]).unwrap(), 2)] {
            for tag in [qf1_original_carrier::TAG, qf1_work_carrier::FINAL_TAG,
                        kaspa_consensus_core::palw_tb1::panel_material::REQUEST_TAG,
                        kaspa_consensus_core::palw_state_v2::moe3_award::TAG] {
                assert_eq!(filter(&[tx.clone(), lot.clone(), row(tag, 4)], true, false), [12, 14]);
            }
        }
        let unrelated = Moe2AwardReference { claim: Hash64::from_u64_word(9), ..reference() };
        assert_eq!(filter(&[row(&unrelated.encode(), 6)], true, false), [16]);
    }
}
