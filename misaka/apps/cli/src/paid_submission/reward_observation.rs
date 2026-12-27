//! Read one retained award at the same committed parent as its Final.
//! A debit is evidence of native custody movement, not a wallet's spendability.
use super::{CliError, Hash64, Moe2AwardReference, error, moe3_award};
use kaspa_consensus_core::{palw_state_v2::PalwChainStateV2, tx::TransactionOutpoint};
use moe3_award::{AwardReceipt, DeferredCustodyDebitView, DeferredCustodyPhase as Phase, DeferredCustodyView, IssuedFunding};
use serde_json::{Value, json};

fn output((point, amount): (TransactionOutpoint, u64)) -> Value {
    json!({"transactionId":point.transaction_id,"index":point.index,"sompi":amount.to_string()})
}
fn debit(d: DeferredCustodyDebitView) -> Value {
    json!({"block":d.point.block,"daa":d.point.daa.to_string(),"input":output((d.input,d.input_amount)),
        "inputUtxoDaa":d.input_utxo_daa.to_string(),"debitSompi":d.debit.to_string(),"remainder":d.remainder.map(output)})
}

fn custody_row(
    claim: Hash64,
    receipt: &AwardReceipt,
    funding: IssuedFunding,
    c: DeferredCustodyView,
    at: u64,
) -> Result<Value, CliError> {
    let maturity = c.maturity;
    let terminal = c.market_terminal;
    let forfeited = c.phase == Phase::WorkerForfeited;
    if c.claim != claim
        || (c.award, c.source) != (receipt.block, receipt.source)
        || (c.original_funding, c.original_funding_value, c.source_daa) != (funding.outpoint, funding.output_value, funding.source_daa)
        || c.original_coinbase != receipt.coinbase
        || c.original_quote_deadline != receipt.deadline
        || c.original_v2_expiry != funding.expiry_close_slot.is_some()
        || maturity.is_some_and(|m| m.daa > at || m.daa < c.source_daa)
        || terminal.is_some_and(|t| t.daa > at || t.daa < maturity.map_or(c.source_daa, |m| m.daa))
        || (!forfeited && terminal.map(|t| t.block) != receipt.market_terminal)
        || (forfeited && receipt.market_terminal.is_some())
        || forfeited != c.worker_forfeiture.is_some()
        || (c.phase == Phase::MarketFilled) != c.market_reserve.is_some()
        || (c.phase == Phase::MarketExpiredV2) != c.expiry_burn.is_some()
        || maturity.is_some() != !matches!(c.phase, Phase::Locked | Phase::WorkerForfeited)
        || terminal.is_some() != !matches!(c.phase, Phase::Locked | Phase::Matured)
    {
        return Err(error("reward custody differs from the selected award, funding or terminal"));
    }
    Ok(json!({"phase":c.phase.as_str(),"maturityCommitted":maturity.is_some(),
        "maturityBlock":maturity.map(|m|m.block),"maturityDaa":maturity.map(|m|m.daa.to_string()),
        "marketTerminalBlock":terminal.map(|t|t.block),"marketTerminalDaa":terminal.map(|t|t.daa.to_string()),
        "marketFilled":c.phase==Phase::MarketFilled,
        "serviceDebit":c.service.map(debit),"marketReserveDebit":c.market_reserve.map(debit),
        "expiryBurn":c.expiry_burn.map(debit),"workerForfeiture":c.worker_forfeiture.map(|loss|json!({
            "refutation":loss.refutation,"burnedSompi":loss.worker_burned.to_string()})),
        "retainedOutput":c.remainder.map(output),"fundingUtxoDaa":c.funding_utxo_daa.map(|n|n.to_string())}))
}

