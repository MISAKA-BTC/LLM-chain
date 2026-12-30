//! Build a fresh local paid EXEC from real bytes and an accepted common registration.
pub(super) use misaka_cli::paid_hex64 as hex64;
pub(super) use hex64::{Funding, accepted_body, randomness};
use hex64::{check_moe3_funding_source, fund, hex, read, seed};
#[path = "model_capital.rs"]
pub(super) mod model_capital;

use kaspa_consensus_core::{
    Hash64,
    config::{Config, params::Params},
    palw_model_market_v1::moe2::{
        Moe2WorkerPlan,
        settlement::Moe2ExecSlot,
    },
    palw_qf1 as qf1,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        exec_close_carrier::ExecCloseCarrier,
        qualification::QualifiedExecPanel,
    },
    tx::TransactionOutpoint,
};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::tb1_exposure::qf1::Qf1Prompt;
use serde::Deserialize;
use std::path::PathBuf;

use misaka_cli::paid_registration::RegistrationRequest as Request;

pub(super) fn build(params: &Params, state: &PalwChainStateV2, preparation: Hash64, rounds: &QualifiedExecPanel,
    args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let [request] = args else { return Err("expected paid registration request".into()) };
    let parent = state.last_point().ok_or("missing close parent state")?.block;
    println!("{}", misaka_cli::paid_registration::prepare(params, state, preparation, rounds, parent, request.as_ref())?);
    Ok(())
}

pub(super) fn enroll_mad2(
    params: &Params,
    state: &PalwChainStateV2,
    manifest: &std::path::Path,
    funding: Option<&std::path::Path>,
    review_class: Option<Hash64>,
) -> Result<(), Box<dyn std::error::Error>> {
    let review = misaka_cli::mad2_enrollment::review(params, state, manifest, review_class)?;
    let report = review.report;
    let Some(funding) = funding else {
        println!("{report}");
        return Ok(());
    };
    if review.bond_consent.is_some() {
        return Err("funded committee registration requires mining fund-mad2-enrollment with its selected UTXO view".into());
    }
    if !review.enrollment_ready {
        return Err(format!("MAD2 enrollment unavailable: {report}").into());
    }
    let fees = recovery_fee_input(state, funding)?;
    let tx = fund(&Config::new(params.clone()), fees, review.payload)?;
    let id = kaspa_consensus_core::tx::Transaction::try_from(tx.clone())?.id();
    println!("{}", serde_json::json!({"transactionId":id,"selectedParent":report["selectedParent"],"plan":report["plan"],
        "policy":report["policy"],"version":report["version"],"rosterMarker":report["rosterMarker"],"transaction":tx}));
    Ok(())
}

pub(super) fn recovery_fee_input(state: &PalwChainStateV2, path: &std::path::Path) -> Result<Funding, Box<dyn std::error::Error>> {
    let funding: Funding = serde_json::from_slice(&read(path, 64 << 10)?)?;
    if state.bond(&kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(funding.point)).is_some() {
        return Err("use a separate fee UTXO outside registered bonds".into());
    }
    Ok(funding)
}

pub(super) fn common_role_keys(
    params: &Params, state: &PalwChainStateV2, assignment: Hash64, slot: u8, owner: &std::path::Path,
    custody: &std::path::Path, fee: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let funding: Funding = serde_json::from_slice(&read(fee, 64 << 10)?)?;
    let packet = hex64::prepare_tb1_key_binding(params, state, assignment, slot, owner, custody, funding)?;
    println!("{}", serde_json::json!({"assignment":assignment,"seat":slot,"transaction":packet["transactions"][0]}));
    Ok(())
}

/// Price and sign only the fee input of an already authorized common-role certificate.
pub(super) fn fund_common_recovery(
    params: &Params,
    state: &PalwChainStateV2,
    port: u16,
    approved: Hash64,
    signed: &std::path::Path,
    fee: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let point = state.last_point().ok_or("missing selected funding state")?;
    let payload = read(signed, kaspa_consensus_core::palw_tb1::common_rebootstrap::MAX_FUNDING_CARRIER_BYTES)?;
    let funding = recovery_fee_input(state, fee)?;
    let amount = funding.output.value;
    let input = funding.point;
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(kaspad_lib::review_common_recovery_funding(
        port, params, point.block, point.daa_score, point.blue_score, &payload, approved,
        input, &funding.output.script_public_key, amount, funding.accepting_daa,
    ))?;
    let transaction = fund(&Config::new(params.clone()), funding, payload)?;
    let change = transaction.outputs.first().ok_or("missing recovery change")?.value;
    let fee_paid = amount.checked_sub(change).ok_or("invalid recovery change")?;
    println!("{}", serde_json::json!({
        "selectedParent": point.block, "daa": point.daa_score, "assignment": approved,
        "fundingOutpoint": input, "feeSompi": fee_paid, "transaction": transaction
    }));
    Ok(())
}

