//! Local funding and template policy. Does not change block acceptance.
use crate::{
    Hash64, acceptance_data::AcceptanceData, block::BlockTransactionsV3, palw_tb1::vss_public::successor_ready::COMMON_JOINT_TAG,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction,
};
use std::{io, sync::Arc};
fn matches(tx: &Transaction, assignment: Hash64, tag: &[u8; 8]) -> bool {
    tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.strip_prefix(tag) == Some(assignment.as_byte_slice())
}

/// Caller pins a single parent and checks the original joint window first.
/// Missing history cannot authorize payment from an independent input.
pub fn history_unpaid(
    tip: Hash64,
    assignment: Hash64,
    ready: u64,
    score: impl Fn(Hash64) -> io::Result<u64>,
    parent: impl Fn(Hash64) -> io::Result<Hash64>,
    acceptance: impl Fn(Hash64) -> io::Result<Arc<AcceptanceData>>,
    transactions: impl Fn(Hash64) -> io::Result<BlockTransactionsV3>,
) -> io::Result<bool> {
    unpaid_for(COMMON_JOINT_TAG, tip, assignment, ready, score, parent, acceptance, transactions)
}

pub fn edge_unpaid(
    tip: Hash64,
    commitment: Hash64,
    ready: u64,
    score: impl Fn(Hash64) -> io::Result<u64>,
    parent: impl Fn(Hash64) -> io::Result<Hash64>,
    acceptance: impl Fn(Hash64) -> io::Result<Arc<AcceptanceData>>,
    transactions: impl Fn(Hash64) -> io::Result<BlockTransactionsV3>,
) -> io::Result<bool> {
    unpaid_for(
        crate::palw_tb1::common_role::handover::generation::edge_contract::anchor::observed_joint::TAG,
        tip,
        commitment,
        ready,
        score,
        parent,
        acceptance,
        transactions,
    )
}

fn unpaid_for(
    tag: &[u8; 8],
    tip: Hash64,
    assignment: Hash64,
    ready: u64,
    score: impl Fn(Hash64) -> io::Result<u64>,
    parent: impl Fn(Hash64) -> io::Result<Hash64>,
    acceptance: impl Fn(Hash64) -> io::Result<Arc<AcceptanceData>>,
    transactions: impl Fn(Hash64) -> io::Result<BlockTransactionsV3>,
) -> io::Result<bool> {
    let mut cursor = tip;
    let mut blue = score(cursor)?;
    // The tip itself is not in its own acceptance data.
    if blue > ready && transactions(tip)?.iter().any(|t| matches(t, assignment, tag)) {
        return Ok(false);
    }
    // Walk only the open joint interval, already checked against the signed
    // freeze Blue and release DAA by authorized_packet. Never infer a receipt.
    while blue > ready {
        let data = acceptance(cursor)?;
        for block in data.iter().filter(|b| !b.accepted_transactions.is_empty()) {
            let body = transactions(block.block_hash)?;
            for entry in &block.accepted_transactions {
                let tx = body
                    .get(entry.index_within_block as usize)
                    .filter(|tx| tx.id() == entry.transaction_id)
                    .ok_or_else(|| io::Error::other("inconsistent joint fee acceptance history"))?;
                if matches(tx, assignment, tag) {
                    return Ok(false);
                }
            }
        }
        cursor = parent(cursor)?;
        let prior = score(cursor)?;
        if prior >= blue {
            return Err(io::Error::other("inconsistent joint fee ancestry"));
        }
        blue = prior;
    }
    Ok(blue == ready)
}
