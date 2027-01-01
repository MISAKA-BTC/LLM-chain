//! Same physical units as selected_slots::physical. Include the fixed control
//! proof before signing as well as after sealing. A program disclosure adds
//! its own UTXO work, storage mass and payment, never a second marker.
use super::*;
use crate::{
    mass::{MassCalculator, transaction_estimated_serialized_size},
    tx::PopulatedTransaction,
};
use std::collections::HashSet;

fn add(left: u64, right: u64) -> io::Result<u64> {
    left.checked_add(right).ok_or_else(invalid)
}

fn embedded(kind: Kind) -> u64 {
    match kind {
        Kind::PaidOperator => 2,
        Kind::Register => crate::palw_tb1::direct::DOMAINS.len() as u64,
        Kind::InitialLease | Kind::NextLease => 2 * carriage::SEATS as u64,
        Kind::Vss | Kind::Ready | Kind::Share | Kind::PaidFacts | Kind::PaidG14 | Kind::MinimalSecond => 1,
        Kind::PaidSupply | Kind::PaidFinal => 0,
        Kind::Short | Kind::Authorization | Kind::PaidJob => 3,
        // Original, GC2 binding and two nested owner consents (native and Court).
        Kind::PaidOriginal => 6,
        Kind::Start | Kind::Handover | Kind::ExecFreeze | Kind::Certificate => 0,
    }
}

pub(super) fn measure(
    params: &Params,
    original: &payload::Original,
    txs: &[Transaction],
    fees: &[(Hash64, u64)],
    lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> io::Result<Charge> {
    group(params, original.kind, original.transaction, txs, fees, lookup)
}

fn group(
    params: &Params,
    kind: Kind,
    transaction: Hash64,
    txs: &[Transaction],
    fees: &[(Hash64, u64)],
    mut lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> io::Result<Charge> {
    let members = match kind {
        Kind::ExecFreeze | Kind::PaidSupply => 2,
        Kind::PaidFinal => 3,
        Kind::PaidOriginal => 4,
        _ => 1,
    };
    if txs.len() != members
        || txs.len() != fees.len()
        || txs.iter().filter(|t| t.id() == transaction).count() != 1
    {
        return Err(invalid());
    }
    let mass = MassCalculator::new_with_consensus_params(params);
    let mut seen = HashSet::new();
    let mut compute = 0;
    let mut transient = 0;
    let mut storage = 0;
    let mut bytes = super::super::BYTES as u64;
    let mut io = 0;
    let mut signatures = 1 + carriage::QUORUM as u64 + embedded(kind);
    let mut fee = 0;
    for (tx, &(id, paid)) in txs.iter().zip(fees) {
        if tx.id() != id || !tx.id_is_current() || tx.is_coinbase() || paid == 0 || tx.inputs.is_empty() || tx.outputs.is_empty() {
            return Err(invalid());
        }
        let mut entries = Vec::with_capacity(tx.inputs.len());
        let mut balance = 0;
        for input in &tx.inputs {
            let point = input.previous_outpoint;
            if !seen.insert(point) || input.sig_op_count == 0 || input.signature_script.is_empty() {
                return Err(invalid());
            }
            let entry = lookup(&point).ok_or_else(invalid)?;
            io = add(io, borsh::object_length(&point)? as u64)?;
            io = add(io, borsh::object_length(&entry)? as u64)?;
            signatures = add(signatures, u64::from(input.sig_op_count))?;
            balance = add(balance, entry.amount)?;
            entries.push(entry);
        }
        for (i, output) in tx.outputs.iter().enumerate() {
            if output.value == 0 {
                return Err(invalid());
            }
            let point = TransactionOutpoint::new(id, u32::try_from(i).map_err(|_| invalid())?);
            let entry = UtxoEntry::new(output.value, output.script_public_key.clone(), 0, false);
            io = add(io, borsh::object_length(&point)? as u64)?;
            io = add(io, borsh::object_length(&entry)? as u64)?;
            balance = balance.checked_sub(output.value).ok_or_else(invalid)?;
        }
        let n = mass.calc_non_contextual_masses(tx);
        let c = mass.calc_contextual_masses(&PopulatedTransaction::new(tx, entries)).ok_or_else(invalid)?;
        if balance != paid || c.storage_mass != tx.mass() {
            return Err(invalid());
        }
        compute = add(compute, n.compute_mass)?;
        transient = add(transient, n.transient_mass)?;
        storage = add(storage, c.storage_mass)?;
        fee = add(fee, paid)?;
        bytes = add(bytes, transaction_estimated_serialized_size(tx))?;
    }
    if compute.max(transient).max(storage) > params.max_block_mass {
        return Err(invalid());
    }
    // The stage owner counts signature work, the GC2 reader charges
    // canonical bytes in addition. Header bytes are not transaction mass.
    let retained = super::super::BYTES as u64;
    let resources = Resources([compute, transient, signatures, add(io, bytes)?, bytes, retained]);
    Ok(Charge { resources, storage_mass: storage, signatures, fee_sompi: fee })
}

/// The holder and the candidate verifier already checked the mandate.
/// Price the exact one-input packet against that original selected entry.
pub(super) fn initial(params: &Params, starting: bool, tx: &Transaction, entry: &UtxoEntry) -> io::Result<Charge> {
    let ([input], [change]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else { return Err(invalid()) };
    let paid = entry.amount.checked_sub(change.value).ok_or_else(invalid)?;
    let kind = if starting { Kind::Start } else { Kind::Register };
    group(params, kind, tx.id(), std::slice::from_ref(tx), &[(tx.id(), paid)], |p| {
        (*p == input.previous_outpoint).then(|| entry.clone())
    })
}
