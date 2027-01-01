//! The ordinary input verifier checks the candidate's coins and signatures.
//! The Court fold alone knows which two debits it actually authorized. Bind
//! the two on the disposable result before publishing a block or template.
use super::*;
use kaspa_consensus_core::{mldsa87_primitives::p2pkh_mldsa87_payload, palw_tb1::panel_material::MaterialPayment};
use std::io;

pub(in crate::pipeline::virtual_processor::processor) fn check(
    parent: &PalwChainStateV2,
    next: &PalwChainStateV2,
    current: BlockHash,
    body: &[Transaction],
    view: &impl UtxoView,
) -> io::Result<bool> {
    let paid = next.minimal_supplier_reply_at_tip(current)?;
    reconcile(body, paid, |p| parent.minimal_supplier_lock_owner(p), |p| next.minimal_supplier_lock_owner(p), |p| view.get(p))
}

pub(super) fn reconcile(
    body: &[Transaction],
    paid: Option<[MaterialPayment; 2]>,
    before: impl Fn(TransactionOutpoint) -> io::Result<Option<Hash64>>,
    after: impl Fn(TransactionOutpoint) -> io::Result<Option<Hash64>>,
    coin: impl Fn(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> io::Result<bool> {
    let mut seen = [false; 2];
    let mut claim = None;
    for tx in body {
        for input in &tx.inputs {
            let point = input.previous_outpoint;
            // Includes newly reserved inputs and change from this very
            // body. A release in this fold cannot authorize a parent spend.
            if after(point)?.is_some() {
                return Ok(false);
            }
            let Some(owner) = before(point)? else { continue };
            let Some(legs) = paid else { return Ok(false) };
            let Some(i) = legs.iter().position(|leg| leg.input == point) else { return Ok(false) };
            let leg = legs[i];
            let [change] = tx.outputs.as_slice() else { return Ok(false) };
            if seen[i]
                || tx.inputs.len() != 1
                || tx.id() != leg.transaction
                || (i == 0 && !reply(tx))
                || (i == 1 && !Moe2AwardReference::from_transactions([tx]).is_ok_and(|r| r.claim == owner))
                || claim.replace(owner).is_some_and(|c| c != owner)
                || after(TransactionOutpoint::new(leg.transaction, 0))? != Some(owner)
            {
                return Ok(false);
            }
            // Read the same post-mergeset input as the native verifier.
            // The child independently verifies actual UTXO acceptance.
            let Some(entry) = coin(&point) else { return Ok(false) };
            if entry.is_coinbase
                || leg.fee == 0
                || change.value == 0
                || entry.amount.checked_sub(leg.fee) != Some(change.value)
                || entry.script_public_key != change.script_public_key
                || p2pkh_mldsa87_payload(&entry.script_public_key) != Some(leg.payer)
            {
                return Ok(false);
            }
            seen[i] = true;
        }
    }
    Ok(seen == [paid.is_some(); 2])
}
