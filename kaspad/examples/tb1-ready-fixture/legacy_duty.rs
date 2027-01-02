//! Archived v9 claim, liability and market observations, and BMR1 retirement readback.
use super::{Hash64, PalwDrillSaltV1};
use kaspa_consensus_core::{
    config::{
        drill::{palw_t12_drill_cards_v1, palw_t12_drill_premine_outpoint_v1},
        params::Params,
    },
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2, PalwClaimPhaseV2, PalwClaimSourceV2},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(super) fn observe(params: &Params, state: &PalwChainStateV2, committed: Hash64, args: &[String]) -> Result<()> {
    use kaspa_consensus_core::palw_security_certification_v1::*;
    let [id, card] = args else { return Err("expected claim id and actor card".into()) };
    if !params.private_paid_qf1() {
        return Err("requires isolated paid v9 genesis".into());
    }
    let id: Hash64 = id.parse()?;
    let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
    let cards = palw_t12_drill_cards_v1(&salt);
    let actor = cards.get(card.parse::<usize>()?).ok_or("unknown fixture card")?;
    let bond = PalwBondKeyV2(palw_t12_drill_premine_outpoint_v1(&salt, actor.premine_index));
    let daa = state.last_point().ok_or("missing applied state")?.daa_score;
    let claim = state.claim(&id);
    let mut collection = None;
    if let Some(claim_row) = claim {
        let judgement = kaspa_consensus_core::palw_state_v2::palw_court_conviction_offence_id_v1(&claim_row.bond.0, &id);
        if let Some(charged) = state.bmr1_court_collection(judgement) {
            let conviction = state.consumed_offence(&judgement).ok_or("Court collection has no consumed conviction")?;
            if conviction.kind != kaspa_consensus_core::palw_offence_v1::PalwOffenceKindV1::CourtConviction
                || conviction.claim_id != id
                || conviction.accused != claim_row.bond.0
                || charged.claim != id
                || charged.funding != claim_row.bond
                || charged.offence.model != claim_row.class_id
                || charged.offence.collected == 0
                || conviction.collected != charged.offence.collected
                || charged.finder_allocation.checked_add(charged.initial_burn) != Some(charged.offence.collected)
            {
                return Err("Court collection differs from the original claim, consumed conviction or collateral split".into());
            }
            collection = Some((
                charged.offence.collected,
                serde_json::json!({
                    "judgement":judgement,"claim":id,"model":claim_row.class_id,"fundingBond":charged.funding.0.to_string(),
                    "acceptedDaa":conviction.accepted_daa,"collectedSompi":charged.offence.collected,
                    "finderAllocationSompi":charged.finder_allocation,"initialBurnSompi":charged.initial_burn,
                    "firstLotIndex":charged.lot_index,"firstLotSequence":charged.lot_sequence,"plan":charged.offence.plan
                }),
            ));
        }
    }
    let exam = palw_certification_id_v1(&id);
    let row: Option<PalwClaimCertificationRowV1> = state
        .kernel_route_state_v1()
        .and_then(|r| r.aux_row(PALW_SECURITY_CERTIFICATION_TABLE_V1, &certification_claim_key_v1(&exam)));
    let verifier = kaspa_consensus_core::palw_kernel_route_v1::palw_kernel_bond_id_v1(&bond);
    use kaspa_consensus_core::palw_g14_lane_closure_v1::{
        PALW_G14_LANE_CLOSURE_TABLE_V1, PalwKernelSignerLockRowV1, palw_native_attestor_lock_key_v1,
    };
    let attestor_lock: Option<PalwKernelSignerLockRowV1> = state.kernel_route_state_v1().and_then(|route| {
        route.aux_row(PALW_G14_LANE_CLOSURE_TABLE_V1, &palw_native_attestor_lock_key_v1(&verifier, id.as_byte_slice()))
    });
    if attestor_lock.as_ref().is_some_and(|lock| lock.claim != id.as_bytes() || lock.seat != bond) {
        return Err("attestor liability lock differs from selected verifier or claim".into());
    }
    let lot = state.bmr1_gate_c_lot(id, bond);
    let gate_c_lot = if let Some(lot) = lot {
        let source = state.bmr1_source(bond).ok_or("Gate C lot has no funding source")?;
        let backing = state.bond(&bond).ok_or("Gate C lot has no backing bond")?;
        if !claim.is_some_and(|c| c.class_id == lot.model)
            || source.funding != bond
            || source.owner != lot.owner
            || backing.operator_id != lot.owner
            || (lot.held && lot.remaining > source.reserved)
        {
            return Err("Gate C lot and selected claim, model or funding source differ".into());
        }
        Some(serde_json::json!({
            "claim":id,"model":lot.model,"verifier":Hash64::from_bytes(verifier),"fundingBond":lot.funding.0.to_string(),
            "owner":lot.owner,"index":lot.index,"sequence":lot.sequence,"held":lot.held,
            "remainingSompi":lot.remaining,"liabilityUntilDaa":lot.liability_until
        }))
    } else {
        None
    };
    let positive_attestation = row.as_ref().is_some_and(|r| {
        r.claim == id.as_bytes()
            && claim.is_some_and(|c| c.class_id.as_bytes() == r.class_id)
            && r.draws.contains(&verifier)
            && r.attestations.iter().any(|a| {
                a.verifier == verifier
                    && matches!(a.verdict, kaspa_consensus_core::palw_model_eligibility_v1::PalwEligibilityVerdictV1::Reproduced)
                    && a.transcript != [0; 64]
            })
    });
    let mut available_attestor_cards = Vec::new();
    if let Some(cert) = row.as_ref().filter(|r| r.anchor.is_some() && r.outcome.is_none() && daa < r.deadline_daa) {
        for (index, card) in cards.iter().enumerate() {
            let candidate = PalwBondKeyV2(palw_t12_drill_premine_outpoint_v1(&salt, card.premine_index));
            let id = kaspa_consensus_core::palw_kernel_route_v1::palw_kernel_bond_id_v1(&candidate);
            if claim.is_some_and(|r| r.bond != candidate)
                && cert.draws.contains(&id)
                && !cert.attestations.iter().any(|a| a.verifier == id)
            {
                available_attestor_cards.push(index);
            }
        }
    }
    let unspent = claim.and_then(|x| match &x.source {
        PalwClaimSourceV2::FreePrompt { quanta, spent } => Some((*quanta as usize).saturating_sub(spent.len())),
        _ => None,
    });
    println!(
        "{}",
        serde_json::json!({
            "committedRoot":committed,"daa":daa,"claim":id,"present":claim.is_some(),"unspent":unspent,
            "final":claim.is_some_and(|x|matches!(x.phase,PalwClaimPhaseV2::Final{..})),
            "panel":state.panel(&id).is_some(),"publicFilerActivation":params.palw_legacy_public_filer_v1.map(|f| f.daa_score()),
            "voided":claim.is_some_and(|x|matches!(x.phase,PalwClaimPhaseV2::Voided{..})),
            "drawResolved":row.as_ref().is_some_and(|r| r.anchor.is_some()),
            "certificationClosed":row.as_ref().is_some_and(|r| r.outcome.is_some() || (r.anchor.is_some() && daa >= r.deadline_daa)),
            "availableAttestorCards":available_attestor_cards,
            "drawn":row.as_ref().is_some_and(|r|r.draws.contains(&verifier)),
            "attested":row.as_ref().is_some_and(|r|r.attestations.iter().any(|a|a.verifier==verifier)),
            "positiveAttestation":positive_attestation,"gateCLot":gate_c_lot,
            "attestorLockSompi":attestor_lock.map(|lock|lock.amount),
            "gateCLotSompi":lot.filter(|l|l.held).map(|l|l.remaining),
            "traceRetentionDaa":claim.map(|r|r.trace_retention_daa),
            "liabilityExpiryDaa":state.panel_liability(&id).map(|r|r.expiry_daa),
            "firstPostFinalGainSompi":state.panel_liability(&id).filter(|r|r.free_prompt && r.voided_daa.is_none() && r.void_reason.is_none())
                .filter(|_|claim.is_some_and(|r|matches!(r.phase,PalwClaimPhaseV2::Final{..})))
                .map(|r|r.g_res_sompi.saturating_add(u128::from(r.escrowed_reward)).to_string()),
            "reserved":state.legacy_dispute_reservation_v1(&id,&bond).is_some(),
            "collectedSompi":collection.as_ref().map(|(amount,_)|amount),
            "courtCollection":collection.as_ref().map(|(_,receipt)|receipt)
        })
    );
    Ok(())
}