/// Attach a separate fee input only after checking the existing detached
/// authorizations and their referenced bond lots at the supplied state.
pub(super) fn fund_common_role_control(
    params: &Params, state: &PalwChainStateV2, request: &std::path::Path, fees: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::palw_tb1::common_role::{CommonRoleTerms, RoleSource};
    #[derive(serde::Deserialize)]
    #[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
    enum Request {
        Freeze { ready_cut: Hash64, terms: CommonRoleTerms },
        Assign { batch: Hash64 },
        Handover { schedule_opening_hex: String },
        AuthorizeHandoverPacket { packet_file: std::path::PathBuf },
        AuthorizeHandover { schedule_opening_hex: String, vote_files: [std::path::PathBuf; 3] },
    }
    let point = state.last_point().ok_or("missing selected ROLE point")?;
    let plan = RoleSource::selected(state)?.ok_or("missing selected TB1 successor")?;
    let round = plan.round();
    let schedule = plan.schedule();
    let assigned = state.tb1_common_role_assignment(round)?.is_some();
    let prior = state.tb1_common_role_freeze(round)?;
    let (action, bytes) = match serde_json::from_slice(&read(request, params.max_block_mass as usize)?)? {
        Request::Freeze { ready_cut, terms } => {
            if assigned || prior.is_some() || point.blue_score >= schedule.vss_and_freeze_blue[5] || point.daa_score >= schedule.release_from_daa
                || ready_cut == Hash64::default() || terms.policy_root() != schedule.freeze_policy {
                return Err("invalid common ROLE freeze terms, timing or cut".into());
            }
            let mut bytes = b"TB1CRF01".to_vec();
            bytes.extend_from_slice(ready_cut.as_byte_slice());
            borsh::to_writer(&mut bytes, &terms)?;
            ("freeze", bytes)
        }
        Request::AuthorizeHandoverPacket { packet_file } => {
            use kaspa_consensus_core::palw_tb1::common_role::handover::authorization::{CERTIFICATE_BYTES, OPENING_BYTES, Statement, TAG};
            let packet = read(&packet_file, CERTIFICATE_BYTES)?;
            if packet.len() != CERTIFICATE_BYTES || !packet.starts_with(TAG) {
                return Err("invalid handover certificate framing".into());
            }
            let opening = borsh::from_slice(&packet[TAG.len()..TAG.len() + OPENING_BYTES])?;
            let (statement, source) = Statement::selected(params, state, &opening)?;
            statement.verify_packet(&opening, &source.keys, &packet)?;
            if state.tb1_cohort_successor(statement.parent_authority)?.is_some()
                || !(source.plan.rounds[2].release_from_daa..statement.deadline_exclusive_daa).contains(&point.daa_score)
            { return Err("handover already certified or outside original authorization window".into()); }
            ("authorize_handover", packet)
        }
        Request::AuthorizeHandover { schedule_opening_hex, vote_files } => {
            use kaspa_consensus_core::palw_tb1::common_role::handover::authorization::{Statement, OPENING_BYTES, VOTE_BYTES};
            if schedule_opening_hex.len() != 2 * OPENING_BYTES { return Err("wrong successor schedule width".into()); }
            let mut encoded = [0; OPENING_BYTES];
            faster_hex::hex_decode(schedule_opening_hex.as_bytes(), &mut encoded)?;
            let opening = borsh::from_slice(&encoded)?;
            let [a, b, c] = vote_files;
            let votes = [read(&a, VOTE_BYTES)?, read(&b, VOTE_BYTES)?, read(&c, VOTE_BYTES)?];
            let (statement, source) = Statement::selected(params, state, &opening)?;
            if state.tb1_cohort_successor(statement.parent_authority)?.is_some()
                || !(source.plan.rounds[2].release_from_daa..statement.deadline_exclusive_daa).contains(&point.daa_score)
            { return Err("handover already certified or outside original authorization window".into()); }
            ("authorize_handover", Statement::assemble(params, state, &opening, votes.each_ref().map(Vec::as_slice))?)
        }
        Request::Handover { schedule_opening_hex } => {
            use kaspa_consensus_core::palw_tb1::common_role::handover::{Handover, TAG};
            if schedule_opening_hex.len() != 800 { return Err("expected a 400-byte TB1 schedule opening".into()); }
            let mut opening = [0; 400];
            faster_hex::hex_decode(schedule_opening_hex.as_bytes(), &mut opening)?;
            let bytes = [TAG.as_slice(), round.as_byte_slice(), &opening].concat();
            if Handover::open(state, Hash64::default(), point.block, point.blue_score, point.daa_score, &bytes)?.is_none() {
                return Err("schedule opening, selected seats or handover window differs".into());
            }
            ("handover", bytes)
        }
        Request::Assign { batch } => {
            let frozen = prior.ok_or("missing selected common ROLE freeze")?;
            if assigned || batch == Hash64::default() || !(schedule.release_from_daa..schedule.deadline_exclusive_daa).contains(&point.daa_score) {
                return Err("invalid ROLE publication reference or assignment window".into());
            }
            ("assign", [b"TB1CRA01".as_slice(), frozen.ready_cut.as_byte_slice(), batch.as_byte_slice()].concat())
        }
    };
    let tx = fund(&Config::new(params.clone()), recovery_fee_input(state, fees)?, bytes)?;
    println!("{}", serde_json::json!({"selectedParent":point.block,"round":round,"action":action,"transaction":tx}));
    Ok(())
}

pub(super) fn fund_recovery_control(
    params: &Params, state: &PalwChainStateV2, signed: &std::path::Path, fees: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{
        palw_state_v2::palw_bond_may_take_work_v2,
        palw_tb1::rebootstrap::{read_recovery_certificate, registration_from_payload},
    };
    let point = state.last_point().ok_or("missing selected parent")?;
    let payload = read(signed, 64 << 10)?;
    if params.palw_tb1_common_roles_active_at(point.daa_score)
        && kaspa_consensus_core::palw_tb1::rebootstrap::opens_dedicated_holder_obligation(&payload)
    {
        return Err("common ROLE duties replaced dedicated holder enrollment and lease-backed recovery".into());
    }
    let funding = recovery_fee_input(state, fees)?;
    if payload.starts_with(kaspa_consensus_core::palw_tb1::release_batch_carrier::common_conflict::TAG) {
        if !params.palw_tb1_common_roles_active_at(point.daa_score)
            || kaspa_consensus_core::palw_tb1::release_batch_carrier::common_conflict::verify_payload(
                state, point.block, point.daa_score, &payload,
            )?.is_none()
        { return Err("inactive, stale or unverified common ROLE release evidence".into()); }
        let tx = fund(&Config::new(params.clone()), funding, payload)?;
        println!("{}", serde_json::json!({"selectedParent":point.block,"control":"commonRoleReleaseEvidence","transaction":tx}));
        return Ok(());
    }
    if let Some(raw) = payload.strip_prefix(b"TB1LEND1") {
        let id = Hash64::from_bytes(raw.try_into().map_err(|_| "expected one lease ID after TB1LEND1")?);
        state.tb1_expired_unused_lease(id, point.daa_score)?.ok_or("lease is absent, unexpired or used by the successor")?;
        let tx = fund(&Config::new(params.clone()), funding, payload)?;
        println!("{}", serde_json::json!({"selectedParent":point.block,"control":"expireUnusedLease","id":id,"transaction":tx}));
        return Ok(());
    }
    if state.tb1_initial_recovery()?.is_some() {
        return Err("the initial recovery generation is already consumed".into());
    }
    let ruleset = params.consensus_params_id();
    let (kind, id) = if payload.starts_with(b"TB1LSE01") {
        let lease = registration_from_payload(&payload, ruleset, state, point.daa_score)
            .ok_or("invalid or expired signed holder lease")?;
        let bond = state.bond(&lease.funding).ok_or("missing holder bond")?;
        let source = state.bmr1_source(lease.funding);
        let sequence = source.as_ref().map_or(0, |s| s.sequence);
        let reserved = source.as_ref().map_or(0, |s| s.reserved);
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode
            else { return Err("missing testnet-12 work parameters".into()) };
        if !palw_bond_may_take_work_v2(bond, bundle.state.min_collateral_sompi()) || sequence.checked_add(1) != Some(lease.lot_index)
            || bond.collateral.checked_sub(reserved).is_none_or(|free| free < lease.amount_sompi)
            || state.tb1_holder_lease(lease.id())?.is_some()
        {
            return Err("lease differs from the active bond, remaining collateral or next lot".into());
        }
        ("holderLease", lease.id())
    } else {
        let (statement, plan, holders) = read_recovery_certificate(&payload, ruleset, point.daa_score)?;
        if params.palw_tb1_bootstrap_plan_at(point.daa_score) != Some(statement.predecessor)
            || state.tb1_bootstrap_prepared_block(point.block, statement.predecessor)?.is_some()
            || plan.rounds.iter().any(|r| r.vss_and_freeze_blue[0].saturating_sub(point.blue_score) < 2 || r.release_from_daa <= point.daa_score)
            || state.tb1_recovery_lease_backing(&holders, &plan, point.daa_score)?.is_none()
        {
            return Err("certificate conflicts with selected preparation, lease backing or future schedule".into());
        }
        ("recoveryCertificate", statement.successor)
    };
    let tx = fund(&Config::new(params.clone()), funding, payload)?;
    println!("{}", serde_json::json!({"selectedParent":point.block,"control":kind,"id":id,"transaction":tx}));
    Ok(())
}

