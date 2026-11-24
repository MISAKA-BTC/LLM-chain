//! Verify the signed PFS3 and worker coinbase in a saved, single-parent native fixture suffix.
use kaspa_consensus_core::{
    Hash64,
    block::Block,
    hashing::header::pre_pow_hash_64,
    palw_constraint_stream_carriage_v1::palw_staged_verify_mldsa87_v1,
    palw_freeprompt_v3::{PalwReceiptSpendEnvelopeV3, fp_quantum_ticket_v3, fp_spend_id_v3},
    palw_settlement_once_v1::PalwSettlementObligationV1,
};
use kaspa_rpc_core::RpcRawBlock;
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    error::Error,
    io::{self, BufRead},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Points {
    claim: Hash64,
    receipt: Hash64,
    child: Hash64,
    accepting: Hash64,
    anchor: Hash64,
    tip: Hash64,
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut lines = io::stdin().lock().lines();
    let points: Points = serde_json::from_str(&lines.next().ok_or("missing recorded points")??)?;
    let mut parent_by_hash = HashMap::new();
    let mut requested = HashMap::new();
    for line in lines {
        let block = Block::try_from(serde_json::from_str::<RpcRawBlock>(&line?)?)?;
        let hash = block.hash();
        let [parent] = block.header.direct_parents() else { return Err("expected single-parent fixture suffix".into()) };
        if parent_by_hash.insert(hash, *parent).is_some() || parent_by_hash.len() > 12000 {
            return Err("duplicate block or oversized fixture suffix".into());
        }
        if [points.receipt, points.child, points.accepting, points.anchor, points.tip].contains(&hash) {
            if kaspa_consensus_core::merkle::calc_hash_merkle_root(block.transactions.iter()) != block.header.hash_merkle_root {
                return Err("native transaction Merkle root differs from the fixture header".into());
            }
            requested.insert(hash, block);
        }
    }
    let mut current = points.tip;
    let mut path = Vec::new();
    while let Some(parent) = parent_by_hash.get(&current) {
        path.push(current);
        if current == points.receipt {
            break;
        }
        if path.len() > parent_by_hash.len() {
            return Err("cycle in fixture suffix".into());
        }
        current = *parent;
    }
    if !path.ends_with(&[points.accepting, points.child, points.receipt]) || !path.contains(&points.anchor) {
        return Err("payment, acceptance or settlement anchor is outside the recorded chain".into());
    }
    let receipt = requested.get(&points.receipt).ok_or("missing receipt")?;
    if receipt.header.pow_algo_id != kaspa_consensus_core::pow_layer0::POW_ALGO_ID_PALW_RECEIPT_V3 {
        return Err("wrong receipt algorithm".into());
    }
    let header = &receipt.header;
    let env = PalwReceiptSpendEnvelopeV3::decode(&header.palw_commitment)?;
    let spend = &env.spend;
    if spend.claim_id != points.claim {
        return Err("signed receipt names a different claim".into());
    }
    env.validate_stateless_v3(spend.network_domain, pre_pow_hash_64(header), header.timestamp, header.nonce)?;
    env.validate_signature_v3(palw_staged_verify_mldsa87_v1)?;
    let child = &requested[&points.child];
    let cb = child.transactions.first().ok_or("missing paying coinbase")?;
    let source = receipt.transactions.first().ok_or("missing award coinbase")?;
    let output = cb.outputs.first().ok_or("missing worker output")?;
    if !cb.is_coinbase() || !source.is_coinbase() {
        return Err("payment source is not a coinbase".into());
    }
    let len = usize::from(*source.payload.get(18).ok_or("truncated award coinbase")?);
    if len == 0
        || output.script_public_key.script() != source.payload.get(19..19 + len).ok_or("missing worker script")?
        || output.script_public_key.version() != u16::from_le_bytes(source.payload[16..18].try_into()?)
        || output.value == 0
    {
        return Err("worker output differs from the signed block payout script".into());
    }
    let ticket = fp_quantum_ticket_v3(spend.network_domain, spend.beacon_block, points.claim, spend.quantum_index);
    let obligation = PalwSettlementObligationV1::receipt_spend(points.claim, spend.quantum_index);
    println!(
        "{}",
        json!({"claim":points.claim,"receipt":points.receipt,"child":points.child,"workerAcceptingBlock":points.accepting,
        "workerAcceptedDaa":requested[&points.accepting].header.daa_score,"receiptDaa":header.daa_score,"childDaa":child.header.daa_score,
        "quantum":spend.quantum_index,"spendId":fp_spend_id_v3(spend),"ticket":ticket.to_string(),"beacon":spend.beacon_block,
        "obligationId":faster_hex::hex_string(&obligation.id_v1()),"coinbaseTx":cb.id(),"outputIndex":0,"coinbaseAmount":output.value,
        "receiptParentCommitment":header.palw_state_root,"appliedReceiptCommitment":child.header.palw_state_root,
        "anchor":points.anchor,"anchorDaa":requested[&points.anchor].header.daa_score,"tip":points.tip,
        "tipDaa":requested[&points.tip].header.daa_score,"blocksFromAwardThroughTip":path.len()})
    );
    Ok(())
}
