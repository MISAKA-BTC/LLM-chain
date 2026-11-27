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
    if receipt.lp_atoms.checked_add(receipt.miner_atoms) != Some(receipt.gross_atoms) {
        return Err("inconsistent market atom allocation".into());
    }
    println!(
        "{}",
        json!({
            "committedRoot": committed, "genesisHash": params.genesis.hash, "consensusParamsId": params.consensus_params_id().to_string(),
            "claim": claim, "attempt": attempt, "work": work, "model": model, "reservation": reservation,
            "source": receipt.source, "awardBlock": receipt.block, "marketTerminal": receipt.market_terminal,
            "coinbaseSompi": receipt.coinbase, "purchaseSompi": receipt.purchase, "lpCashSompi": receipt.lp_cash,
            "panelSompi": receipt.panel, "bftSompi": receipt.bft, "bftPaid": receipt.bft_paid,
            "bftAuthority": receipt.bft_authority, "unallocatedCashSompi": receipt.unallocated_cash,
            "grossAtoms": receipt.gross_atoms.to_string(), "lpAtoms": receipt.lp_atoms.to_string(), "minerAtoms": receipt.miner_atoms.to_string()
        })
    );
    Ok(())
}