pub(super) fn fund_common_vss(
    params: &Params, state: &PalwChainStateV2, purpose: &str, cut: Hash64, packet: &std::path::Path, fees: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::palw_tb1::{
        rebootstrap::RecoveryPurpose, vss_public::{funding::{check_packet, MAX_PACKET_BYTES}, successor_ready::CommonVssEpoch},
    };
    let point = state.last_point().ok_or("missing selected point")?;
    let epoch = CommonVssEpoch::from_state(state)?.ok_or("missing common operational keys")?;
    let purpose = RecoveryPurpose::ORDERED.into_iter().find(|p| p.name() == purpose).ok_or("invalid TB1 purpose")?;
    let packet = read(packet, MAX_PACKET_BYTES)?;
    let (dealer, sender, phase) = check_packet(&packet, &epoch, purpose, point.blue_score, point.block, cut)
        .ok_or("invalid common VSS packet, phase window, signer or preceding cut")?;
    let tx = fund(&Config::new(params.clone()), recovery_fee_input(state, fees)?, packet)?;
    println!("{}", serde_json::json!({"selectedParent":point.block,"purpose":purpose.name(),"round":epoch.round_ref(purpose),
        "precedingCut":cut,"dealer":dealer,"sender":sender,"phase":phase,"transaction":tx,
        "nativeTranscriptCheck":"pending selected-chain phase cuts, complaint/reveal history and duplicate checks"}));
    Ok(())
}

pub(super) fn fund_short_freeze(params: &Params, state: &PalwChainStateV2, purpose: &str, close: Hash64,
    fees: &std::path::Path, paths: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose;
    let point = state.last_point().ok_or("missing selected point")?;
    let purpose = RecoveryPurpose::ORDERED.into_iter().find(|p| p.name() == purpose).ok_or("invalid TB1 purpose")?;
    let payload = misaka_cli::tb1_release::freeze_payload(params, state, purpose, close, paths)?;
    let tx = fund(&Config::new(params.clone()), recovery_fee_input(state, fees)?, payload)?;
    println!("{}", serde_json::json!({"selectedParent": point.block, "purpose": purpose.name(), "close": close, "transaction": tx,
        "nativeChecksPending": "selected-parent depth and inclusion in the release window"}));
    Ok(())
}

pub(super) fn fund_common_ready(
    params: &Params, state: &PalwChainStateV2, purpose: &str, packet: &std::path::Path, fees: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let point = state.last_point().ok_or("missing selected point")?;
    let funding = recovery_fee_input(state, fees)?;
    let ready = hex64::prepare_tb1_ready(params, state, point.blue_score, purpose, packet, funding)?;
    println!("{}",serde_json::json!({"selectedParent":point.block,"round":ready["round"],
        "purpose":ready["purpose"],"dealer":ready["dealer"],"holder":ready["holder"],"transaction":ready["transactions"][0]}));
    Ok(())
}

pub(super) fn fund_successor_batch(
    params: &Params, state: &PalwChainStateV2, purpose: &str, close: Hash64,
    funding: &std::path::Path, paths: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::palw_tb1::rebootstrap::RecoveryPurpose;
    let direction = RecoveryPurpose::ORDERED.into_iter().find(|p| p.name() == purpose).ok_or("invalid TB1 purpose")?;
    let payload = misaka_cli::tb1_release::batch_payload(params, state, direction, close, paths)?;
    let fee = recovery_fee_input(state, funding)?;
    let tx = fund(&Config::new(params.clone()), fee, payload)?;
    let parent = state.last_point().ok_or("missing selected parent")?.block;
    println!("{}", serde_json::json!({"selectedParent":parent,"close":close,"purpose":purpose,"holders":paths.len(),"transaction":tx}));
    Ok(())
}

pub(super) fn fund_joint_ready(
    params: &Params, tag: &[u8;8], plan: Hash64, funding: Funding,
) -> Result<kaspa_rpc_core::RpcTransaction, Box<dyn std::error::Error>> {
    let payload = [tag.as_slice(), plan.as_byte_slice()].concat();
    fund(&Config::new(params.clone()), funding, payload)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Execution {
    close_block: PathBuf,
    slot: u64,
    artifact: PathBuf,
    tokenizer: PathBuf,
    job: PathBuf,
    operation: Operation,
}

#[derive(Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    Original { owner_seed: PathBuf, producer_seed: PathBuf, producer_bond: TransactionOutpoint, fees: [Funding; 3] },
    ConsumerState { original_block: PathBuf },
    Replay { original_block: PathBuf, panel_seed: PathBuf, fee: Funding },
    Final { original_block: PathBuf, fees: [Funding; 3] },
    Award { original_block: PathBuf, source_block: PathBuf, fees: [Funding; 3] },
}