pub(super) fn retirement(params: &Params, state: &PalwChainStateV2, committed: Hash64, args: &[String]) -> Result<()> {
    let [model, case] = args else {
        return Err("expected model and case".into());
    };
    if !params.private_paid_qf1() {
        return Err("requires isolated paid v9".into());
    }
    let model: Hash64 = if model == "genesis-qwen25-a16-8k" {
        use kaspa_consensus_core::config::params::{PALW_T12_GENESIS_QWEN25_A16_8K_ARTIFACT_ROOT, PALW_T12_NARROW_DENSE_N_CTX};
        let id = kaspa_consensus_core::palw_context_ladder::palw_a16_context_row_profile_v7(PALW_T12_NARROW_DENSE_N_CTX)
            .map_err(|e| format!("cannot resolve the genesis 8K class: {e:?}"))?
            .shape_profile_id();
        if !state
            .class(&id)
            .is_some_and(|x| x.registrant_bond.is_none() && x.artifact_root == PALW_T12_GENESIS_QWEN25_A16_8K_ARTIFACT_ROOT)
        {
            return Err("the expected 8K genesis registration is missing from this source".into());
        }
        id
    } else {
        model.parse()?
    };
    let case: Hash64 = case.parse()?;
    let active = state.retirement_review(model).filter(|r| r.terms.case_id == case);
    let retired = state.bmr1_retirement(model).filter(|r| r.ballot.case_id == case);
    println!(
        "{}",
        serde_json::json!({"committedRoot":committed,"model":model,"caseId":case,
        "opening":active.map(|r|r.block),"terminal":retired.map(|r|r.block),
        "burnedSompi":retired.and_then(|r|r.burned_misaka_sompi()).map(|n|n.to_string()),
        "quorum":retired.map(|r|Hash64::from_bytes(r.quorum)),"poolLive":state.moe3_market(model).is_some()})
    );
    Ok(())
}

