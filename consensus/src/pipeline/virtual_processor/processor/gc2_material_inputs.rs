//! A material request/reply in the selected tip was funded from the
//! post-mergeset view. Its own transactions are not part of that view.
//! Reopen the actual selected inputs, never the later virtual results.
use super::{Hash64, PalwChainStateV2, TransactionOutpoint, UtxoEntry, VirtualStateProcessor, invalid, io};
use kaspa_consensus_core::{
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_model_market_v1::moe2::award_reference::Moe2AwardSource,
    palw_tb1::{
        panel_material::{MaterialPayment, PUBLIC_END_REQUEST_TAG, REPLY_TAG, REQUEST_TAG},
        qf1_terminal_carrier::Qf1FilingSource,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

#[path = "gc2_material_turns.rs"]
mod turns;

// Fixed-size projection of a checked body. Holding this through a walk
// does not keep the original payload or the input script in memory.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in super::super) struct Leg {
    pub id: Hash64,
    pub ordinal: u32,
    pub input: TransactionOutpoint,
    payer: Hash64,
    amount: u64,
    change: u64,
}

impl Leg {
    pub(in super::super) fn read(index: usize, tx: &Transaction, paid: MaterialPayment) -> io::Result<Self> {
        let ([input], [change]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else {
            return Err(invalid("material receipt must spend one input with one change output"));
        };
        if index == 0
            || !tx.id_is_current()
            || tx.id() != paid.transaction
            || input.previous_outpoint != paid.input
            || paid.fee == 0
            || p2pkh_mldsa87_payload(&change.script_public_key) != Some(paid.payer)
        {
            return Err(invalid("material payment differs from its native carrier"));
        }
        Ok(Self {
            id: paid.transaction,
            ordinal: u32::try_from(index).map_err(|_| invalid("material ordinal overflow"))?,
            input: paid.input,
            payer: paid.payer,
            change: change.value,
            amount: change.value.checked_add(paid.fee).ok_or_else(|| invalid("material change plus fee overflow"))?,
        })
    }

    pub(in super::super) fn funds(self, next: Self) -> bool {
        self.provides(next.input, next.payer, next.amount)
    }

    pub(in super::super) fn provides(self, point: TransactionOutpoint, payer: Hash64, gross: u64) -> bool {
        point == TransactionOutpoint::new(self.id, 0) && self.payer == payer && self.change == gross
    }

    pub(in super::super) fn matches_input(self, payer: Hash64, gross: u64) -> bool {
        self.payer == payer && self.amount == gross
    }

    pub(in super::super) fn created(self, coin: &UtxoEntry, accepted: u64) -> bool {
        !coin.is_coinbase
            && coin.block_daa_score == accepted
            && coin.amount == self.change
            && p2pkh_mldsa87_payload(&coin.script_public_key) == Some(self.payer)
    }

    pub(in super::super) fn check(&self, coin: &UtxoEntry, daa: u64) -> io::Result<()> {
        if coin.block_daa_score > daa
            || coin.amount != self.amount
            || p2pkh_mldsa87_payload(&coin.script_public_key) != Some(self.payer)
        {
            return Err(invalid("material fee differs from the selected input amount, owner or clock"));
        }
        Ok(())
    }
}

// Carry only the checked transaction projection and the physical coin's
// origin into the selected walk. These inputs have not been spent yet.
pub(in super::super) type TipInputs = [Option<(Leg, u64, bool)>; 2];

fn reopen(
    index: usize,
    tx: &Transaction,
    paid: MaterialPayment,
    daa: u64,
    read: &mut impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
) -> io::Result<(Leg, u64, bool)> {
    let leg = Leg::read(index, tx, paid)?;
    let coin = read(&leg.input)?.ok_or_else(|| invalid("selected material fee input is absent"))?;
    leg.check(&coin, daa)?;
    let input = (leg, coin.block_daa_score, coin.is_coinbase);
    let original = Qf1FilingSource::from_transaction(tx, |_| Some(coin));
    if original.funding != Some((leg.input, leg.payer)) {
        return Err(invalid("selected material fee signature differs"));
    }
    Ok(input)
}

pub(super) fn check_tip(
    vp: &VirtualStateProcessor,
    state: &PalwChainStateV2,
    mut read: impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
) -> io::Result<TipInputs> {
    let tip = state.last_point().ok_or_else(|| invalid("missing material funding view"))?;
    if state.gc2_protocol_manifest()?.is_none() {
        return Ok([None; 2]);
    }
    // An empty service opportunity can be the last selected block.
    // It need not include, or ever be followed by, a material payment.
    turns::check(vp, state, (tip.block, tip.daa_score), &mut read)?;
    let Some(main) = state.qf1_material_payment(tip.block) else { return Ok([None; 2]) };
    let body = vp.restored_supplier_body(state, tip.block)?;
    let transactions = &body.transactions;
    let (award, reference) = Moe2AwardSource::from_transactions_with_carrier(transactions.iter()).map_err(|e| invalid(e.reason()))?;
    if state.gc2_selected_court_v3(award.reference.claim)?.is_none() {
        return Ok([None; 2]);
    }
    let mut candidates = transactions.iter().enumerate().filter(|(_, tx)| {
        tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
            && [REQUEST_TAG, PUBLIC_END_REQUEST_TAG, REPLY_TAG].iter().any(|tag| tx.payload.starts_with(tag.as_slice()))
    });
    let (index, tx) = candidates.next().ok_or_else(|| invalid("selected material receipt lacks a transaction"))?;
    if candidates.next().is_some() || body.header.daa_score != tip.daa_score {
        return Err(invalid("ambiguous selected material receipt or clock"));
    }
    let mut inputs = [Some(reopen(index, tx, main, tip.daa_score, &mut read)?), None];
    if let Some(other) = state.qf1_material_reference_payment(tip.block) {
        if other.input == main.input || other.transaction == main.transaction {
            return Err(invalid("material reference shares the main debit"));
        }
        let index =
            transactions.iter().position(|tx| std::ptr::eq(tx, reference)).ok_or_else(|| invalid("material reference absent"))?;
        inputs[1] = Some(reopen(index, reference, other, tip.daa_score, &mut read)?);
    }
    Ok(inputs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk;

    #[test]
    fn selected_material_input_requires_the_original_gross_owner_and_clock() {
        let h = Hash64::from_u64_word;
        let leg = Leg { id: h(1), ordinal: 1, input: TransactionOutpoint::new(h(2), 0), payer: h(3), amount: 25, change: 20 };
        let coin = |value, owner: Hash64, daa| UtxoEntry::new(value, p2pkh_mldsa87_spk(&owner.as_bytes()), daa, false);
        leg.check(&coin(25, h(3), 10), 10).unwrap();
        for bad in [coin(24, h(3), 10), coin(25, h(4), 10), coin(25, h(3), 11)] {
            assert!(leg.check(&bad, 10).is_err());
        }
    }
}
