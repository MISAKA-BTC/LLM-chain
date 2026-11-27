use kaspa_consensus_core::{Hash64, config::params::Params, palw_state_v2::PalwChainStateV2};
use serde_json::json;

pub(super) fn observe(
    state: &PalwChainStateV2,
    params: &Params,
    committed: Hash64,
    args: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let [claim, attempt, work, model, reservation] = args else {
        return Err("expected CLAIM ATTEMPT WORK MODEL RESERVATION".into());
    };
    let mut attempt_id = [0; 32];
    if attempt.len() != 64 {
        return Err("expected a 32-byte attempt".into());
    }
    faster_hex::hex_decode(attempt.as_bytes(), &mut attempt_id)?;
    let receipt =
        state.moe3_terminal_award(claim.parse()?, &attempt_id).ok_or("terminal award or matching one-use records missing")?;
    if receipt.work != work.parse::<Hash64>()?
        || receipt.model != model.parse::<Hash64>()?
        || receipt.reservation != reservation.parse::<Hash64>()?
    {
        return Err("award differs from the expected job".into());
    }
    receipt.check_conservation()?;
    if receipt.miner_atoms == 0 || receipt.lp_atoms == 0 || receipt.unallocated_cash != 0 {
        return Err("expected a filled MOE3 award with miner and LP POSITION".into());
    }
    println!(
        "{}",
        json!({
            "committedRoot": committed, "genesisHash": params.genesis.hash, "consensusParamsId": params.consensus_params_id().to_string(),
            "claim": claim, "attempt": attempt, "work": work, "model": model, "reservation": reservation,
            "minerTx": receipt.miner.0.transaction_id, "minerIndex": receipt.miner.0.index,
            "source": receipt.source, "awardBlock": receipt.block, "marketTerminal": receipt.market_terminal,
            "coinbaseSompi": receipt.coinbase, "purchaseSompi": receipt.purchase, "lpCashSompi": receipt.lp_cash,
            "panelSompi": receipt.panel, "bftSompi": receipt.bft, "bftPaid": receipt.bft_paid,
            "bftAuthority": receipt.bft_authority, "unallocatedCashSompi": receipt.unallocated_cash,
            "grossAtoms": receipt.gross_atoms.to_string(), "lpAtoms": receipt.lp_atoms.to_string(), "minerAtoms": receipt.miner_atoms.to_string()
        })
    );
    Ok(())
}

pub(super) fn market(state: &PalwChainStateV2, committed: Hash64, args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
    let [model, tx, index] = args else { return Err("expected MODEL MINER_BOND_TX INDEX".into()) };
    let model = model.parse::<Hash64>()?;
    let miner = PalwBondKeyV2(TransactionOutpoint::new(tx.parse()?, index.parse()?));
    let pool = state.moe3_market(model).ok_or("missing native market")?;
    pool.effective_reserve().map_err(|_| "invalid pool supply or reserve")?;
    println!(
        "{}",
        json!({
            "committedRoot":committed, "realCash":pool.real_cash.to_string(), "virtualCash":pool.virtual_cash.to_string(),
            "seedFloor":pool.seed_floor.to_string(), "inventory":pool.inventory.to_string(), "holders":pool.holders.to_string(),
            "retired":pool.retired.to_string(), "issued":pool.issued.to_string(),
            "minerPosition":state.moe3_position_atoms(model, miner).to_string()
        })
    );
    Ok(())
}

/// Recover the funding output from the two block bodies committed by their headers.
pub(super) fn funding(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus::processes::coinbase::CoinbaseManager;
    use kaspa_consensus_core::{
        config::drill::PalwDrillSaltV1,
        hashing::header::hash,
        header::Header,
        merkle::calc_hash_merkle_root,
        palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        palw_state_v2::moe3_award::{TAG, funding_script},
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::Transaction,
    };
    use kaspa_rpc_core::{RpcHeader, RpcTransaction};
    use std::io::Read;
    let [config, source, award, claim, attempt, reservation, cash] = args else {
        return Err("expected CONFIG SOURCE AWARD CLAIM ATTEMPT RESERVATION SOMPI".into());
    };
    let cash: u64 = cash.parse()?;
    let params = super::fixture_params(&PalwDrillSaltV1::from_bytes([31; 32]).unwrap(), config.as_ref(), "fow1-public-final-v1")?;
    let mut bytes = Vec::new();
    const LIMIT: u64 = 64 << 20;
    std::io::stdin().take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err("award body capture exceeds size bound".into());
    }
    let blocks: [(RpcHeader, Vec<RpcTransaction>); 2] = serde_json::from_slice(&bytes)?;
    let mut bodies = Vec::new();
    for ((header, transactions), expected) in blocks.into_iter().zip([source, award]) {
        let header: Header = header.try_into()?;
        let transactions = transactions.into_iter().map(Transaction::try_from).collect::<Result<Vec<_>, _>>()?;
        if hash(&header) != expected.parse::<Hash64>()? || calc_hash_merkle_root(transactions.iter()) != header.hash_merkle_root {
            return Err("award body differs from its pinned header".into());
        }
        bodies.push(transactions);
    }
    let source_tx = bodies[0].first().filter(|t| t.is_coinbase()).ok_or("missing source coinbase")?;
    let award_tx = bodies[1].first().filter(|t| t.is_coinbase()).ok_or("missing award coinbase")?;
    let reference = Moe2AwardReference::from_transactions(&bodies[1]).map_err(|e| e.reason())?;
    if reference.claim != claim.parse::<Hash64>()?
        || faster_hex::hex_string(&reference.attempt) != *attempt
        || reference.reservation != reservation.parse::<Hash64>()?
        || cash == 0
        || bodies[1].iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.as_slice() == TAG).count() != 1
    {
        return Err("candidate funding reference differs from the award".into());
    }
    let script = funding_script(params.genesis.hash, reference);
    let worker = CoinbaseManager::new(
        params.coinbase_payload_script_public_key_max_len,
        params.max_coinbase_payload_len,
        params.deflationary_phase_daa_score,
        params.pre_deflationary_phase_base_subsidy,
        params.target_time_per_block_history(),
    )
    .deserialize_coinbase_payload(&source_tx.payload)?;
    if worker.miner_data.script_public_key != script || worker.subsidy < cash {
        return Err("source subsidy or destination mismatch".into());
    }
    let mut matches = award_tx.outputs.iter().enumerate().filter(|(_, o)| o.script_public_key == script && o.value >= cash);
    let (index, output) = matches.next().ok_or("job funding output missing")?;
    if matches.next().is_some() {
        return Err("ambiguous job funding output".into());
    }
    println!(
        "{}",
        json!({"sourceBlock":source,"awardBlock":award,"sourceCoinbase":source_tx.id(),"fundingTx":award_tx.id(),
        "fundingIndex":index,"outputSompi":output.value,"allocatedSompi":cash,"sourceSubsidy":worker.subsidy,
        "script":faster_hex::hex_string(script.script()),"close":reference.close,"slot":reference.slot})
    );
    Ok(())
}
