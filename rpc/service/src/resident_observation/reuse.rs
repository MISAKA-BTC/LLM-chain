//! V1 is restricted to paid Devnet. V2 follows an adopted resident service contract. A Job payer's expense reimbursement is not
//! earned service income and this reader grants no right to spend it.
use super::{
    ConsensusApi, Hash64, Params, bad, other,
    payout::{included_at, read},
    pending,
};
use kaspa_consensus_core::{
    config::gc2_input::sha256_reader,
    dns_finality::coinbase_spend_settled,
    mldsa87_primitives::{MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_spk},
    palw_autonomous_income::{checked_income_block, credit::payment_acceptance, NativeServiceIncomeV1, ServiceIncomeEventV1, historical_service_payment, historical_service_bundle},
    palw_state_v2::{PALW_V2_MAX_PAYOUTS_PER_BLOCK, moe3_award::MinimalReviewAwardReceiptV2, palw_panel_payout_key_v1},
    tx::{TransactionOutpoint, TransactionOutput},
};
use serde_json::{Value, json};
use std::io;

// A reimbursement and its later Job are both observed at the caller's
// pinned tip. A virtual-chain query could instead follow a newer branch.
fn next_selected(api: &dyn ConsensusApi, parent: Hash64, tip: Hash64) -> io::Result<Hash64> {
    if parent == tip || !api.palw_gc2_checked_ancestor_v1(parent, tip)? {
        return Err(pending("payment checkpoint has no selected child"));
    }
    let child = api.palw_service_payment_child_v1(parent, tip)?.ok_or_else(|| pending("next selected block not available"))?;
    if child == parent || child == Hash64::default() {
        return Err(bad("invalid accepted payment child"));
    }
    if !api.palw_gc2_checked_ancestor_v1(child, tip)? {
        return Err(pending("payment selected path changed"));
    }
    Ok(child)
}

fn unique_payment(outputs: &[TransactionOutput], recipient: Hash64, amount: u64) -> io::Result<u32> {
    let script = p2pkh_mldsa87_spk(&recipient.as_bytes());
    let mut indices = outputs.iter().enumerate().filter(|(_, out)| out.value == amount && out.script_public_key == script);
    let (index, _) = indices.next().ok_or_else(|| pending("no exact payment output"))?;
    if indices.next().is_some() {
        return Err(pending("ambiguous payment output"));
    }
    u32::try_from(index).map_err(|_| bad("payment output index overflow"))
}

fn change_fee(outputs: &[TransactionOutput], payer: Hash64, amount: u64) -> io::Result<u64> {
    let [out] = outputs else {
        return Err(pending("Job is not a single-change carrier"));
    };
    if out.value == 0 || out.value >= amount || out.script_public_key != p2pkh_mldsa87_spk(&payer.as_bytes()) {
        return Err(bad("Job change does not conserve the payer's source"));
    }
    Ok(amount - out.value)
}

enum Origin {
    Service { event: ServiceIncomeEventV1, class: Hash64, reservation: Hash64 },
    Refund(MinimalReviewAwardReceiptV2),
}

enum PaymentKind {
    Earned(NativeServiceIncomeV1),
    Refund { offer: Hash64 },
}

struct Allocation {
    payer: Hash64,
    amount: u64,
    class: Hash64,
    payment: Hash64,
    kind: PaymentKind,
    details: Value,
}

fn service_payment(
    proof: &NativeServiceIncomeV1, genesis: Hash64, event: &ServiceIncomeEventV1, allocation_root: Hash64,
) -> io::Result<Hash64> {
    proof.check_bundle()?;
    if proof.genesis != genesis || proof.allocation_root != allocation_root
        || proof.payment_block == event.allocated_at || proof.payment_block == Hash64::default()
        || proof.events.as_slice() != std::slice::from_ref(event)
    {
        return Err(pending("expected one authenticated service income event"));
    }
    Ok(proof.payment_block)
}