/// The producer and replay operator each reopen the selected node's EXEC certificate,
/// signed registration, paid reservation, tokenizer and full local model independently.
pub(super) fn execute(params: &Params, state: &PalwChainStateV2, holder_config: &std::path::Path, args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{
        palw_attempt_v2::palw_network_domain_v2_for,
        palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource},
        palw_state_v2::PalwBondKeyV2,
        palw_tb1::{exec_registration::*, panel_reply_carrier::*, qf1_original_carrier::*, qf1_work_carrier},
    };
    use misaka_palw_remote::tb1_exposure::exec_input::{LOCAL_ORIGINAL_DOMAIN, LocalOriginalBody};
    use misaka_palw_tir_exec::node::TirParamOpenerV1;
    let [request] = args else { return Err("expected paid QF1 execution JSON path".into()) };
    if !params.private_paid_qf1() {
        return Err("execution requires the isolated paid genesis".into());
    }
    let request: Execution = serde_json::from_slice(&read(request.as_ref(), 64 << 10)?)?;
    let point = state.last_point().ok_or("missing ledger point")?;
    let chain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash)).as_bytes();
    let close = accepted_body(&request.close_block, 64 << 20)?;
    let receipt = state.tb1_exec_close_receipt(close.hash()).ok_or("no accepted close on this branch")?;
    let certificate = state.tb1_exec_certificate(close.hash()).ok_or("EXEC certificate pending")?;
    let (context, registration, _) = ExecCloseCarrier::read_accepted_registration(&close, &receipt, request.slot)
        .map_err(|_| "close/slot differs from accepted registration")?;
    let ExecRegistrationProfile::PrivatePaidQf1 { descriptor, .. } = registration.profile else {
        return Err("different signed EXEC profile".into());
    };
    let quote = registration.quote.ok_or("missing funding")?;
    let slot = Moe2ExecSlot {
        registration: registration.key,
        slot: request.slot,
        close: close.hash(),
        close_daa: close.header.daa_score,
        quote,
    };
    let attempt = qf1::attempt(context, &certificate.beacon_seed())?;
    Moe2AwardReference::for_slot(Hash64::default(), attempt, &slot).check_parent_reservation(state, point.daa_score)?;
    if !state.common_model_mining_authorized(registration.class_id, point.daa_score) {
        return Err("model stopped".into());
    }
    let job = read(&request.job, 32 << 10)?;
    let tokenizer = read(&request.tokenizer, 32 << 20)?;
    let prompt = Qf1Prompt::from_registered_tokenizer(
        &tokenizer,
        registration.tokenizer,
        descriptor,
        std::str::from_utf8(&job)?,
        32 << 20,
        32 << 10,
    )?;
    let tokens = prompt.paid_frame(&registration, &attempt)?;
    let artifact = misaka_palw_tir_exec::node::TirArtifactV1::open(&request.artifact)?;
    let instance = misaka_palw_sdk::qf1_local::bind(&artifact)?;
    let id = instance.identity();
    if (id.class, id.inventory, id.descriptor, id.tokenizer)
        != (registration.class_id, registration.model_root, descriptor, registration.tokenizer)
    {
        return Err("held instance differs from signed execution".into());
    }
    let config = Config::new(params.clone());
    let context_digest = Hash64::from_bytes(*blake2b_simd::blake2b(context).as_array());
    let body = || -> Result<(LocalOriginalBody, _, _), Box<dyn std::error::Error>> {
        let trace = instance.produce_trace(
            &tokens,
            registration.decode_tokens,
            registration.max_leaves,
            Hash64::from_bytes(registration.key),
            attempt,
            context_digest,
            None,
        )?;
        let body = LocalOriginalBody {
            counts: trace.roots.map(|root| root.count()),
            roots: trace.roots.map(|root| Hash64::from_bytes(root.digest)),
            ticket: trace.ticket,
        };
        Ok((body, trace.answer, trace.end_openings))
    };
    let read_original = |path: &std::path::Path| -> Result<_, Box<dyn std::error::Error>> {
        let original = accepted_body(path, 64 << 20)?;
        let source = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|_| "missing Original reference")?;
        let reference = source.reference;
        reference.check_execution_slot(reference.claim, attempt, &slot)?;
        let (accepted, _) = state.qf1_original_receipt(reference.claim).ok_or("Original has no selected-chain receipt")?;
        if accepted != original.hash() {
            return Err("Original inclusion differs from current branch".into());
        }
        let wire = Qf1OriginalCarrier::from_block(&original).map_err(|_| "missing Original")?;
        if signing_id(&chain, &registration.key, request.slot, &attempt, wire.body) != reference.claim {
            return Err("Original claim identity differs".into());
        }
        let key = ml_dsa_87::MLDSA87VerificationKey::new(*registration.owner);
        ml_dsa_87::verify(
            &key,
            reference.claim.as_byte_slice(),
            LOCAL_ORIGINAL_DOMAIN,
            &ml_dsa_87::MLDSA87Signature::new(*wire.signature),
        )
        .map_err(|_| "Original owner signature differs")?;
        Ok((reference, *wire.body, accepted))
    };
    let disclosure = || -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let (layout, metadata): (Vec<u8>, qf1::ReadoutMetadata) = borsh::from_slice(&instance.program_disclosure()?)?;
        let opening = artifact.param_opening(0).ok_or("missing full inventory opening")?;
        Ok(qf1_work_carrier::disclosure_payload(&borsh::from_slice(&layout)?, &metadata, prompt.job_tokens(), &opening)?)
    };
    let packet = match request.operation {
        Operation::Original { owner_seed, producer_seed, producer_bond, fees } => {
            if !(registration.open_daa..registration.deadline_exclusive_daa).contains(&point.daa_score) {
                return Err("Original window closed".into());
            }
            let owner = ml_dsa_87::generate_key_pair(seed(&owner_seed)?);
            let producer = ml_dsa_87::generate_key_pair(seed(&producer_seed)?);
            let producer_bond = PalwBondKeyV2(producer_bond);
            let bond = state.bond(&producer_bond).ok_or("missing producer bond")?;
            if owner.verification_key.as_slice() != registration.owner
                || producer.verification_key.as_slice() != bond.pubkey.as_slice()
                || bonded_beneficiary(&producer_bond, bond.payout_payload) != registration.beneficiary
            {
                return Err("Original owner or producer bond differs from the signed terms".into());
            }
            let (body, answer, end_openings) = body()?;
            let wins = exec_target_threshold(&registration.target).ok_or("invalid target")?.admits_ticket_be(&body.ticket);
            if !wins {
                println!("{}", serde_json::json!({"won":false,"attempt":hex(&attempt),"ticket":hex(&body.ticket),"transactions":[]}));
                return Ok(());
            }
            let bytes = borsh::to_vec(&body)?;
            let claim = signing_id(&chain, &registration.key, request.slot, &attempt, bytes.as_slice().try_into()?);
            let sig = ml_dsa_87::sign(&owner.signing_key, claim.as_byte_slice(), LOCAL_ORIGINAL_DOMAIN, randomness()?)
                .map_err(|_| "Original signature")?;
            if params.private_paid_qf1_fast() {
                misaka_palw_remote::tb1_exposure::exec_input::end_case::persist_paid_end(
                    &holder_config.join("holder-0"), claim, attempt, registration.decode_tokens, &body, &end_openings,
                )?;
            }
            let ref_wire = Moe2AwardReference::for_slot(claim, attempt, &slot)
                .encode_with_registration(context)
                .map_err(|_| "Original reference")?;
            let message = producer_consent_message(&chain, &registration.key, request.slot);
            let consent = ml_dsa_87::sign(&producer.signing_key, &message, PRODUCER_CONSENT_DOMAIN, randomness()?)
                .map_err(|_| "producer signature")?;
            let [a, b, c] = fees;
            let txs = [
                fund(&config, a, body.publication_payload(&sig))?,
                fund(&config, b, ref_wire)?,
                fund(&config, c, producer_consent_payload(&producer_bond, &consent))?,
            ];
            serde_json::json!({"won":true,"marker":claim,"claim":claim,"z":hex(&answer.z),"answer":answer.tokens,"ticket":hex(&body.ticket),"transactions":txs})
        }
        Operation::ConsumerState { original_block } => {
            let (reference, _, _) = read_original(&original_block)?;
            let original = accepted_body(&original_block, 64 << 20)?;
            let source = Moe2AwardSource::from_transactions(original.transactions.iter()).map_err(|_| "Original reference missing")?;
            let bytes = disclosure()?;
            let disclosed = bytes.strip_prefix(qf1_work_carrier::TAG.as_slice()).ok_or("wrong work disclosure tag")?;
            let work = qf1_work_carrier::resolve_certified_work(&chain, state, source, &close, &original, disclosed)
                .map_err(|e| format!("cannot resolve signed QF1 work: {e:?}"))?;
            let subject = work.certification_subject();
            let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
                return Err("missing Gate C policy".into());
            };
            serde_json::json!({
                "point":point.block, "claim":reference.claim, "work":work.key(),
                "gateCertified":subject.is_security_certified(state, &bundle.state, point.daa_score),
                "certifiedPayment":subject.certified_payment(state, &bundle.state, point.daa_score).is_some(),
                "roundFinal":state.round_finals().1.values().any(|r|r.claim_id == reference.claim),
                "execCredited":state.private_moe2_attempt_work(&attempt).is_some(),
                "workPaid":state.private_moe2_work_claim(&work.key()).is_some(),
                "execSettled":state.private_moe2_exec_settlement(&reference.claim).is_some(),
                "fundingTemplate":state.moe3_template_original(reference, point.daa_score, params.palw_current_protocol_cut()).is_ok(),
                "marketAward":state.moe3_terminal_award(reference.claim, &attempt).is_some(),
                "workOwner":state.qf1_final_work_owner(work.key()), "attemptOwner":state.qf1_final_attempt_owner(&attempt),
                "replayVerified":state.qf1_court_outcome(reference.claim) == Some(kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::ReplayVerified)
            })
        }
        Operation::Replay { original_block, panel_seed, fee } => {
            let (reference, original, accepted) = read_original(&original_block)?;
            let draw = state.qf1_panel_draw(reference.claim).ok_or("PANEL draw pending")?;
            let panel = ml_dsa_87::generate_key_pair(seed(&panel_seed)?);
            let actor = actor_id(&panel.verification_key);
            if draw.selected.as_slice() != [actor]
                || draw.original_block != accepted
                || draw.chain != chain
                || panel.verification_key.as_slice() == registration.owner
                || point.daa_score >= draw.deadline
            {
                return Err("signer, branch or original replay window differs from assigned duty".into());
            }
            let (replayed, answer, _) = body()?;
            if borsh::to_vec(&replayed)?.as_slice() != original {
                return Err("independent replay disagrees with the accepted Original".into());
            }
            let sig = ml_dsa_87::sign(&panel.signing_key, &replay_message(&draw.duty, actor), REPLAY_SIGNATURE_DOMAIN, randomness()?)
                .map_err(|_| "PANEL signature")?;
            let replies = [(&panel.verification_key, &sig)];
            let marker = Hash64::from_bytes(panel_reply_commitment(&draw.duty, &draw.selected, &replies)?);
            serde_json::json!({"marker":marker,"claim":reference.claim,"z":hex(&answer.z),"answer":answer.tokens,"transactions":[fund(&config,fee,encode_panel_replies(&replies))?]})
        }
        Operation::Award { original_block, source_block, fees: [a, b, c] } => {
            use kaspa_consensus_core::palw_state_v2::moe3_award::TAG;
            let (reference, _, accepted) = read_original(&original_block)?;
            let source = accepted_body(&source_block, 64 << 20)?;
            if quote.plan != Moe2WorkerPlan::Moe3Atoms || a.point == b.point || a.point == c.point || b.point == c.point {
                return Err("invalid MOE3 award plan or duplicate fee input".into());
            }
            check_moe3_funding_source(params, state, &source, reference, accepted)?;
            let txs = [fund(&config, a, TAG.to_vec())?,
                fund(&config, b, reference.encode_with_registration(context).map_err(|_| "award reference")?)?,
                fund(&config, c, disclosure()?)?];
            let ids = txs.iter().cloned().map(kaspa_consensus_core::tx::Transaction::try_from)
                .collect::<Result<Vec<_>, _>>()?.iter().map(|tx| tx.id()).collect::<Vec<_>>();
            serde_json::json!({"source":source.hash(),"sourceParent":point.block,"claim":reference.claim,
                "work":instance.computational_work_key(&tokens,registration.decode_tokens)?,"transactionIds":ids,"transactions":txs})
        }
        Operation::Final { original_block, fees } => {
            let (reference, _, _) = read_original(&original_block)?;
            let draw = state.qf1_panel_draw(reference.claim).ok_or("missing PANEL duty")?;
            if point.daa_score < draw.deadline
                || state.qf1_court_outcome(reference.claim)
                    != Some(kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::ReplayVerified)
            {
                return Err("Final awaits post-window verified replay".into());
            }
            let [a, b, c] = fees;
            let txs = [
                fund(&config, a, qf1_work_carrier::FINAL_TAG.to_vec())?,
                fund(&config, b, reference.encode().to_vec())?,
                fund(&config, c, disclosure()?)?,
            ];
            serde_json::json!({"claim":reference.claim,"work":instance.computational_work_key(&tokens,registration.decode_tokens)?,"transactions":txs})
        }
    };
    println!(
        "{}",
        serde_json::json!({"result":packet,"attempt":hex(&attempt),"close":close.hash(),"reservation":slot.reservation_key(),"certificate":certificate.certificate()})
    );
    Ok(())
}

