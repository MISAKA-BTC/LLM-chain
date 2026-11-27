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