fn allocation(
    api: &dyn ConsensusApi, params: &Params, tip: Hash64, claim: Hash64, origin: Origin, spent: bool, bundle: bool,
) -> io::Result<Option<Allocation>> {
    match origin {
        Origin::Service { event, class, reservation } => {
            // The native reader follows the first actual drain, including a
            // backlog. A historical read can never stand in for a live coin.
            let proof = if spent && bundle {
                historical_service_bundle(api, params, tip, &event)?
            } else if spent {
                historical_service_payment(api, params, tip, &event)?
            } else {
                api.palw_autonomous_service_income_v1(tip, event.allocated_at, event.recipient)?
            }.ok_or_else(|| pending("expected one authenticated service income event"))?;
            let allocation_root = read(api, tip, event.allocated_at, |s| Ok(s.state_root()))?;
            let payment = if bundle {
                if proof.genesis != params.genesis.hash || proof.allocation_root != allocation_root
                    || proof.payment_block == event.allocated_at || proof.payment_block == Hash64::default() {
                    return Err(bad("service income differs from selected allocation"));
                }
                proof.payment_block
            } else {
                service_payment(&proof, params.genesis.hash, &event, allocation_root)?
            };
            let mut value = json!({
                "claim":claim,"work":event.work,"class":class,"reservation":reservation,
                "recipient":event.recipient,"serviceSompi":event.sompi.to_string(),
                "awardBlock":event.award,"protocolProfile":event.protocol_profile,
                "allocationBlock":event.allocated_at,"allocationDaa":event.allocated_daa.to_string(),"allocationRoot":allocation_root,
                "fundingTransactionId":event.original_funding.transaction_id,"fundingIndex":event.original_funding.index
            });
            if bundle {
                value["contributions"] = kaspa_rpc_core::service_income::contributions(&proof, &event)?;
                value["outputSompi"] = json!(proof.sompi.to_string());
                value["sourceLive"] = json!(!spent);
            }
            Ok(Some(Allocation {
                payer: event.recipient,
                amount: proof.sompi,
                class,
                payment,
                details: value,
                kind: PaymentKind::Earned(proof),
            }))
        }
        Origin::Refund(award) => {
            let q = award.quote;
            q.validate()?;
            if q.claim != claim || award.version != 2 {
                return Err(bad("wrong minimal reimbursement owner"));
            }
            let amount = q.reimbursement_sompi;
            if amount == 0 {
                return Ok(None);
            }
            let payment = next_selected(api, award.block, tip)?;
            let key = palw_panel_payout_key_v1(&q.payer);
            let (allocation_root, funding, class) = read(api, tip, award.block, |s| {
                if s.moe3_minimal_review_award(claim)?.as_ref() != Some(&award) {
                    return Err(bad("retained award changed since allocation"));
                }
                let receipt = s.moe3_award_receipt(claim).ok_or_else(|| bad("missing nominal award"))?;
                let debit = s.moe3_due_service_debit().map_err(bad)?.ok_or_else(|| bad("missing native service debit"))?;
                let total =
                    amount.checked_add(if receipt.bft_paid { receipt.bft } else { 0 }).ok_or_else(|| bad("service total overflow"))?;
                if debit.reference.claim != claim
                    || debit.reference.reservation != award.reservation
                    || debit.service_sompi != total
                    || !s.moe3_work_consumed(award.work)
                {
                    return Err(bad("different Work, reservation or service debit"));
                }
                // A merged payout or a later queue drain needs additional attribution.
                let (_, payout) = s
                    .pending_payouts_iter()
                    .take(PALW_V2_MAX_PAYOUTS_PER_BLOCK)
                    .find(|(id, _)| **id == key)
                    .ok_or_else(|| pending("refund not in immediate payout batch"))?;
                if payout.payload != q.payer || payout.amount != amount {
                    return Err(pending("refund not isolated from other payments"));
                }
                Ok((s.state_root(), debit.outpoint, receipt.model))
            })?;
            let value = json!({
                "claim":claim,"work":award.work,"offer":q.offer,"reservation":award.reservation,
                "class":class,"feeFinalization":q.fee_finalization,"payer":q.payer,"reimbursementSompi":amount.to_string(),
                "allocationBlock":award.block,"allocationRoot":allocation_root,
                "fundingTransactionId":funding.transaction_id,"fundingIndex":funding.index
            });
            Ok(Some(Allocation {
                payer: q.payer,
                amount,
                class,
                payment,
                details: value,
                kind: PaymentKind::Refund { offer: q.offer },
            }))
        }
    }
}