pub(super) fn inspect(params: &Params, state: &PalwChainStateV2, args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let [close, rest @ ..] = args else {
        return Err("expected CLOSE [CLAIM [WORK ATTEMPT]]".into());
    };
    if !params.private_paid_qf1() {
        return Err("inspection requires the private paid profile".into());
    }
    let close = close.parse()?;
    let point = state.last_point().ok_or("missing ledger point")?;
    let mut status = serde_json::json!({"point":point.block,"daa":point.daa_score,"closeAccepted":state.tb1_exec_close_receipt(close).is_some(),
        "certificate":state.tb1_exec_certificate(close).map(|r|r.certificate())});
    if let [claim, remaining @ ..] = rest {
        let claim = claim.parse()?;
        status["original"] = serde_json::json!(state.qf1_original_receipt(claim));
        status["draw"] = serde_json::json!(state.qf1_panel_draw(claim).map(|r| r.selected));
        status["drawDeadline"] = serde_json::json!(state.qf1_panel_draw(claim).map(|r| r.deadline));
        status["approval"] = serde_json::json!(state.qf1_panel_approval_block(claim));
        status["replayVerified"] = serde_json::json!(
            state.qf1_court_outcome(claim) == Some(kaspa_consensus_core::palw_state_v2::Qf1CourtOutcome::ReplayVerified)
        );
        if let [work, attempt] = remaining {
            let mut id = [0; 32];
            if attempt.len() != 64 {
                return Err("expected 32-byte attempt".into());
            }
            faster_hex::hex_decode(attempt.as_bytes(), &mut id)?;
            status["workOwner"] = serde_json::json!(state.qf1_final_work_owner(work.parse()?));
            status["attemptOwner"] = serde_json::json!(state.qf1_final_attempt_owner(&id));
        } else if !remaining.is_empty() {
            return Err("expected WORK ATTEMPT pair".into());
        }
    }
    println!("{}", status);
    Ok(())
}

