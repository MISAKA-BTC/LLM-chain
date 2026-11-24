//! Recheck a selected, signed private receipt against its later committed spend ledger.
use kaspa_consensus_core::{
    Hash64,
    config::drill::PalwDrillSaltV1,
    hashing::header::{hash, pre_pow_hash_64},
    header::Header,
    palw_constraint_stream_carriage_v1::palw_staged_verify_mldsa87_v1,
    palw_fp_admission_v3::{PalwFpAdmissionV3Error, check_palw_receipt_spend_admission_v4},
    palw_fp_beacon_v3::{PalwChainBlockFactV3, derive_beacon_fact_to_genesis_v3, derive_beacon_fact_v3},
    palw_freeprompt_v3::{PalwReceiptSpendEnvelopeV3, fp_draw_slot_v3, fp_quantum_ticket_v3},
    palw_mode_v2::PalwConsensusMode,
    palw_rfc0018_v1::palw_fp_receipt_clock_v2,
    palw_security_certification_v1::{
        PALW_SECURITY_CERTIFICATION_TABLE_V1, PalwClaimCertificationRowV1, certification_claim_key_v1, palw_certification_id_v1,
    },
    palw_state_v2::{
        PalwBlockContextV2, PalwClaimPhaseV2, PalwClaimSourceV2, PalwFpPricingV1, PalwStateCarriageV2,
        palw_fp_quantum_receipt_target_v1,
    },
};
use kaspa_rpc_core::RpcHeader;
use kaspad_lib::private_integration::PrivateProtectedClaimProfileV3;
use serde::Deserialize;
use serde_json::json;
use std::{
    error::Error,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Capture {
    policy: PathBuf,
    salt: String,
    genesis: Hash64,
    consensus_params_id: String,
    claim: Hash64,
    receipt: RpcHeader,
    award_parent_root: Hash64,
    subsidy: u64,
    payout_accepted_daa: u64,
    root: Hash64,
    state_point: Hash64,
    ancestors: Vec<Ancestor>,
}
#[derive(Deserialize)]
struct Ancestor {
    block: Hash64,
    daa: u64,
    algo: u8,
}

fn bounded(path: &Path, limit: u64) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err("private audit input exceeds its bound".into());
    }
    Ok(bytes)
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [report, bytes, before] = args.as_slice() else {
        return Err("expected CAPTURE.json POST-STATE.borsh AWARD-PARENT.borsh".into());
    };
    let capture: Capture = serde_json::from_slice(&bounded(report.as_ref(), 8 << 20)?)?;
    let salt: PalwDrillSaltV1 = capture.salt.parse()?;
    let params = PrivateProtectedClaimProfileV3::read(&capture.policy)?.params_v3(&salt)?;
    if !params.has_tfo3_model_genesis()
        || params.genesis.hash != capture.genesis
        || params.consensus_params_id().to_string() != capture.consensus_params_id
    {
        return Err("snapshot does not belong to the supplied private TFO3 genesis and policy".into());
    }
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err("missing PALW rules".into()) };
    let carriage: PalwStateCarriageV2 = borsh::from_slice(&bounded(bytes.as_ref(), 64 << 20)?)?;
    let point = carriage.last_point.ok_or("missing state point")?;
    if point.block != capture.state_point {
        return Err("carriage point differs from the observed parent".into());
    }
    let canonical = params.palw_canonical_work_daa();
    let weightless = params.palw_uncertified_weightless.is_some_and(|f| f.is_active(point.daa_score));
    let state = carriage.into_state_v3(&bundle.state, Some(capture.root), weightless, canonical)?;
    let header: Header = (&capture.receipt).try_into()?;
    let pre: PalwStateCarriageV2 = borsh::from_slice(&bounded(before.as_ref(), 64 << 20)?)?;
    let pre_point = pre.last_point.ok_or("award parent lacks applied point")?;
    if capture.ancestors.first().map(|a| a.block) != Some(pre_point.block) || !header.direct_parents().contains(&pre_point.block) {
        return Err("award parent differs from selected ancestry".into());
    }
    let pre_weightless = params.palw_uncertified_weightless.is_some_and(|f| f.is_active(pre_point.daa_score));
    let parent = pre.into_state_v3(&bundle.state, Some(capture.award_parent_root), pre_weightless, canonical)?;
    let committed = kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2(&parent, &params);
    if committed != header.palw_state_root {
        return Err("award header does not commit to the supplied pre-spend state".into());
    }
    if hash(&header) != capture.receipt.hash || header.pow_algo_id != kaspa_consensus_core::pow_layer0::POW_ALGO_ID_PALW_RECEIPT_V3 {
        return Err("receipt header hash or lane differs".into());
    }
    let domain =
        kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(capture.genesis));
    let envelope = PalwReceiptSpendEnvelopeV3::decode(&header.palw_commitment)?;
    envelope.validate_stateless_v3(domain, pre_pow_hash_64(&header), header.timestamp, header.nonce)?;
    envelope.validate_signature_v3(palw_staged_verify_mldsa87_v1)?;
    let spend = &envelope.spend;
    if spend.claim_id != capture.claim {
        return Err("header spends another claim".into());
    }
    let claim = state.claim(&capture.claim).ok_or("claim unavailable")?;
    let PalwClaimPhaseV2::Final { final_daa } = claim.phase else { return Err("claim is not Final".into()) };
    let cert = state
        .kernel_route_state_v1()
        .and_then(|r| {
            r.aux_row::<PalwClaimCertificationRowV1>(
                PALW_SECURITY_CERTIFICATION_TABLE_V1,
                &certification_claim_key_v1(&palw_certification_id_v1(&capture.claim)),
            )
        })
        .ok_or("missing Gate C row")?;
    let (outcome, cert_daa) = cert.outcome.ok_or("undecided Gate C")?;
    if !outcome.certifies()
        || cert.claim != capture.claim.as_bytes()
        || cert.final_daa != final_daa
        || cert.draws.contains(&cert.producer_bond)
    {
        return Err("independent Gate C row differs".into());
    }
    let clock = palw_fp_receipt_clock_v2(&bundle.state, &state, &capture.claim, claim, final_daa)?;
    let maturity = bundle.freeprompt.receipt_maturity_daa();
    let slot = fp_draw_slot_v3(clock, maturity).ok_or("invalid slot")?;
    let k = params.palw_beacon_fold.filter(|f| f.activation.is_active(slot)).map_or(1, |f| f.k);
    let ancestors = capture.ancestors.iter().map(|x| PalwChainBlockFactV3 { block: x.block, daa_score: x.daa, pow_algo_id: x.algo });
    let beacon = if capture.ancestors.last().is_some_and(|a| a.block == capture.genesis) {
        derive_beacon_fact_to_genesis_v3(slot, bundle.algorithm_id, k, ancestors)?
    } else {
        derive_beacon_fact_v3(slot, bundle.algorithm_id, k, ancestors)?
    };
    if beacon.beacon_block != spend.beacon_block {
        return Err("recomputed beacon differs from signed receipt".into());
    }
    let mut pricing = PalwFpPricingV1::of(&bundle.state, canonical);
    pricing.private_short_award = params.has_tfo3_short_award_genesis();
    let candidate = PalwBlockContextV2 {
        block: header.hash,
        blue_score: header.blue_score,
        daa_score: header.daa_score,
        subsidy: capture.subsidy,
    };
    let spend_id = check_palw_receipt_spend_admission_v4(
        &parent,
        &candidate,
        maturity,
        bundle.freeprompt.receipt_use_window_daa(),
        &beacon,
        &envelope,
        Some(&pricing),
        Some(&bundle.state),
    )?;
    let pre_claim = parent.claim(&capture.claim).ok_or("award parent lacks claim")?;
    let PalwClaimSourceV2::FreePrompt { quanta, .. } = pre_claim.source else { return Err("expected a free-prompt receipt".into()) };
    let target = palw_fp_quantum_receipt_target_v1(&parent, pre_claim, quanta, &pricing).ok_or("missing receipt target")?;
    let ticket = fp_quantum_ticket_v3(domain, beacon.beacon_block, capture.claim, spend.quantum_index);
    match check_palw_receipt_spend_admission_v4(
        &state,
        &point,
        maturity,
        bundle.freeprompt.receipt_use_window_daa(),
        &beacon,
        &envelope,
        Some(&pricing),
        Some(&bundle.state),
    ) {
        Err(PalwFpAdmissionV3Error::QuantumAlreadySpent { claim, index })
            if claim == capture.claim && index == spend.quantum_index => {}
        other => return Err(format!("unexpected native spend admission: {other:?}").into()),
    }
    let hex = |id: &[u8; 64]| faster_hex::hex_string(id);
    let payout_age = point.daa_score.checked_sub(capture.payout_accepted_daa).ok_or("payout acceptance is later than the audit")?;
    let attestations: Vec<_> = cert.attestations.iter().map(|a| json!({
        "verifier": hex(&a.verifier), "verdict": format!("{:?}", a.verdict), "attestedDaa": a.attested_daa, "transcript": hex(&a.transcript)
    })).collect();
    println!(
        "{}",
        json!({"stateRoot":capture.root,"statePoint":point.block,"receipt":header.hash,"claim":capture.claim,
        "quantumIndex":spend.quantum_index,"spendId":spend_id,"ticket":ticket.to_string(),"target":target.to_string(),
        "payoutMaturity":{"acceptedDaa":capture.payout_accepted_daa,"ageDaa":payout_age,"classicFloorDaa":params.coinbase_maturity(),
        "maturityWithoutAnchorDaa":params.coinbase_spend_maturity(),"classicFloorReached":payout_age>=params.coinbase_maturity(),
        "spendableWithoutAnchor":payout_age>=params.coinbase_spend_maturity()},"awardParentRoot":capture.award_parent_root,"awardParent":pre_point.block,"nativeAdmissionError":"QuantumAlreadySpent","beacon":beacon.beacon_block,
        "gateC":{"finalDaa":final_daa,"certifiedDaa":cert_daa,"drawnDaa":cert.drawn_daa,"producerBond":hex(&cert.producer_bond),
        "draws":cert.draws.iter().map(hex).collect::<Vec<_>>(),"attestations":attestations,"positivePositions":cert.positive_positions()}})
    );
    Ok(())
}
