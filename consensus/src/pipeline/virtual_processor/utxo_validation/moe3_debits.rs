//! One ordered view of the authorized MOE3 side effects. A paid service
//! can fund the market from its change in the same acceptance.
use kaspa_consensus_core::{
    BlockHash,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::moe3_award::{market_expiry::{MarketBurn, ReserveDebit, ServiceDebit}, source_script},
    tx::{TransactionOutpoint, UtxoEntry},
};

#[derive(Clone, Copy)]
pub(in crate::pipeline::virtual_processor) struct Debit {
    pub reference: Moe2AwardReference,
    pub source_daa: u64,
    pub input: TransactionOutpoint,
    pub input_sompi: u64,
    pub debit: u64,
    pub change: Option<(TransactionOutpoint, u64)>,
}

impl Debit {
    pub(in crate::pipeline::virtual_processor) fn matches(&self, genesis: BlockHash, entry: &UtxoEntry) -> bool {
        entry.is_coinbase && entry.amount == self.input_sompi && self.debit > 0
            && entry.amount.checked_sub(self.debit) == Some(self.change.map_or(0, |(_, amount)| amount))
            && entry.script_public_key == source_script(genesis, self.reference, true)
    }
}

pub(in crate::pipeline::virtual_processor) fn ordered(
    service: Option<ServiceDebit>, reserves: &[ReserveDebit], market: Option<MarketBurn>, daa: u64,
) -> Result<impl Iterator<Item = Debit> + '_, &'static str> {
    let service = service.map(|d| Debit {
        reference: d.reference, source_daa: d.source_daa, input: d.outpoint, input_sompi: d.input_sompi,
        debit: d.service_sompi, change: d.market_input(),
    });
    let reserves = reserves.iter().map(|r| Debit {
        reference: r.reference, source_daa: r.source_daa, input: r.outpoint, input_sompi: r.input_sompi,
        debit: r.reserve_sompi, change: r.remainder_output(),
    });
    let market = market.map(|b| {
        if b.deadline >= daa || b.claim != b.reference.claim { return Err("invalid MOE3 expiry authority"); }
        Ok(Debit {
            reference: b.reference, source_daa: b.source_daa, input: b.outpoint, input_sompi: b.input_sompi,
            debit: b.burned_sompi, change: b.remainder_output(),
        })
    }).transpose()?;
    Ok(service.into_iter().chain(reserves).chain(market))
}

/// A worker output can also carry fees. Identify the unique output covering
/// the authenticated issuance without assigning the fee remainder to it.
pub(in crate::pipeline::virtual_processor) fn award_output(
    coinbase: &kaspa_consensus_core::tx::Transaction,
    script: &kaspa_consensus_core::tx::ScriptPublicKey,
    issued: u64,
) -> Result<(TransactionOutpoint, u64), &'static str> {
    let mut deposits = coinbase.outputs.iter().enumerate().filter(|(_, out)| out.script_public_key == *script && out.value >= issued);
    let (index, output) = deposits.next().ok_or("MOE3 source output missing")?;
    let index = u32::try_from(index).map_err(|_| "MOE3 funding output index overflow")?;
    if deposits.next().is_some() {
        return Err("MOE3 source requires one identifiable funded output");
    }
    Ok((TransactionOutpoint::new(coinbase.id(), index), output.value))
}