/// Read the receipt at its carrying block for comparison across the public fleet.
pub(super) fn inspect_public_final(
    params: &Params, state: &PalwChainStateV2, committed: Hash64, args: &[String], profile_sha256: Option<&str>,
    ordinary_devnet_final: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{
        coinbase::{coinbase_payload_extra_data, palw_coinbase_marker},
        palw_model_market_v1::moe2::award_reference::Moe2AwardSource,
        palw_state_v2::Qf1CourtOutcome,
        palw_tb1::{candidate_carriage::profile_transition_tag, qf1_work_carrier::FINAL_TAG},
    };
    let [header_root, claim, subject, attempt, carrying_block, selected_child, witness @ ..] = args else {
        return Err("expected HEADER_COMMITMENT CLAIM FINAL_MARKER ATTEMPT FINAL_BLOCK_JSON SELECTED_CHILD_RPC_JSON".into());
    };
    if header_root.parse::<Hash64>()? != committed { return Err("Final header commitment differs".into()); }
    let claim = claim.parse::<Hash64>()?;
    let subject = subject.parse::<Hash64>()?;
    let mut attempt_id = [0; 32];
    if attempt.len() != 64 { return Err("expected 32-byte EXEC attempt".into()); }
    faster_hex::hex_decode(attempt.as_bytes(), &mut attempt_id)?;
    let point = state.last_point().ok_or("missing Final state point")?;
    let block = accepted_body(carrying_block.as_ref(), 64 << 20)?;
    // A header commits its selected parent's post-state. Authenticate the child
    // header separately from the Final block's transaction commitment.
    let child: kaspa_rpc_core::RpcBlock = serde_json::from_slice(&read(selected_child.as_ref(), 64 << 20)?)?;
    let view = child.verbose_data.ok_or("missing selected child RPC data")?;
    let header: kaspa_consensus_core::header::Header = child.header.try_into()?;
    if !view.is_chain_block || view.selected_parent_hash != point.block || !header.direct_parents().contains(&point.block)
        || kaspa_consensus_core::hashing::header::hash(&header) != view.hash || header.palw_state_root != committed
    {
        return Err("selected child does not commit the supplied Final state".into());
    }
    let source = Moe2AwardSource::from_transactions(block.transactions.iter()).map_err(|_| "missing Final Original reference")?;
    let marker = block.transactions.first().filter(|tx| tx.is_coinbase())
        .and_then(|tx| coinbase_payload_extra_data(&tx.payload)).and_then(palw_coinbase_marker);
    if block.hash() != point.block || block.header.daa_score != point.daa_score
        || marker != Some(subject.as_bytes()) || source.reference.claim != claim || source.reference.attempt != attempt_id
        || profile_transition_tag(&block.transactions, true, true, true).ok() != Some(Some(FINAL_TAG))
    {
        return Err("block body does not carry this Final at the selected point".into());
    }
    let receipt = state.fow1_public_final_receipt(&subject.as_bytes()).ok_or("no public Final receipt at this point")?;
    let (original, deadline) = state.qf1_original_receipt(claim).ok_or("missing Original")?;
    let draw = state.qf1_panel_draw(claim).ok_or("missing G14 duty")?;
    if receipt.claim != claim || state.qf1_final_attempt_owner(&attempt_id) != Some(subject)
        || draw.selected.as_slice() != [receipt.actor] || draw.duty != receipt.duty
        || (draw.original, draw.original_block, draw.deadline) != (claim, original, deadline)
        || state.qf1_panel_approval_block(claim) != Some(receipt.approval)
        || state.qf1_original_producer(claim, original) != Some(receipt.miner)
        || receipt.final_daa != point.daa_score
    {
        return Err("public Final differs from the Original, attempt or approved duty".into());
    }
    let court = match state.qf1_post_final_subject(claim) {
        Some(id) if id == subject && !state.qf1_split_open(claim) && !state.qf1_terminal_blocks_award(claim) => "PostFinalNotice",
        None if receipt.final_daa >= deadline && state.qf1_court_outcome(claim) == Some(Qf1CourtOutcome::ReplayVerified) => "ReplayVerified",
        _ => return Err("Court state is inconsistent with the carrying Final".into()),
    };
    let mut report = serde_json::json!({"point":point.block,"daa":point.daa_score,"committedRoot":committed,
        "genesis":params.genesis.hash, "params":params.consensus_params_id().to_string(), "schedule":params.consensus_schedule_id().to_string(),
        "claim":claim,"originalBlock":original,"attempt":attempt,"deadline":deadline,"actor":receipt.actor,
        "duty":Hash64::from_bytes(receipt.duty),"approvalBlock":receipt.approval,"finalMarker":subject,"finalBlock":block.hash(),
        "court":court,"committingChild":view.hash,"finalDaa":receipt.final_daa,"minerBond":receipt.miner.0,"payout":receipt.payout,
        "close":source.reference.close,"slot":source.reference.slot,"reservation":source.reference.reservation});
    if let Some(digest) = profile_sha256 {
        report["profileSha256"] = serde_json::json!(digest);
    }
    if ordinary_devnet_final {
        if !params.is_paid_devnet() || profile_sha256.is_some() {
            return Err("ordinary isolated Final requires paid Devnet".into());
        }
        report["ordinaryPaidFinal"] = serde_json::json!(true);
    }
    match witness {
        [] => (),
        [original_file, close_file, approval_files @ ..] if approval_files.len() <= 1 => {
            use kaspa_consensus_core::palw_tb1::{exec_registration::ExecRegistrationProfile, qf1_original_carrier::authenticate_certified_original};
            let orig = accepted_body(original_file.as_ref(), 64 << 20)?;
            let close = accepted_body(close_file.as_ref(), 64 << 20)?;
            let original_ref = Moe2AwardSource::from_transactions(orig.transactions.iter()).map_err(|_| "missing paid Original reference")?;
            if orig.hash() != original || original_ref.reference != source.reference { return Err("Original differs from Final funding reference".into()); }
            let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(),Some(params.genesis.hash));
            let (body, reg, _, _) = authenticate_certified_original(&chain.as_bytes(),state,original_ref,&close,&orig)?;
            let ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, .. } = reg.profile else {
                return Err("Original has no registered paid HEX64 descriptor".into());
            };
            if !reg.ticket_qualified_panel { return Err("Original predates winner-only Panel admission".into()); }
            if let Some(terms) = reg.post_final {
                let (policy, owner) = state.qf1_signed_local_registration(claim).ok_or("missing signed Court clock")?;
                let clock = state.qf1_deadlines(claim).ok_or("missing claim deadlines")?;
                let hard = terms.latest_adjudication_daa(policy).ok_or("invalid adjudication deadline")?;
                if court != "PostFinalNotice" || owner != Hash64::from_bytes(reg.key)
                    || !params.palw_post_final_policy_at(close.header.daa_score).zip(reg.quote)
                        .is_some_and(|(p, q)| p.terms(reg.open_daa, policy, q.limits.max_reward) == Ok(terms))
                    || terms.notice_until(receipt.final_daa) != Some(clock.notice_until)
                    || receipt.final_daa < clock.accepted
                    || !state.post_final_lots_backed(claim, receipt.miner, receipt.actor, terms, hard) {
                    return Err("post-Final contract differs from its subject, notice window or backed liabilities".into());
                }
                report["postFinal"] = serde_json::json!({"noticeUntilDaa":clock.notice_until,
                    "noticeWidthDaa":terms.notice_width_daa,"minerLiabilitySompi":terms.miner_liability_sompi,
                    "panelLiabilitySompi":terms.panel_liability_sompi});
            } else if court != "ReplayVerified" || params.palw_post_final_policy_at(close.header.daa_score).is_some() {
                return Err("historical Final differs from its registered Court contract".into());
            }
            let (exec_publication, panel_close, panel_publication) = state.tb1_certificate_pair_for_duty(close.hash(), &draw)
                .ok_or("Final G14 duty has no matching EXEC and PANEL certificate pair")?;
            report["tb1"] = serde_json::json!({"execCertificate":exec_publication,"panelClose":panel_close,"panelCertificate":panel_publication});
            if ordinary_devnet_final {
                use kaspa_consensus_core::palw_tb1::{
                    common_role::handover::authorization::Statement, exec_close_carrier::ExecCloseCarrier, rebootstrap::RecoveryPurpose,
                };
                let ready = ExecCloseCarrier::preparation_from_block(&close, params.max_block_mass as usize)
                    .map_err(|_| "missing selected EXEC preparation")?;
                let epoch = state.tb1_common_prepared_epoch(ready)?.ok_or("missing selected common epoch")?;
                let joint = state.tb1_common_joint_ready(epoch.assignment)?.ok_or("missing selected Joint Ready")?;
                let authority = state.tb1_cohort_authority(epoch.assignment)?.ok_or("unbound paid cohort")?;
                if !joint.matches_common(&epoch) || joint.block != ready || epoch.authority_id != Some(authority) {
                    return Err("paid EXEC does not use the selected Joint Ready and authority".into());
                }
                let round = epoch.round_ref(RecoveryPurpose::Role);
                let predecessor = if state.tb1_common_handover(round)?.is_some() {
                    let (statement, _) = Statement::audit_handover(params, state, round)?;
                    let [id, successor, _] = state.tb1_cohort_successor(statement.parent_authority)?.ok_or("missing selected successor")?;
                    if id != epoch.assignment || successor != authority {
                        return Err("paid successor differs from selected predecessor".into());
                    }
                    Some(statement.parent_authority)
                } else {
                    let initial = state.tb1_common_initial_recovery()?.ok_or("missing initial recovery")?;
                    if initial.terms.assignment() != epoch.assignment {
                        return Err("paid epoch differs from initial recovery".into());
                    }
                    None
                };
                report["cohort"] = serde_json::json!({"assignment":epoch.assignment,"authority":authority,
                    "generation":epoch.epoch_number,"jointReady":ready,"predecessor":predecessor});
            }
            // A restart policy is also present during ordinary operation. Only
            // an outage audit certifies an actual emergency start for this EXEC.
            if !ordinary_devnet_final && params.is_paid_devnet() && params.palw_tb1_generation.is_some_and(|r| r.restart.is_some()) {
                use kaspa_consensus_core::palw_tb1::{
                    common_role::handover::{authorization::Statement, restart::ledger},
                    exec_close_carrier::ExecCloseCarrier, rebootstrap::RecoveryPurpose,
                };
                let ready = ExecCloseCarrier::preparation_from_block(&close, params.max_block_mass as usize)
                    .map_err(|_| "missing EXEC preparation")?;
                let epoch = state.tb1_common_prepared_epoch(ready)?.ok_or("missing prepared generation")?;
                let joint = state.tb1_common_joint_ready(epoch.assignment)?.ok_or("missing joint Ready")?;
                let (statement, voters) = Statement::audit_handover(params, state, epoch.round_ref(RecoveryPurpose::Role))?;
                let key = ledger::consumption_key(&statement);
                let row = state.tb1_restart_record(key)?.ok_or("missing restart receipt")?;
                let from = row.service_from.checked_add(row.windows.from_offset).ok_or("restart window overflow")?;
                let until = row.service_from.checked_add(row.windows.until_offset).ok_or("restart window overflow")?;
                if joint.block != ready || joint.plan != epoch.assignment || row.assignment != epoch.assignment
                    || row.authority != statement.id() || row.consumed_block != epoch.activated_at
                    || !(from..until).contains(&row.consumed_at) || row.certified_at >= statement.deadline_exclusive_daa
                {
                    return Err("Final did not use the authenticated emergency start".into());
                }
                report["restart"] = serde_json::json!({"assignment":epoch.assignment, "key":key, "voters":voters,
                    "certificate":row.certified_block, "certifiedDaa":row.certified_at, "start":row.consumed_block,
                    "startDaa":row.consumed_at, "from":from, "until":until, "ready":ready});
            }
            let close_daa = close.header.daa_score;
            if !params.palw_ticket_qualified_panel_active_at(close_daa)
                || params.palw_paid_registration_target(close_daa) != Some((reg.difficulty, reg.target)) {
                return Err("Final registration differs from the winner policy and target at its EXEC close".into());
            }
            if let [approval_file] = approval_files {
                let approval = accepted_body(approval_file.as_ref(), 64 << 20)?;
                let funding = Moe2AwardSource::from_transactions(approval.transactions.iter())
                    .map_err(|_| "missing G14 approval funding reference")?;
                if approval.hash() != receipt.approval || funding.reference != source.reference || draw.chain != chain.as_bytes() {
                    return Err("G14 approval differs from the selected Final or its funded claim".into());
                }
                use kaspa_consensus_core::palw_tb1::panel_reply_carrier::actor_id;
                use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
                let producer = state.bond(&receipt.miner).ok_or("missing Final producer bond")?;
                let producer_key = producer.pubkey.as_slice().try_into().map_err(|_| "invalid producer replay key")?;
                let producer_actor = actor_id(&MLDSA87VerificationKey::new(producer_key));
                let executor_actor = actor_id(&MLDSA87VerificationKey::new(*reg.owner));
                if receipt.actor == executor_actor || receipt.actor == producer_actor {
                    return Err("G14 approval belongs to the executor or producer of this Original".into());
                }
                let marker = draw.verify_signed_replies(&approval)?;
                report["g14Approval"] = serde_json::json!({"block":approval.hash(),"daa":approval.header.daa_score,
                    "actor":receipt.actor,"executorActor":executor_actor,"producerActor":producer_actor,
                    "duty":Hash64::from_bytes(draw.duty),"marker":Hash64::from_bytes(marker)});
            }
            let quote = reg.quote.ok_or("missing Original payment quote")?;
            let parsed: misaka_palw_remote::tb1_exposure::exec_input::LocalOriginalBody = borsh::from_slice(body.body)?;
            report["winner"] = serde_json::json!({"accepted":accepted,"descriptor":descriptor,"model":quote.model,
                "inventoryRoot":reg.model_root,"tokenizerId":reg.tokenizer,
                "registration":hex(&reg.key),"closeDaa":close_daa,"difficultySnapshot":reg.difficulty,"target":hex(&reg.target),"ticket":hex(&parsed.ticket),"counts":parsed.counts,
                "roots":parsed.roots,"originalDaa":orig.header.daa_score});
        }
        _ => return Err("expected both ORIGINAL_BLOCK_JSON and EXEC_CLOSE_BLOCK_JSON for winner verification".into()),
    }
    println!("{}",report);
    Ok(())
}