/// Caller has already checked the Original, Final and consumption owners.
pub(crate) fn selected_economics(
    state: &PalwChainStateV2,
    job: &Moe2AwardReference,
    receipt: &AwardReceipt,
    at: u64,
) -> Result<Value, CliError> {
    let claim = job.claim;
    let funding = state.moe3_issued_funding(claim);
    let permit = state.moe3_consumed_slot(job.reservation).map_err(error)?;
    let custody = state.moe3_deferred_custody_view(claim).map_err(error)?;
    if state.qf1_has_deferred_award(claim) && custody.is_none() {
        return Err(error("selected deferred award lacks its authenticated custody record"));
    }
    let selected =
        custody.map(|c| custody_row(claim, receipt, funding.ok_or_else(|| error("missing reward source"))?, c, at)).transpose()?;
    Ok(json!({"claim":claim,"close":job.close,"slot":job.slot,"reservation":job.reservation,
        "work":receipt.work,"model":receipt.model,"awardBlock":receipt.block,"sourceBlock":receipt.source,
        "ticketConsumed":permit.is_some(),"liabilityUntilDaa":permit.map(|(_,until)|until.to_string()),
        "fundingOutput":funding.map(|f|output((f.outpoint,f.output_value))),"sourceDaa":funding.map(|f|f.source_daa.to_string()),
        "quoteDeadlineDaa":receipt.deadline.to_string(),"deferredCustody":selected}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_state_v2::{
        PalwBondKeyV2,
        moe3_award::{DeferredCustodyAmounts, DeferredCustodyPoint},
    };

    #[test]
    fn one_selected_claim_matures_then_fills_and_can_return_to_locked_on_reorg() {
        let h = Hash64::from_u64_word;
        let funding = IssuedFunding {
            outpoint: TransactionOutpoint::new(h(2), 0),
            output_value: 100,
            attempt: [3; 32],
            source_daa: 10,
            expiry_close_slot: Some((h(4), 0)),
        };
        let award = AwardReceipt {
            source: h(5),
            block: h(6),
            work: h(7),
            model: h(8),
            reservation: h(9),
            miner: PalwBondKeyV2(TransactionOutpoint::new(h(10), 0)),
            coinbase: 100,
            purchase: 70,
            lp_cash: 20,
            panel: 5,
            bft: 5,
            bft_authority: h(11),
            bft_paid: false,
            deadline: 50,
            market_terminal: None,
            unallocated_cash: 0,
            gross_atoms: 0,
            lp_atoms: 0,
            miner_atoms: 0,
        };
        let locked = DeferredCustodyView {
            version: 1,
            claim: h(1),
            phase: Phase::Locked,
            award: award.block,
            source: award.source,
            original_funding: funding.outpoint,
            original_funding_value: 100,
            source_daa: 10,
            funding_utxo_daa: None,
            original_coinbase: 100,
            original_v2_expiry: true,
            original_quote_deadline: 50,
            bft_plan_present: true,
            maturity: None,
            service: None,
            market_reserve: None,
            expiry_burn: None,
            worker_forfeiture: None,
            market_terminal: None,
            retained: DeferredCustodyAmounts { worker_purchase: 50, lp_purchase: 20, lp_cash: 20, panel: 5, bft: 5, other: 0 },
            remainder: Some((funding.outpoint, 100)),
        };
        let initial = custody_row(h(1), &award, funding, locked, 11).unwrap();
        assert_eq!(initial["phase"], "locked");
        assert!(initial["maturityBlock"].is_null());
        let maturity = DeferredCustodyPoint { block: h(12), daa: 30 };
        let reserve = TransactionOutpoint::new(h(13), 1);
        let service = DeferredCustodyDebitView {
            point: maturity,
            input: funding.outpoint,
            input_amount: 100,
            input_utxo_daa: 11,
            debit: 10,
            remainder: Some((reserve, 90)),
        };
        let mature = DeferredCustodyView {
            phase: Phase::Matured,
            maturity: Some(maturity),
            service: Some(service),
            funding_utxo_daa: Some(11),
            remainder: service.remainder,
            retained: DeferredCustodyAmounts { panel: 0, bft: 0, ..locked.retained },
            ..locked
        };
        assert!(custody_row(h(1), &award, funding, mature, 29).is_err());
        assert!(custody_row(h(20), &award, funding, mature, 30).is_err());
        let released = AwardReceipt { bft_paid: true, ..award.clone() };
        let observation = custody_row(h(1), &released, funding, mature, 30).unwrap();
        assert_eq!(observation["maturityCommitted"], true);
        assert_eq!(observation["marketFilled"], false);
        assert_eq!(observation["serviceDebit"]["remainder"], observation["retainedOutput"]);
        let point = DeferredCustodyPoint { block: h(14), daa: 33 };
        let filled = DeferredCustodyView {
            phase: Phase::MarketFilled,
            market_terminal: Some(point),
            market_reserve: Some(DeferredCustodyDebitView {
                point,
                input: reserve,
                input_amount: 90,
                input_utxo_daa: 11,
                debit: 90,
                remainder: None,
            }),
            retained: DeferredCustodyAmounts::default(),
            remainder: None,
            ..mature
        };
        let terminal = AwardReceipt { market_terminal: Some(point.block), gross_atoms: 90, lp_atoms: 20, miner_atoms: 70, ..released };
        assert!(custody_row(h(1), &award, funding, filled, 33).is_err());
        assert!(custody_row(h(1), &terminal, IssuedFunding { outpoint: reserve, ..funding }, filled, 33).is_err());
        let settlement = custody_row(h(1), &terminal, funding, filled, 33).unwrap();
        assert_eq!(settlement["marketFilled"], true);
        assert_eq!(settlement["marketReserveDebit"]["input"], observation["retainedOutput"]);
        assert_eq!(custody_row(h(1), &award, funding, locked, 33).unwrap(), initial);
    }
}