pub(super) fn observe(
    api: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    claim: Hash64,
    recipient: Option<Hash64>,
    successor: Option<Hash64>,
    bundle: bool,
) -> io::Result<(Hash64, Option<Value>)> {
    let (root, next, origin) = read(api, tip, tip, |s| {
        // Both paid-Devnet refunds and service income require a native,
        // active Minimal contract before any payment ancestry lookup.
        s.check_gc2_protocol_profile(params.isolated_gc2_profile())?;
        if s.gc2_minimal_contract()?.is_none() {
            return Err(pending("payment owner or active profile changed"));
        }
        // A new Job may be queued well before its Original or Final. Preserve
        // the actual accepted message and do not depend on a later Claim.
        let next = successor
            .map(|id| s.fast_cycle_offer(id))
            .transpose()?
            .flatten()
            .map(|job| super::offer_view(s, &job).map(|view| (job, view)))
            .transpose()?;
        if let Some(owner) = recipient {
            let Some(event) = s.moe3_service_income_event(claim, owner)? else {
                return Ok((s.state_root(), next, None));
            };
            let receipt = s.moe3_award_receipt(claim).ok_or_else(|| bad("missing earned award"))?;
            let funding = s.moe3_issued_funding(claim).ok_or_else(|| bad("missing service funding"))?;
            if event.allocated_at == receipt.block {
                let issued = s.checked_minimal_award_issuance(claim).map_err(bad)?;
                if issued.block != event.allocated_at || !receipt.bft_paid || event.sompi > receipt.bft {
                    return Err(bad("immediate service is not an earned BFT allocation"));
                }
            } else {
                let custody = s.moe3_deferred_custody_view(claim).map_err(other)?.ok_or_else(|| bad("missing earned custody"))?;
                let maturity = custody.maturity.ok_or_else(|| pending("service income has no maturity point"))?;
                if event.allocated_at != maturity.block || event.allocated_daa != maturity.daa
                    || event.original_funding != custody.original_funding {
                    return Err(bad("different service maturity or funding"));
                }
            }
            if event.claim != claim
                || event.work != receipt.work
                || event.recipient != owner
                || event.award != receipt.block
                || event.original_funding != funding.outpoint
                || !s.moe3_work_consumed(event.work)
            {
                return Err(bad("different service maturity, source, recipient or Work"));
            }
            Ok((s.state_root(), next, Some(Origin::Service { event, class: receipt.model, reservation: receipt.reservation })))
        } else {
            Ok((s.state_root(), next, s.moe3_minimal_review_award(claim)?.map(Origin::Refund)))
        }
    })?;

    let Some(origin) = origin else { return Ok((root, None)) };
    let Some(Allocation { payer, amount, class, payment, kind, details: mut result }) = allocation(api, params, tip, claim, origin, successor.is_some(), bundle)? else {
        return Ok((root, None));
    };
    let body = checked_income_block(api, payment)?;
    let coinbase = body.transactions.first().ok_or_else(|| bad("missing payment coinbase"))?;
    let index = unique_payment(&coinbase.outputs, payer, amount)?;
    let point = TransactionOutpoint::new(coinbase.id(), index);
    let daa = body.header.daa_score;
    let limits = params.isolated_gc2_profile_at(daa).ok_or_else(|| bad("missing payment profile"))?.manifest().history;
    let credit = payment_acceptance(api, tip, payment, coinbase.id(), limits)?
        .ok_or_else(|| pending("payment lacks a selected coinbase acceptance"))?;
    let source = api.get_checked_virtual_utxo_entry_v1(point)?;
    if api.get_checked_selected_utxo_entry_v1(point)? != source {
        return Err(pending("payment disposition still differs in the virtual merge set"));
    }
    result["paymentBlock"] = json!(payment);
    result["paymentDaa"] = json!(daa.to_string());
    result["paymentAcceptingBlock"] = json!(credit.block);
    result["paymentUtxoDaa"] = json!(credit.utxo_daa.to_string());
    result["transactionId"] = json!(point.transaction_id);
    result["index"] = json!(index);
    result["directSpend"] = Value::Null;
    if let PaymentKind::Earned(ref proof) = kind {
        if proof.outpoint != point || proof.utxo_daa != credit.utxo_daa {
            return Err(pending("native income and observed payment output differ"));
        }
        result["incomeId"] = json!(proof.id()?);
        result["incomeJournalSha256"] = json!(sha256_reader(borsh::to_vec(proof)?.as_slice())?);
    }
    let Some(next_id) = successor else {
        let entry = source.ok_or_else(|| pending("payment output not unspent"))?;
        if !entry.is_coinbase
            || entry.amount != amount
            || entry.block_daa_score != credit.utxo_daa
            || entry.script_public_key != coinbase.outputs[index as usize].script_public_key
        {
            return Err(bad("payment UTXO differs from selected coinbase"));
        }
        if !coinbase_spend_settled(credit.utxo_daa, api.get_virtual_daa_score(), params.coinbase_spend_maturity(), None)
            || api.palw_locked_bond_outpoints_checked_v3().map_err(other)?.contains(&point)
        {
            return Err(pending("payment still immature or reserved"));
        }
        return Ok((root, Some(result)));
    };
    let Some((job, offer_view)) = next else { return Ok((root, None)) };
    if source.is_some()
        || job.id() != next_id
        || job.offer.version != 2
        || job.offer.review.is_none()
        || matches!(kind, PaymentKind::Refund { offer } if job.id() == offer)
        || job.offer.job.class_id != class
        || job.accepted.block == payment
        || !api.palw_gc2_checked_ancestor_v1(credit.block, job.accepted.block)?
    {
        return Err(pending("no later same-class minimal Job spending this output"));
    }
    let accepting = next_selected(api, job.accepted.block, tip)?;
    let spend = api.get_header(accepting).map_err(other)?;
    if spend.hash != accepting || super::hash(&spend) != accepting
        || api.get_block_status(accepting) != Some(super::BlockStatus::StatusUTXOValid)
        // A native acceptance already checked any DNS settlement anchor.
        // Enforce the unconditional floor at that historical POV.
        || !coinbase_spend_settled(credit.utxo_daa, spend.daa_score, params.coinbase_maturity(), None)
    {
        return Err(pending("Job lacks a mature selected payment at acceptance"));
    }
    let block = checked_income_block(api, job.accepted.block)?;
    if block.header.daa_score != job.accepted.daa_score
        || block.header.blue_score != job.accepted.blue_score
    {
        return Err(bad("Job block differs from accepted point"));
    }
    let message = job.offer.message()?;
    let mut carriers = block
        .transactions
        .iter()
        .enumerate()
        .filter(|(_,tx)| tx.payload.len() == message.len() + 3 * MLDSA87_SIGNATURE_LEN && tx.payload.starts_with(&message));
    let (carrier_index,tx) = carriers.next().ok_or_else(|| pending("accepted Job carrier not found"))?;
    if carriers.next().is_some() || !tx.id_is_current() || tx.inputs.len() != 1 || tx.inputs[0].previous_outpoint != point {
        return Err(pending("ambiguous or independently funded Job carrier"));
    }
    let limits = params.isolated_gc2_profile_at(job.accepted.daa_score).ok_or_else(|| bad("missing Job profile"))?.manifest().history;
    let carrier_index = u32::try_from(carrier_index).map_err(|_|bad("Job index overflow"))?;
    let position = Some((job.accepted.block, carrier_index));
    if !included_at(api, limits, accepting, tx.id(), position)? {
        return Err(pending("selected child does not confirm Job transaction"));
    }
    let fee = change_fee(&tx.outputs, payer, amount)?;
    let change = TransactionOutpoint::new(tx.id(), 0);
    let change_entry = api.get_checked_virtual_utxo_entry_v1(change)?;
    if api.get_checked_selected_utxo_entry_v1(change)? != change_entry {
        return Err(pending("Job change still differs in the virtual merge set"));
    }
    if let Some(entry) = &change_entry {
        if entry.is_coinbase || entry.block_daa_score != spend.daa_score
            || entry.amount != tx.outputs[0].value || entry.script_public_key != tx.outputs[0].script_public_key {
            return Err(bad("Job change UTXO differs from accepted carrier"));
        }
    } else if !bundle {
        return Err(pending("no live Job change output"));
    }
    result["directSpend"] = json!({
        "acceptedOffer":offer_view,"offer":job.id(),"job":job.offer.job.job,"carrierBlock":job.accepted.block,
        "acceptingBlock":accepting,"transactionId":tx.id(),"changeIndex":0,"changeSompi":tx.outputs[0].value.to_string(),
        "signedTransactionSha256":sha256_reader(borsh::to_vec(tx)?.as_slice())?,
        "feeSompi":fee.to_string(),"payloadBytes":tx.payload.len(),"payloadSha256":sha256_reader(tx.payload.as_slice())?
    });
    result["directSpend"]["acceptingDaa"] = json!(spend.daa_score.to_string());
    if bundle {
        result["directSpend"]["carrierIndex"] = json!(carrier_index);
        result["directSpend"]["changeLive"] = json!(change_entry.is_some());
    }
    Ok((root, Some(result)))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Deliberately no generic virtual-chain or selected-parent reader.
    struct Selected {
        child: Result<Option<Hash64>, io::ErrorKind>,
    }

    impl ConsensusApi for Selected {
        fn palw_gc2_checked_ancestor_v1(&self, low: Hash64, high: Hash64) -> io::Result<bool> {
            let h = Hash64::from_u64_word;
            assert_eq!(high, h(9));
            Ok([h(1), h(2), h(9)].contains(&low))
        }

        fn palw_service_payment_child_v1(&self, parent: Hash64, tip: Hash64) -> io::Result<Option<Hash64>> {
            let h = Hash64::from_u64_word;
            assert_eq!((parent, tip), (h(1), h(9)));
            self.child.map_err(io::Error::from)
        }
    }

    #[test]
    fn payment_child_is_pinned_to_the_observed_branch() {
        let h = Hash64::from_u64_word;
        let selected = Selected { child: Ok(Some(h(2))) };
        assert_eq!(next_selected(&selected, h(1), h(9)).unwrap(), h(2));
        let immediate_tip = Selected { child: Ok(Some(h(9))) };
        assert_eq!(next_selected(&immediate_tip, h(1), h(9)).unwrap(), h(9));
        for parent in [h(9), h(8)] {
            assert_eq!(next_selected(&selected, parent, h(9)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
        for child in [None, Some(h(8))] {
            let fork = Selected { child: Ok(child) };
            assert_eq!(next_selected(&fork, h(1), h(9)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
    }

    #[test]
    fn payment_child_never_falls_back_on_missing_or_contradictory_history() {
        let h = Hash64::from_u64_word;
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::InvalidData, io::ErrorKind::Unsupported] {
            let selected = Selected { child: Err(kind) };
            assert_eq!(next_selected(&selected, h(1), h(9)).unwrap_err().kind(), kind);
        }
        for invalid in [h(1), Hash64::default()] {
            let selected = Selected { child: Ok(Some(invalid)) };
            assert_eq!(next_selected(&selected, h(1), h(9)).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn service_payment_uses_the_verified_drain_and_rejects_changed_or_pooled_credit() {
        let h = Hash64::from_u64_word;
        let event = ServiceIncomeEventV1 {
            claim: h(1), work: h(2), protocol_profile: h(3), award: h(4),
            original_funding: TransactionOutpoint::new(h(5), 0), allocated_at: h(6),
            allocated_daa: 10, recipient: h(7), sompi: 90,
        };
        let mut proof = NativeServiceIncomeV1 {
            genesis: h(8), recipient: h(7), allocation_block: h(6), allocation_root: h(9),
            payment_block: h(15), outpoint: TransactionOutpoint::new(h(16), 1),
            sompi: 90, utxo_daa: 30, events: vec![event],
        };
        assert_eq!(service_payment(&proof, h(8), &event, h(9)).unwrap(), h(15));
        assert!(service_payment(&proof, h(8), &event, h(10)).is_err());
        assert!(service_payment(&proof, h(8), &ServiceIncomeEventV1 { claim: h(11), ..event }, h(9)).is_err());
        proof.payment_block = event.allocated_at;
        assert!(service_payment(&proof, h(8), &event, h(9)).is_err());
        proof.payment_block = h(15);
        proof.sompi += 90;
        proof.events.push(ServiceIncomeEventV1 {
            claim: h(11), work: h(12), original_funding: TransactionOutpoint::new(h(13), 0), ..event
        });
        proof.events.sort_by_key(|event| event.claim);
        proof.check_bundle().unwrap();
        assert!(service_payment(&proof, h(8), &event, h(9)).is_err());
    }

    #[test]
    fn reimbursement_is_unique_and_change_preserves_owner() {
        let payer = Hash64::from_u64_word(1);
        let other = Hash64::from_u64_word(2);
        let out = |id: Hash64, value| TransactionOutput::new(value, p2pkh_mldsa87_spk(&id.as_bytes()));
        assert_eq!(unique_payment(&[out(other, 9), out(payer, 9)], payer, 9).unwrap(), 1);
        assert!(unique_payment(&[out(payer, 9), out(payer, 9)], payer, 9).is_err());
        assert!(unique_payment(&[out(payer, 10)], payer, 9).is_err());
        assert_eq!(change_fee(&[out(payer, 8)], payer, 9).unwrap(), 1);
        for outs in [vec![], vec![out(other, 8)], vec![out(payer, 9)], vec![out(payer, 0)], vec![out(payer, 7), out(payer, 1)]] {
            assert!(change_fee(&outs, payer, 9).is_err());
        }
    }
}

#[cfg(test)]
mod acceptance_tests {
    use super::*;
    use kaspa_consensus_core::{
        acceptance_data::{AcceptanceData, AcceptedTxEntry, MergesetBlockAcceptanceData},
        palw_gc2::profile::HistoryLimits,
    };

    struct Archive(AcceptanceData);
    impl ConsensusApi for Archive {
        fn palw_with_gc2_acceptance_v1(
            &self, _: Hash64, _: HistoryLimits, visit: &mut dyn FnMut(&AcceptanceData) -> io::Result<()>,
        ) -> io::Result<()> {
            visit(&self.0)
        }
    }

    #[test]
    fn exact_job_position_is_mandatory_even_when_tx_id_matches() {
        let h = Hash64::from_u64_word;
        let limits = HistoryLimits { max_merge_groups: 2, max_accepted_transactions: 4, max_parent_reads: 2, max_parent_edges: 2 };
        let group = MergesetBlockAcceptanceData {
            block_hash: h(1),
            accepted_transactions: vec![AcceptedTxEntry { transaction_id: h(2), index_within_block: 3 }],
        };
        let mut archive = Archive(vec![group.clone()]);
        assert!(included_at(&archive, limits, h(4), h(2), Some((h(1), 3))).unwrap());
        assert!(included_at(&archive, limits, h(4), h(2), Some((h(5), 3))).is_err());
        assert!(included_at(&archive, limits, h(4), h(2), Some((h(1), 2))).is_err());
        assert!(included_at(&archive, limits, h(4), h(9), Some((h(1), 3))).is_err());
        archive.0.push(group);
        assert!(included_at(&archive, limits, h(4), h(2), Some((h(1), 3))).is_err());
    }
}
