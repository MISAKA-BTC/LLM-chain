//! Legacy BASE0 receipt, selected verifier and public Court carriers for the v9 archival cut.
use super::*;
use kaspa_consensus_core::{
    config::{
        Config,
        drill::{palw_t12_drill_cards_v1, palw_t12_drill_premine_outpoint_v1},
        params::Params,
    },
    palw_backend::{PalwClaimRootsV1, PalwExecutionBackendV1, PalwMaterialVerdictV1},
    palw_freeprompt_v3::*,
    palw_lifecycle_objects_v2::{PALW_LIFECYCLE_TX_VERSION_V2, PalwLifecycleTxPayloadV2},
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2, PalwClaimPhaseV2, PalwClaimSourceV2, PalwConsensusObjectV2 as Object},
    tx::{TransactionOutpoint, UtxoEntry},
};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_base0::{backend::Base0Backend, classes::resolve_class_v1};
use serde::Deserialize;
use std::{error::Error, path::PathBuf};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    card: usize,
    fee_card: usize,
    fee_point: TransactionOutpoint,
    fee_entry: kaspa_rpc_core::RpcTransactionOutput,
    fee_daa: u64,
    fee_cap: u64,
    stage: Stage,
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Stage {
    Open { material_dir: PathBuf, nonce: [u8; 32] },
    Attest { claim: Hash64, material: PathBuf },
    Reserve { claim: Hash64 },
    Prosecute { claim: Hash64, material: PathBuf, leaf: u64 },
}
fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err("legacy fixture input exceeds its byte budget".into());
    }
    Ok(bytes)
}
fn lifecycle(object: Object) -> Result<Vec<u8>> {
    Ok(borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object })?)
}
pub(super) fn build(params: &Params, state: &PalwChainStateV2, committed: Hash64, args: &[String]) -> Result<()> {
    let [request] = args else {
        return Err("expected one legacy duty request JSON".into());
    };
    let request: Request = serde_json::from_slice(&read(request.as_ref(), 65536)?)?;
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err("missing PALW rules".into());
    };
    if !params.private_paid_qf1() {
        return Err("requires the isolated v9 paid profile".into());
    }
    let point = state.last_point().ok_or("missing applied tip")?;
    let now = point.daa_score;
    let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
        params.net.to_string().as_bytes(),
        Some(params.genesis.hash),
    );
    let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
    let cards = palw_t12_drill_cards_v1(&salt);
    let actor = cards.get(request.card).ok_or("unknown fixture signer")?;
    let signer = PalwBondKeyV2(palw_t12_drill_premine_outpoint_v1(&salt, actor.premine_index));
    let owner = state.bond(&signer).ok_or("missing signing bond")?;
    if owner.pubkey != actor.bond.pubkey {
        return Err("selected ledger has another signing key".into());
    }
    let key = actor.bond.keypair();
    let sign = |message: &[u8], context: &[u8]| -> Result<Vec<u8>> {
        Ok(ml_dsa_87::sign(&key.signing_key, message, context, super::paid_qf1::randomness()?)
            .map_err(|_| "legacy duty signature refused")?
            .as_ref()
            .to_vec())
    };
    let floor = bundle.base_class_id;
    let root = state.class(&floor).ok_or("missing BASE0 class")?.artifact_root;
    let backend = Base0Backend::new(resolve_class_v1(&bundle.court, floor, root, &[]).map_err(|e| format!("{e:?}"))?)
        .with_step_ladder_cap(bundle.court.max_step_leaf_count())
        .with_prompt_ids_form(params.palw_prompt_ids_form_v1());
    let mut subnet = kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;
    let claim_of = |claim| {
        state
            .claim(&claim)
            .filter(|r| r.class_id == floor && matches!(r.source, PalwClaimSourceV2::FreePrompt { .. }))
            .ok_or("expected an independent accepted BASE0 free-prompt claim")
    };
    let load = |path: &Path, id, attest: bool| -> Result<_> {
        let row = claim_of(id)?;
        let capture = palw_fp_capture_decode_v1(&read(path, 64 << 20)?, backend.prompt_ids_form()).ok_or("invalid FPC1 capture")?;
        let job = &capture.material.job;
        if job.class_id != floor || job.network_domain != network || job.executor_bond != row.bond.0 {
            return Err("capture differs from the accepted claim".into());
        }
        let roots = PalwClaimRootsV1 {
            execution_root: row.execution_root,
            trace_root: row.trace_root,
            output_root: Some(row.output_root),
            attempt_draw: None,
            anchor: fp_job_id_v3(job),
            job_pin: Some(row.job_identity),
        };
        let context = backend.capture_shape(&capture.capture).ok_or("unrecognized family capture")?.job_context;
        if row.job_identity == Hash64::default()
            || context.job_id != roots.anchor
            || kaspa_consensus_core::palw_fp_execution_v3::palw_fp_job_pin_of_context_v1(&context) != row.job_identity
        {
            return Err("material job pin differs from the accepted claim".into());
        }
        if attest && backend.verify_material(&capture.capture, roots) != PalwMaterialVerdictV1::Matches {
            return Err("capture does not open the accepted claim".into());
        }
        Ok((capture, roots))
    };
    let mut evidence_file = None;
    let (id, packet) = match request.stage {
        Stage::Open { material_dir, nonce } => {
            if params.palw_staged_public_court_v1_active_at(now)
                || params.palw_fp_answer_accounting_v1_fence().is_some_and(|f| f.is_active(now))
            {
                return Err(
                    "use a claim from the running native FP producer on this cut: the active rules require a priced original".into()
                );
            }
            let prompt = vec![3u32, 5, 8, 13];
            let form = backend.prompt_ids_form();
            let n_ctx = backend.profile().n_ctx;
            let job = PalwFreePromptJobV3 {
                version: PALW_FP_V3_VERSION,
                network_domain: network,
                class_id: floor,
                executor_bond: signer.0,
                executor_pubkey: owner.pubkey.clone(),
                operator_id: owner.operator_id,
                anchor_block: point.block,
                anchor_daa: now,
                job_nonce: nonce,
                tokenizer_id: state.class_tokenizer_listing_v1(&floor).unwrap_or_default(),
                prompt_token_ids_hash: kaspa_consensus_core::palw_prompt_ids_v1::prompt_token_ids_commitment_v1(form, &prompt)
                    .map_err(|e| format!("{e:?}"))?,
                prompt_tokens: prompt.len() as u32,
                decode_token_limit: n_ctx.checked_sub(prompt.len() as u32).ok_or("short context")?,
                max_context_tokens: n_ctx,
                privacy_mode: PALW_FP_PRIVACY_PUBLIC_DA,
                prompt_mode: PALW_FP_PROMPT_MODE_USER,
                sampling_seed: kaspa_consensus_core::palw_decode_select_v2::PALW_DECODE_SEED_GREEDY,
                temperature_q: kaspa_consensus_core::palw_decode_select_v2::PALW_DECODE_TEMPERATURE_GREEDY,
                decode: None,
                tail: None,
            };
            let job = if params.palw_fp_decode_rules_active_at(now) {
                job.into_v4(kaspa_consensus_core::palw_decode_pipeline_v4::DecodeConfigV4::NOOP)
            } else {
                job
            };
            let tokens = prompt.iter().map(|&t| t as usize).collect::<Vec<_>>();
            let run = backend.execute_free_prompt(&job, &tokens)?;
            let ctx = backend.capture_shape(&run.outcome.material).ok_or("missing capture shape")?.job_context;
            let until = now
                .checked_add(kaspa_consensus_core::palw_producer_v2::palw_min_trace_retention_daa_at_v2(&bundle.state, now))
                .and_then(|end| end.checked_add(4))
                .ok_or("retention overflow")?;
            let commitment = kaspa_consensus_core::palw_fp_execution_v3::palw_fp_commitment_from_context_v3(&job, &ctx, &run, until)
                .map_err(|e| format!("commitment: {e:?}"))?;
            let id = fp_claim_id_v3(&commitment);
            let payload = PalwFpCommitmentTxPayloadV3 {
                version: PALW_FP_V3_VERSION,
                commitment,
                signature: sign(id.as_byte_slice(), PALW_FP_V3_MLDSA87_COMMITMENT_CONTEXT)?,
                prompt_token_ids: prompt.clone(),
            };
            let bytes = palw_fp_capture_encode_v1(&job, &prompt, &run.outcome.material);
            if bytes.len() > 64 << 20 {
                return Err("FPC1 exceeds evidence budget".into());
            }
            evidence_file = Some((material_dir.join(format!("{id}.material")), bytes));
            subnet = kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_FP_COMMITMENT;
            (id, borsh::to_vec(&payload)?)
        }
        Stage::Attest { claim, material } => {
            use kaspa_consensus_core::{palw_kernel_route_v1::*, palw_security_certification_v1::*};
            use misaka_palw_kernel::model_eligibility_v1::*;
            let accepted = claim_of(claim)?;
            let exam = palw_certification_id_v1(&claim);
            let verifier = palw_kernel_bond_id_v1(&signer);
            let row: PalwClaimCertificationRowV1 = state
                .kernel_route_state_v1()
                .and_then(|r| r.aux_row(PALW_SECURITY_CERTIFICATION_TABLE_V1, &certification_claim_key_v1(&exam)))
                .ok_or("legacy certification absent")?;
            if !matches!(accepted.phase, PalwClaimPhaseV2::Final { .. })
                || signer == accepted.bond
                || row.outcome.is_some()
                || row.anchor.is_none()
                || now >= row.deadline_daa
                || !row.draws.contains(&verifier)
                || row.attestations.iter().any(|a| a.verifier == verifier)
                || !bundle.state.rfc0018_v1().is_some_and(|m| m.attestor_liability_at(now))
            {
                return Err("no live selected legacy verifier duty".into());
            }
            let (capture, _) = load(&material, claim, true)?;
            let prompt = capture.material.prompt_token_ids.iter().map(|&t| t as usize).collect::<Vec<_>>();
            let run = backend.execute_free_prompt(&capture.material.job, &prompt)?.outcome;
            if (run.trace_root, run.output_root, run.execution_root)
                != (accepted.trace_root, accepted.output_root, accepted.execution_root)
            {
                return Err("independent legacy replay differs".into());
            }
            let attestation = EligibilityAttestationV1 {
                version: ELIGIBILITY_ATTESTATION_VERSION_V1,
                network: network.as_bytes(),
                exam,
                verifier,
                verdict: EligibilityVerdictV1::Reproduced,
                transcript: misaka_palw_kernel::hash::id(
                    b"misaka-palw/kaspad/gate-c-duty/transcript/v1",
                    &[exam.as_slice(), verifier.as_slice(), run.execution_root.as_byte_slice()].concat(),
                ),
                claim_mismatches: vec![],
            };
            let bytes = misaka_palw_kernel::route::KernelRouteObjectV1::AttestEligibilityExamV1 { attestation }.encode();
            let message = palw_kernel_route_message_v1(network, &signer, &bytes);
            (
                claim,
                lifecycle(Object::KernelRouteV1 {
                    bytes,
                    signer,
                    signature: sign(message.as_byte_slice(), PALW_KERNEL_ROUTE_OBJECT_MLDSA87_CONTEXT_V1)?,
                })?,
            )
        }
        Stage::Reserve { claim } => {
            use kaspa_consensus_core::palw_legacy_public_filer_v1::*;
            let row = claim_of(claim)?;
            if !params.palw_legacy_public_filer_active_at(now)
                || row.bond == signer
                || state.legacy_dispute_reservation_v1(&claim, &signer).is_some()
            {
                return Err("legacy public dispute reservation unavailable".into());
            }
            let reservation = PalwDisputeReservationV1 {
                version: PALW_DISPUTE_RESERVATION_VERSION_V1,
                claim,
                execution_root: row.execution_root,
                trace_root: row.trace_root,
                reserver: signer,
            };
            let msg = palw_legacy_dispute_message_v1(
                network,
                PALW_DISPUTE_RESERVED_TAG_V1,
                &signer,
                &palw_dispute_reserved_payload_v1(&reservation),
            );
            (
                claim,
                lifecycle(Object::DisputeReservedV1 {
                    reservation: Box::new(reservation),
                    signature: sign(msg.as_byte_slice(), PALW_LEGACY_DISPUTE_MLDSA87_CONTEXT_V1)?,
                })?,
            )
        }
        Stage::Prosecute { claim, material, leaf } => {
            use kaspa_consensus_core::palw_shard_court_v1::*;
            let row = claim_of(claim)?;
            if !params.palw_shard_court_active_at(now)
                || !bundle.state.rcore_plus_active_at(now)
                || state.bmr1_retirement(row.class_id).is_some()
                || !matches!(row.phase, PalwClaimPhaseV2::Final { .. })
                || state.legacy_dispute_reservation_v1(&claim, &signer).is_none()
            {
                return Err("needs active post-Final Court, live model and an accepted dispute reservation".into());
            }
            let (capture, roots) = load(&material, claim, false)?;
            let evidence = kaspa_consensus_core::palw_leaf_evidence_v1::palw_leaf_evidence_from_capture_v1(
                &backend,
                &capture.capture,
                &capture.material.prompt_token_ids,
                roots,
                row.work_leaves,
                leaf,
                backend.prompt_ids_form(),
            )?;
            let mut accusation =
                evidence.for_the_one_move_v2().into_accusation_v1(claim, row.execution_root, row.trace_root, row.bond, signer);
            let bound = PalwOneMoveClaimV2 { execution_root: row.execution_root, class_id: floor, artifact_root: root };
            let ladder = state.class_step_ladder_v1(&floor, bundle.court.max_step_leaf_count());
            if palw_shard_court_verdict_at_v2(&accusation, &bound, ladder, params.palw_audit_2026_09_23_active_at(now))?
                != PalwShardCourtVerdictV1::ExecutorGuilty
            {
                return Err("native adjudication did not establish an executor fault".into());
            }
            let msg = palw_shard_court_session_id_v1(network.as_byte_slice(), &accusation);
            accusation.signature = sign(msg.as_byte_slice(), PALW_SHARD_COURT_MLDSA87_ACCUSE_CONTEXT)?;
            (claim, lifecycle(Object::ShardCourtAccused { accusation: Box::new(accusation) })?)
        }
    };
    let payer = cards.get(request.fee_card).ok_or("unknown fixture payer")?;
    let entry = UtxoEntry::new(request.fee_entry.value, request.fee_entry.script_public_key, request.fee_daa, false);
    if state.bond(&PalwBondKeyV2(request.fee_point)).is_some()
        || entry.script_public_key != kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&payer.bond.payload)
    {
        return Err("need an independent fee input owned by the named payer".into());
    }
    let mut tx = kaspa_pq_validator_core::palw_carrier::finish_signed_carrier_v1(
        &Config::new(params.clone()),
        &payer.bond.keypair(),
        packet,
        subnet,
        0,
        &[],
        request.fee_point,
        &entry,
        None,
    )?;
    if entry.amount.checked_sub(tx.outputs[0].value).is_none_or(|fee| fee > request.fee_cap) {
        return Err("legacy carrier exceeds authorized fee".into());
    }
    tx.finalize();
    if let Some((path, bytes)) = evidence_file {
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")))?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(path)?;
    }
    println!(
        "{}",
        serde_json::json!({
            "claim":id,"parent":point.block,"committedRoot":committed,"stateRoot":state.state_root(),
            "model":floor,"fundingBond":signer.0.to_string(),"owner":owner.operator_id,
            "verifier":Hash64::from_bytes(kaspa_consensus_core::palw_kernel_route_v1::palw_kernel_bond_id_v1(&signer)),
            "transactions":[kaspa_rpc_core::RpcTransaction::from(&tx)]
        })
    );
    Ok(())
}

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
                || conviction.claim_id != id || conviction.accused != claim_row.bond.0
                || charged.claim != id || charged.funding != claim_row.bond || charged.offence.model != claim_row.class_id
                || charged.offence.collected == 0 || conviction.collected != charged.offence.collected
                || charged.finder_allocation.checked_add(charged.initial_burn) != Some(charged.offence.collected)
            {
                return Err("Court collection differs from the original claim, consumed conviction or collateral split".into());
            }
            collection = Some((charged.offence.collected, serde_json::json!({
                "judgement":judgement,"claim":id,"model":claim_row.class_id,"fundingBond":charged.funding.0.to_string(),
                "acceptedDaa":conviction.accepted_daa,"collectedSompi":charged.offence.collected,
                "finderAllocationSompi":charged.finder_allocation,"initialBurnSompi":charged.initial_burn,
                "firstLotIndex":charged.lot_index,"firstLotSequence":charged.lot_sequence,"plan":charged.offence.plan
            })));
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
            || source.funding != bond || source.owner != lot.owner || backing.operator_id != lot.owner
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
        r.claim == id.as_bytes() && claim.is_some_and(|c| c.class_id.as_bytes() == r.class_id)
            && r.draws.contains(&verifier) && r.attestations.iter().any(|a| {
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
            if claim.is_some_and(|r| r.bond != candidate) && cert.draws.contains(&id) && !cert.attestations.iter().any(|a| a.verifier == id) {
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

pub(super) fn seed(params: &Params, state: &PalwChainStateV2, committed: Hash64, args: &[String]) -> Result<()> {
    use kaspa_consensus_core::{
        config::{drill::*, premine::MAIN_PREMINE_INDEX},
        palw_model_market_v1::*,
        tx::TransactionOutput,
    };
    let [cap, fee_cap] = args else { return Err("expected positive seed budget and fee budget".into()) };
    if !params.private_paid_qf1() {
        return Err("expected isolated v9".into());
    }
    let model = market_line(state)?;
    let now = state.last_point().ok_or("missing applied point")?.daa_score;
    let amount = palw_model_seed_min_sompi(params.palw_model_seed_v2_active_at(now));
    if !params.palw_model_market_active_at(now) || state.model_market(&model).is_some() || amount > cap.parse::<u64>()? {
        return Err("legacy market requires its active fence, a new line and the funded opening amount".into());
    }
    let salt = PalwDrillSaltV1::from_bytes([31; 32]).unwrap();
    let payer = palw_t12_drill_main_key_v1(&salt);
    let point = palw_t12_drill_premine_outpoint_v1(&salt, MAIN_PREMINE_INDEX);
    let coins = palw_t12_drill_genesis_utxos_v1(&salt);
    let input = coins.get(&point).ok_or("missing isolated drill treasury")?;
    if state.bond(&PalwBondKeyV2(point)).is_some() {
        return Err("seed cannot spend collateral".into());
    }
    let object =
        Object::ModelSeed { line_id: model, seeder: palw_model_holder_of_pubkey_v1(&payer.pubkey), msk_seed: amount, sink_index: 0 };
    let mut tx = kaspa_pq_validator_core::palw_carrier::finish_signed_carrier_v1(
        &Config::new(params.clone()),
        &payer.keypair(),
        lifecycle(object)?,
        kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        &[TransactionOutput::new(amount, palw_model_sink_spk_v1(&model))],
        point,
        input,
        None,
    )?;
    let fee = input.amount.checked_sub(amount).and_then(|x| x.checked_sub(tx.outputs.last()?.value)).ok_or("fee overflow")?;
    if fee > fee_cap.parse::<u64>()? {
        return Err("legacy market seed fee exceeds budget".into());
    }
    tx.finalize();
    println!(
        "{}",
        serde_json::json!({"committedRoot":committed,"model":model,"amount":amount,"fee":fee,"id":tx.id(),"transaction":kaspa_rpc_core::RpcTransaction::from(&tx)})
    );
    Ok(())
}
