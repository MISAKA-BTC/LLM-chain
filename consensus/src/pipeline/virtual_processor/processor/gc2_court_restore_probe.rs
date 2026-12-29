//! Isolated Devnet-only diagnostic. Reuse the authenticated source objects in
//! the ordinary restore pass. Never request additional history, tokens, signer
//! material or an input frame. No observation can authorize an import.
use super::{Deadlines, Hash64, HistoryWork, NativeChainStateV1, VirtualStateProcessor};
use kaspa_consensus_core::{
    network::NetworkType, palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_tb1::exec_registration::ExecRegistration,
};
use serde_json::{Value, json};

pub(super) fn target(processor: &VirtualStateProcessor) -> Option<Hash64> {
    if processor.native_redemption_params_v33.net.network_type != NetworkType::Devnet {
        return None;
    }
    let id = std::env::var("MISAKA_T13_COURT_READBACK_CLAIM").ok()?;
    id.parse::<Hash64>().ok().filter(|claim| *claim != Hash64::default() && claim.to_string() == id)
}

pub(super) fn capture(
    processor: &VirtualStateProcessor,
    state: &NativeChainStateV1,
    reference: Moe2AwardReference,
    registration: &ExecRegistration<'_>,
    work: &HistoryWork,
    clock: Deadlines,
) -> Option<Value> {
    let tip = state.last_point()?;
    let profile = processor.native_redemption_params_v33.isolated_gc2_profile_at(tip.daa_score)?;
    if profile.public_activation_id().is_some() {
        return None;
    }
    let claim = reference.claim;
    let split = registration.split_filing_policy.map(|p| {
        json!({
            "cases":p.cases_per_claim,"witnessBytes":p.witness_bytes,"chunkBytes":p.chunk_bytes,"minFeePerPart":p.min_fee_per_part,
        })
    });
    // notice_until may legitimately change with a post-Final fold.
    let contract = json!({
        "claim":claim,"origin":work.original_block,"close":reference.close,"slot":reference.slot,"reservation":reference.reservation,
        "registration":Hash64::from_bytes(registration.key),"job":work.job,"jobTokens":registration.job_tokens,
        "workKey":work.selected_gc2_work_key()?,"roots":work.roots,"counts":work.counts,
        "offer":state.minimal_review_original_offer(claim).ok().flatten().map(|offer|offer.id()),
        "accepted":clock.accepted,"deadline":registration.deadline_exclusive_daa,
        "hardUntil":clock.hard_until,"materialUntil":clock.material_until,"liabilityUntil":clock.liability_until,
        "evidenceBytes":clock.evidence_bytes,"sourceBodyBytes":clock.source_body_bytes,"maxPositionTiles":clock.max_position_tiles,
        "courtV3":registration.court_v3.is_some(),"split":split,
    });
    let status = json!({
        "noticeUntil":clock.notice_until,"approval":state.qf1_panel_approval_block(claim),
        "outcome":state.qf1_court_outcome(claim).map(|value|format!("{value:?}")),
        "splitOpen":state.qf1_split_open(claim),"blocksAward":state.qf1_terminal_blocks_award(claim),
        "refutation":state.qf1_first_refutation(claim).is_some(),
    });
    Some(json!({
        "schema":1,"genesis":processor.genesis.hash,"profile":profile.id(),"tip":tip.block,"daa":tip.daa_score,
        "palw":processor.palw_committed_root_v1(state),"contract":contract,"status":status,
    }))
}

// Emit only after all subsequent checks of the corresponding entry point.
// "staged" is explicitly NOT a successful import or a published state.
pub(crate) fn report(stage: &'static str, observed: Option<Value>) {
    if let Some(mut record) = observed {
        record["stage"] = Value::from(stage);
        kaspa_core::info!("T13_COURT_READBACK {record}");
    }
}
