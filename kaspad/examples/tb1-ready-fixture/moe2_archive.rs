//! Open worker UTXOs from an already recorded MOE2 EXEC settlement.
use kaspa_consensus_core::{
    Hash64,
    block::Block,
    config::params::Params,
    merkle::calc_hash_merkle_root,
    palw_model_market_v1::moe2::{award_reference::Moe2AwardSource, settlement::Moe2WorkerRelease},
    palw_state_v2::{Moe2ExecAwardV1, Moe2ExecWorkerPayees, PalwBondKeyV2, PalwChainStateV2},
    palw_tb1::exec_close_carrier::{EXEC_CLOSE_CARRIER_TAG, ExecCloseCarrier},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::TransactionOutpoint,
};
use serde::Deserialize;
use std::{fs::File, io::Read};

#[derive(Deserialize)]
struct Opening {
    selected_parent: Hash64,
    close: kaspa_rpc_core::RpcBlock,
    award: kaspa_rpc_core::RpcBlock,
    miner: TransactionOutpoint,
    panel: Vec<(TransactionOutpoint, u64)>,
    worker_start: usize,
    liability_until: u64,
    material_ttl_until: u64,
    retire_not_before: u64,
}

pub(super) fn observe(
    state: &PalwChainStateV2,
    params: &Params,
    committed: Hash64,
    args: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let [path] = args else { return Err("expected original MOE2 archive opening JSON".into()) };
    const LIMIT: u64 = 64 << 20;
    let mut bytes = Vec::new();
    File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err("oversize MOE2 opening".into());
    }
    let opening: Opening = serde_json::from_slice(&bytes)?;
    let close: Block = opening.close.try_into()?;
    let block: Block = opening.award.try_into()?;
    let source = Moe2AwardSource::from_transactions(block.transactions.iter()).map_err(|e| e.reason())?;
    let job = source.reference;
    if close.hash() != job.close
        || calc_hash_merkle_root(close.transactions.iter()) != close.header.hash_merkle_root
        || kaspa_consensus_core::hashing::header::hash(&close.header) != close.hash()
    {
        return Err("MOE2 close archive differs from award's committed close".into());
    }
    let slot = if let Some((_, slot)) = source.open_registration(close.header.daa_score).map_err(|e| e.reason())? {
        slot
    } else {
        let mut bodies = close
            .transactions
            .iter()
            .filter(|t| t.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && t.payload.starts_with(EXEC_CLOSE_CARRIER_TAG));
        let carrier = bodies.next().ok_or("missing original EXEC close")?;
        if bodies.next().is_some() {
            return Err("ambiguous original EXEC close".into());
        }
        ExecCloseCarrier::read_reserved_slot(&close.header, &carrier.payload, job.slot, job.reservation)
            .map_err(|e| format!("invalid original slot: {e:?}"))?
            .1
    };
    let record = state.private_moe2_exec_settlement(&job.claim).ok_or("no recorded MOE2 worker release")?;
    let work = *state.private_moe2_attempt_work(&job.attempt).ok_or("no committed original attempt use")?;
    let total = record.total_reward().ok_or("archived MOE2 allocation exceeds u64")?;
    let release = Moe2WorkerRelease {
        reward: total,
        miner_now: record.reward.miner_now,
        panel_now: record.reward.panel_now,
        liability_until: opening.liability_until,
        signed_hard_deadline: slot.quote.deadline,
        material_ttl_until: opening.material_ttl_until,
        vest_until: record.reward.vest_until,
        retire_not_before: opening.retire_not_before,
    };
    let seats: Vec<_> = opening.panel.into_iter().map(|(bond, amount)| (PalwBondKeyV2(bond), amount)).collect();
    let award = Moe2ExecAwardV1 {
        claim: job.claim,
        position: record.position,
        release,
        slot: &slot,
        work,
        payees: Moe2ExecWorkerPayees { miner: PalwBondKeyV2(opening.miner), panel: &seats },
        worker_start: opening.worker_start,
    };
    let outputs = state
        .recover_private_moe2_worker_outputs(params, opening.selected_parent, &block, job.attempt, &award)
        .map_err(|e| format!("archived MOE2 payment mismatch: {e:?}"))?;
    let outputs: Vec<_> = outputs
        .into_iter()
        .map(|(point, output)| {
            serde_json::json!({
                "txid": point.transaction_id, "index":point.index, "amount":output.value, "script":output.script_public_key,
            })
        })
        .collect();
    println!(
        "{}",
        serde_json::json!({"committedRoot":committed,"awardBlock":block.hash(),"claim":job.claim,
        "reservation":job.reservation,"work":work,"originalReward":total,"minerNow":release.miner_now,
        "panelNow":release.panel_now,"vestUntil":release.vest_until,"workerOutputs":outputs})
    );
    Ok(())
}