/// Confirm the original funded slot on the retained branch without a new signature.
pub(super) fn before_original(params: &Params, state: &PalwChainStateV2, committed: Hash64, args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
    use kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistrationProfile;
    let [expected, path, slot, key, freeze, terms] = args else { return Err("expected HEADER_COMMITMENT CLOSE_BODY SLOT KEY FREEZE TERMS".into()) };
    if !params.private_paid_qf1() || expected.parse::<Hash64>()? != committed { return Err("wrong paid branch or root".into()); }
    let close = accepted_body(&PathBuf::from(path), 64 << 20)?;
    let receipt = state.tb1_exec_close_receipt(close.hash()).ok_or("close absent on current branch")?;
    let slot: u64 = slot.parse()?;
    let (_, row, _) = ExecCloseCarrier::read_accepted_registration(&close, &receipt, slot).map_err(|_| "unverified close slot")?;
    let point = state.last_point().ok_or("missing current chain point")?;
    if !matches!(row.profile, ExecRegistrationProfile::PrivatePaidQf1 { .. }) || Hash64::from_bytes(row.key) != key.parse::<Hash64>()?
        || Hash64::from_bytes(receipt.freeze_id) != freeze.parse::<Hash64>()? || point.daa_score >= row.deadline_exclusive_daa {
        return Err("wrong paid registration, freeze or expired slot".into());
    }
    let request: Request = serde_json::from_slice(&read(terms.as_ref(),64 << 10)?)?;
    let ExecRegistrationProfile::PrivatePaidQf1 { descriptor, .. } = row.profile else { return Err("wrong profile".into()) };
    let owner = ml_dsa_87::generate_key_pair(seed(&request.owner_seed)?);
    if row.owner.as_slice() != owner.verification_key.as_slice() || request.slot != slot || request.deadline_exclusive != row.deadline_exclusive_daa
        || row.nonce != request.nonce || row.max_leaves != request.max_leaves || row.decode_tokens != request.decode_limit
        || ExecCloseCarrier::closure_from_block(&close, 64 << 20).map_err(|_| "invalid EXEC closure")?.commitment(request.parent) != receipt.freeze_id || row.beneficiary != request.beneficiary || row.accounting != request.accounting
        || !matches!(row.profile, ExecRegistrationProfile::PrivatePaidQf1 { accepted, .. } if accepted == request.accepted) {
        return Err("retained request differs from signed slot".into());
    }
    let tokenizer = read(&request.tokenizer,32 << 20)?;
    let job = read(&request.job,32 << 10)?;
    let prompt = Qf1Prompt::from_registered_tokenizer(&tokenizer,row.tokenizer,descriptor,std::str::from_utf8(&job)?,32 << 20,32 << 10)?;
    // This only checks the saved prompt against its signed commitment; no attempt or execution is produced.
    prompt.check_paid_job(&row)?;
    let funded = Moe2ExecSlot { registration: row.key, slot, close: close.hash(), close_daa:close.header.daa_score,
        quote:row.quote.ok_or("missing signed quote")? };
    Moe2AwardReference::for_slot(Hash64::default(), [0;32], &funded).check_parent_reservation(state, point.daa_score)?;
    if state.tb1_exec_certificate(close.hash()).is_some() {
        let rows = state.qf1_panel_intake(close.hash(),point.block).ok_or("certified close has no intake index")?;
        for entry in rows { if entry?.0 == slot { return Err("slot already has an Original".into()); } }
    }
    println!("{}",serde_json::json!({"close":close.hash(),"registrationKey":key,"reservation":funded.reservation_key(),"slot":slot,"current":point.block,"committedRoot":committed}));
    Ok(())
}