fn market_line(state: &PalwChainStateV2) -> Result<Hash64> {
    use kaspa_consensus_core::config::params::{PALW_T12_DENSE_N_CTX, PALW_T12_GENESIS_QWEN25_A16_2M_ARTIFACT_ROOT};
    let id = kaspa_consensus_core::palw_context_ladder::palw_a16_context_row_profile_v7(PALW_T12_DENSE_N_CTX)
        .map_err(|e| format!("2M genesis class: {e:?}"))?
        .shape_profile_id();
    if !state
        .class(&id)
        .is_some_and(|x| x.registrant_bond.is_none() && x.artifact_root == PALW_T12_GENESIS_QWEN25_A16_2M_ARTIFACT_ROOT)
    {
        return Err("missing 2M genesis registration".into());
    }
    Ok(id)
}

pub(super) fn market(params: &Params, state: &PalwChainStateV2, committed: Hash64) -> Result<()> {
    if !params.private_paid_qf1() {
        return Err("expected isolated v9".into());
    }
    let model = market_line(state)?;
    let row = state.model_market(&model);
    let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
    let point = kaspa_consensus_core::config::drill::palw_t12_drill_premine_outpoint_v1(
        &salt,
        kaspa_consensus_core::config::premine::MAIN_PREMINE_INDEX,
    );
    let now = state.last_point().ok_or("missing applied point")?.daa_score;
    let seed = kaspa_consensus_core::palw_model_market_v1::palw_model_seed_min_sompi(params.palw_model_seed_v2_active_at(now));
    let coins = kaspa_consensus_core::config::drill::palw_t12_drill_genesis_utxos_v1(&salt);
    let input = coins.get(&point).ok_or("missing fixture main wallet")?;

    println!(
        "{}",
        serde_json::json!({"committedRoot":committed,"model":model,"present":row.is_some(), "main":point,"amount":input.amount,"script":input.script_public_key, "daa":input.block_daa_score,"coinbase":input.is_coinbase,"openingSompi":seed,
        "seedSompi":row.map(|r|r.seed_sompi),"pledgedSompi":row.map(|r|r.seed_pledged_sompi),
        "seededBy":row.map(|r|r.seeded_by),"openedDaa":row.map(|r|r.opened_daa)})
    );
    Ok(())
}
