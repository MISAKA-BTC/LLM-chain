//! Public Final and MOE3 use the same work and source carriers. A selector
//! can see any subset before relay completes. Defer fragments without marking
//! their fee transactions invalid or changing candidate acceptance.
use super::VirtualStateProcessor;
use kaspa_consensus_core::{
    Hash64,
    errors::block::RuleError,
    palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource},
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_state_v2::{PalwChainStateV2, Qf1TerminalUpdate, moe3_award},
    palw_tb1::{
        candidate_carriage::is_court_transport_tag, panel_reply_carrier, qf1_original_carrier,
        qf1_work_carrier::{self, FINAL_TAG, TAG, work_disclosure},
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Final,
    Award,
}

fn kind(tx: &Transaction) -> Option<Kind> {
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return None;
    }
    match tx.payload.first_chunk::<8>()? {
        FINAL_TAG => Some(Kind::Final),
        moe3_award::TAG => Some(Kind::Award),
        _ => None,
    }
}

fn disclosure(tx: &Transaction) -> bool {
    tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(TAG)
}

pub(super) fn retain_complete(
    txs: &mut Vec<Transaction>,
    fees: &mut Vec<u64>,
    primary: impl Fn(&Transaction) -> Option<[u8; 8]>,
    legacy_award: bool,
    paid_claim: impl Fn(Hash64) -> bool,
    eligible: impl FnOnce(Kind, Moe2AwardSource<'_>, &[u8]) -> Result<bool, RuleError>,
) -> Result<(), RuleError> {
    let mut requests = txs.iter().filter_map(|tx| kind(tx).map(|k| (k, tx)));
    let request = requests.next();
    if request.is_none() && (legacy_award || !txs.iter().any(|tx| disclosure(tx) || Moe2AwardReference::is_carrier(tx))) {
        return Ok(());
    }
    if let Some((stage, tx)) = request
        && requests.next().is_none()
        && tx.payload.len() == 8
        && let Ok(source) = Moe2AwardSource::from_transactions(txs.iter())
        && let Ok(wire) = work_disclosure(txs)
        && eligible(stage, source, wire)?
    {
        return Ok(());
    }

    // A reference with no work marker can belong to an Original, a
    // pending G14 group, or Court. These never consume TB1QFW01.
    let shared = txs.iter().filter_map(primary).any(|tag| {
        is_court_transport_tag(&tag) || tag == *qf1_original_carrier::TAG || tag == *panel_reply_carrier::TAG
    });
    let had_request = request.is_some();
    super::defer_packet_rows(txs, fees, |tx| {
        kind(tx).is_some() || disclosure(tx)
            || (!shared && Moe2AwardReference::is_carrier(tx)
                && (had_request || Moe2AwardReference::from_transactions([tx]).is_ok_and(|r| paid_claim(r.claim))))
    });
    Ok(())
}

impl VirtualStateProcessor {
    /// Reopen only the one selected group. A missing or stale original,
    /// disclosure or subsidy cannot consume the other members' fee inputs.
    pub(super) fn paid_work_packet_eligible(
        &self,
        state: &PalwChainStateV2,
        parent: Hash64,
        daa: u64,
        stage: Kind,
        source: Moe2AwardSource<'_>,
        wire: &[u8],
    ) -> Result<bool, RuleError> {
        let params = &self.native_redemption_params_v33;
        let job = source.reference;
        let Some((original, deadline)) = state.qf1_original_receipt(job.claim) else { return Ok(false) };
        let Some(point) = state.last_point().filter(|p| p.block == parent && p.daa_score <= daa) else { return Ok(false) };
        if state.qf1_source_close(job.claim).is_some_and(|bound| bound != job.close)
            || job.check_parent_reservation(state, daa).is_err()
        {
            return Ok(false);
        }
        let cut = params.palw_current_protocol_cut();
        match stage {
            Kind::Final => {
                if (daa < deadline && !state.permits_early_paid_final(params, job.claim, job.close).unwrap_or(false))
                    || !matches!(state.execution_certificate_block(job.close), Ok(Some(_)))
                {
                    return Ok(false);
                }
            }
            Kind::Award => {
                if !self.palw_common_admission_active_at(daa)
                    || state.moe3_template_original(job, daa, cut).ok() != Some(original)
                {
                    return Ok(false);
                }
                let Ok(body) = self.qf1_source_transactions(parent) else { return Ok(false) };
                let Some(tx) = body.first().filter(|tx| tx.is_coinbase()) else { return Ok(false) };
                let Ok(source) = self.coinbase_manager.deserialize_coinbase_payload(&tx.payload) else { return Ok(false) };
                if source.subsidy == 0 || source.miner_data.script_public_key
                    != state.moe3_source_script(self.genesis.hash, job, params.moe3_market_burn_active(point.daa_score))
                {
                    return Ok(false);
                }
            }
        }
        let Ok(close) = self.qf1_source_block_at(state, job.close) else { return Ok(false) };
        let Ok(original) = self.qf1_source_block_at(state, original) else { return Ok(false) };
        let chain = self.palw_network_domain_v2().as_bytes();
        let result = match stage {
            Kind::Final => qf1_work_carrier::resolve_final_work(&chain, state, source, &close, &original, wire),
            Kind::Award => qf1_work_carrier::resolve_moe3_award_work(&chain, state, source, &close, &original, wire),
        };
        match result {
            Ok(work) => Ok(stage == Kind::Award || Qf1TerminalUpdate::fow1_final_marker(state, parent, daa, &work, cut).is_some()),
            Err(NativeDecodeErrorV1::Resource(why)) => Err(RuleError::LocalNativeCapacityUnavailable(why)),
            Err(NativeDecodeErrorV1::Decode(_)) => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_tb1::{candidate_carriage::transaction_primary_tag, panel_material};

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

    fn select(batch: &[Transaction], expected: Option<Kind>, legacy: bool) -> Vec<u64> {
        let mut txs = batch.to_vec();
        let mut fees: Vec<_> = txs.iter().map(|tx| tx.lock_time + 10).collect();
        retain_complete(
            &mut txs,
            &mut fees,
            |tx| transaction_primary_tag(tx, true, true, true, true, true).copied(),
            legacy,
            |claim| claim == reference().claim,
            |stage, source, wire| {
                assert_eq!(wire, [7]);
                Ok(Some(stage) == expected && source.reference == reference())
            },
        ).unwrap();
        assert_eq!(fees, txs.iter().map(|tx| tx.lock_time + 10).collect::<Vec<_>>());
        fees
    }

    #[test]
    fn paid_final_and_moe3_award_require_the_whole_eligible_body_in_any_order() {
        for (stage, tag, source) in [
            (Kind::Final, FINAL_TAG, reference().encode().to_vec()),
            (Kind::Award, moe3_award::TAG, reference().encode_with_registration(&[1]).unwrap()),
        ] {
            let packet = [row(tag, 1), row(&source, 2), row(b"TB1QFW01\x07", 3)];
            for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
                let mut batch = vec![row(b"other", 4)];
                for index in order {
                    batch.push(packet[index].clone());
                    if batch.len() < 4 {
                        assert_eq!(select(&batch, Some(stage), false), [14]);
                    }
                }
                batch.insert(2, row(b"background", 5));
                assert_eq!(select(&batch, Some(stage), false), [14, 11 + order[0] as u64, 15, 11 + order[1] as u64, 11 + order[2] as u64]);
                assert_eq!(select(&batch, None, false), [14, 15]);
                for duplicate in &packet {
                    let mut invalid = batch.clone();
                    invalid.push(duplicate.clone());
                    assert_eq!(select(&invalid, Some(stage), false), [14, 15]);
                }
            }
        }
    }

    #[test]
    fn standalone_work_cannot_consume_approval_or_court_references() {
        let source = row(&reference().encode(), 2);
        let work = row(b"TB1QFW01\x07", 3);
        for tag in [panel_reply_carrier::TAG, panel_material::REQUEST_TAG, qf1_original_carrier::TAG] {
            assert_eq!(select(&[source.clone(), work.clone(), row(tag, 4)], None, false), [12, 14]);
        }
        assert_eq!(select(&[source.clone(), work.clone()], None, true), [12, 13]);
        let unrelated = Moe2AwardReference { claim: Hash64::from_u64_word(9), ..reference() };
        assert_eq!(select(&[row(&unrelated.encode(), 6)], None, false), [16]);
        assert!(select(&[row(FINAL_TAG, 1), source, row(TAG, 3)], Some(Kind::Final), false).is_empty());
        assert!(select(&[row(FINAL_TAG, 1), row(&unrelated.encode(), 6), work], Some(Kind::Final), false).is_empty());
    }
}