/// Reopen a timely pair of canonical replies on the selected state without a
/// model, tokenizer or signing key. With only a claim, report request progress.
pub(super) fn inspect_end(params: &Params, state: &PalwChainStateV2, args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::{
        palw_attempt_v2::palw_network_domain_v2_for,
        palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        palw_qf1::terminal::{Qf1TerminalContext, TerminalOutcome},
        palw_tb1::{panel_material::PublicEndRecord, qf1_original_carrier::{Qf1OriginalCarrier, signing_id}},
    };
    use misaka_palw_remote::tb1_exposure::exec_input::{LOCAL_ORIGINAL_DOMAIN, LocalOriginalBody};
    let [id, proof @ ..] = args else { return Err("expected paid Original ID".into()) };
    if !params.private_paid_qf1_fast() { return Err("expected fast paid genesis".into()); }
    let claim: Hash64 = id.parse()?;
    let point = state.last_point().ok_or("missing selected point")?;
    let draw = state.qf1_panel_draw(claim);
    let records = [PublicEndRecord::LastChunk, PublicEndRecord::End];
    let requests = records.map(|r| state.qf1_public_answer_request(claim, r));
    let actors = records.map(|r| r.request_key(claim));
    let mut result = serde_json::json!({"point":point.block,"stateRoot":state.state_root(),"genesis":params.genesis.hash,
        "claim":claim,"daa":point.daa_score,"deadline":draw.as_ref().map(|d|d.deadline),"requests":requests,"actors":actors});
    if !proof.is_empty() {
        let [close, orig, chunk_reply, end_reply] = proof else { return Err("expected close, Original and two selected replies".into()) };
        if requests.iter().any(Option::is_none) || requests[0] == requests[1] { return Err("missing distinct fulfilled requests".into()); }
        let draw = draw.ok_or("no assigned duty")?;
        let close = accepted_body(close.as_ref(),64<<20)?;
        let original = accepted_body(orig.as_ref(),64<<20)?;
        if state.qf1_original_receipt(claim).map(|p|p.0) != Some(original.hash()) || draw.original_block != original.hash() {
            return Err("different selected Original".into());
        }
        let reference = Moe2AwardReference::from_transactions(original.transactions.iter()).map_err(|_| "missing award reference")?;
        if reference.claim != claim || reference.close != close.hash() { return Err("different paid slot".into()); }
        let receipt = state.tb1_exec_close_receipt(close.hash()).ok_or("unaccepted close")?;
        let cert = state.tb1_exec_certificate(close.hash()).ok_or("missing EXEC certificate")?;
        let (context, registration, _) = ExecCloseCarrier::read_accepted_registration(&close,&receipt,reference.slot)
            .map_err(|_| "invalid signed paid registration")?;
        let attempt = qf1::attempt(context,&cert.beacon_seed())?;
        let wire = Qf1OriginalCarrier::from_block(&original).map_err(|_| "missing Original carrier")?;
        let chain = palw_network_domain_v2_for(params.net.to_string().as_bytes(),Some(params.genesis.hash)).as_bytes();
        if reference.attempt != attempt || signing_id(&chain,&registration.key,reference.slot,&attempt,wire.body) != claim {
            return Err("signed Original ID or attempt differs".into());
        }
        ml_dsa_87::verify(&ml_dsa_87::MLDSA87VerificationKey::new(*registration.owner),claim.as_byte_slice(),
            LOCAL_ORIGINAL_DOMAIN,&ml_dsa_87::MLDSA87Signature::new(*wire.signature)).map_err(|_| "Original signature differs")?;
        let body: LocalOriginalBody = borsh::from_slice(wire.body)?;
        let mut disclosure = Vec::new();
        let mut replies = Vec::new();
        for (record, file) in records.into_iter().zip([chunk_reply,end_reply]) {
            let reply = accepted_body(file.as_ref(),64<<20)?;
            let (bytes, path) = state.qf1_public_answer_opening(claim,&reply,record).ok_or("reply does not open timely selected request")?;
            disclosure.extend_from_slice(bytes);
            disclosure.extend_from_slice(path);
            replies.push(reply.hash());
        }
        let court = Qf1TerminalContext { attempt, counts: body.counts, roots: &body.roots, decode_limit: registration.decode_tokens };
        if court.judge_end(&disclosure)? != TerminalOutcome::ChallengeNotEstablished { return Err("paid End conflicts with the Original".into()); }
        result["original"] = serde_json::json!(original.hash());
        result["close"] = serde_json::json!(close.hash());
        result["attempt"] = serde_json::json!(hex(&attempt));
        result["replies"] = serde_json::json!(replies);
        result["wireBytes"] = serde_json::json!(disclosure.len());
        result["wireHex"] = serde_json::json!(hex(&disclosure));
        result["outcome"] = serde_json::json!("ChallengeNotEstablished");
    }
    println!("{}",result);
    Ok(())
}
