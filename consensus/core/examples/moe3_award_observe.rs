//! Read one completed private market award from a native peer carriage on stdin.
use kaspa_consensus_core::{Hash64, palw_state_v2::PalwStateCarriageV2};
use serde_json::json;
use std::{
    error::Error,
    io::{self, Read},
};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [parent, claim, attempt, work, model, reservation] = args.as_slice() else {
        return Err("expected PARENT CLAIM ATTEMPT WORK MODEL RESERVATION".into());
    };
    let mut attempt_id = [0; 32];
    if attempt.len() != 64 {
        return Err("expected a 32-byte attempt".into());
    }
    faster_hex::hex_decode(attempt.as_bytes(), &mut attempt_id)?;
    let mut bytes = Vec::new();
    const LIMIT: u64 = 64 << 20;
    io::stdin().take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err("carriage exceeds size limit".into());
    }
    let state: PalwStateCarriageV2 = borsh::from_slice(&bytes)?;
    if state.last_point.as_ref().map(|p| p.block) != Some(parent.parse::<Hash64>()?) {
        return Err("carriage parent mismatch".into());
    }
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
