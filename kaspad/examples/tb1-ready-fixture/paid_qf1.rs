//! Build a fresh local paid EXEC from real bytes and an accepted common registration.
use kaspa_consensus_core::{
    Hash64,
    config::{Config, params::Params},
    palw_model_market_v1::moe2::{
        Moe2WorkerPlan,
        settlement::{Moe2ExecSlot, Moe2PreDrawQuote},
    },
    palw_qf1::{self, private_paid},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        exec_close_carrier::ExecCloseCarrier,
        exec_registration::{REGISTRATION_DOMAIN, SignedExecRegistration, input_set_root, registration_key},
        freeze::Tb1MiningClosure,
        qualification::QualifiedExecPanel,
    },
    tx::{TransactionOutpoint, UtxoEntry},
};
use libcrux_ml_dsa::{ml_dsa_65, ml_dsa_87};
use misaka_palw_remote::tb1_exposure::{
    exec_input::ExecInputTerms,
    qf1::{Qf1Prompt, Qf1Use},
};
use serde::Deserialize;
use std::{fs::File, io::Read, path::PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Funding {
    point: TransactionOutpoint,
    output: kaspa_rpc_core::RpcTransactionOutput,
    accepting_daa: u64,
    payer_seed: PathBuf,
    fee_cap: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    artifact: PathBuf,
    tokenizer: PathBuf,
    job: PathBuf,
    quote_borsh: PathBuf,
    owner_seed: PathBuf,
    funder_seed: PathBuf,
    accepted: Hash64,
    parent: Hash64,
    beneficiary: Hash64,
    accounting: Hash64,
    nonce: [u8; 32],
    slot: u64,
    decode_limit: u32,
    max_leaves: u64,
    deadline_exclusive: u64,
    close_funding: Funding,
    program_funding: Funding,
}

fn read(path: &std::path::Path, cap: usize) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(cap as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > cap {
        return Err("paid fixture input exceeds byte limit".into());
    }
    Ok(bytes)
}

fn seed(path: &std::path::Path) -> Result<[u8; 32], Box<dyn std::error::Error>> {
    read(path, 32)?.try_into().map_err(|_| "expected a 32-byte signing seed".into())
}

fn randomness() -> std::io::Result<[u8; 32]> {
    let mut bytes = [0; 32];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub(super) fn build(
    params: &Params,
    state: &PalwChainStateV2,
    preparation: Hash64,
    rounds: &QualifiedExecPanel,
    args: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let [request] = args else { return Err("expected paid QF1 request JSON path".into()) };
    if !params.private_paid_qf1() {
        return Err("paid QF1 requires fow1-paid-qf1-v1".into());
    }
    let request: Request = serde_json::from_slice(&read(request.as_ref(), 64 << 10)?)?;
    let class = private_paid::CLASS.parse()?;
    let inventory = private_paid::INVENTORY.parse()?;
    let descriptor = private_paid::DESCRIPTOR.parse()?;
    let tokenizer = private_paid::TOKENIZER.parse()?;
    let decision = state.common_admission_decision(request.accepted).ok_or("missing requested common decision")?;
    let point = state.last_point().ok_or("missing preparation point")?;
    let quote: Moe2PreDrawQuote = borsh::from_slice(&read(&request.quote_borsh, 4096)?)?;
    if !decision.yes
        || state.effective_common_admission(class) != Some(decision)
        || decision.proposal.descriptor != descriptor
        || decision.proposal.artifact_root != inventory
        || !state.common_model_mining_authorized(class, point.daa_score)
        || (quote.model, quote.artifact_root, quote.plan) != (class, inventory, Moe2WorkerPlan::Moe3Atoms)
        || quote.limits.max_reward == 0
        || quote.deadline < request.deadline_exclusive
        || request.close_funding.point == request.program_funding.point
    {
        return Err("paid QF1 request differs from current admission, bounded funding or fee inputs".into());
    }
    let funder = ml_dsa_87::generate_key_pair(seed(&request.funder_seed)?);
    let bond = state.bond(&quote.funding_bond).ok_or("missing funding bond")?;
    if bond.pubkey.as_slice() != funder.verification_key.as_slice() {
        return Err("funding bond key differs".into());
    }
    let artifact = misaka_palw_tir_exec::node::TirArtifactV1::open(&request.artifact)?;
    let instance = misaka_palw_sdk::qf1_local::bind(&artifact)?;
    let id = instance.identity();
    if (id.class, id.inventory, id.descriptor, id.tokenizer) != (class, inventory, descriptor, tokenizer) {
        return Err("held real model differs from the isolated paid profile".into());
    }
    let input = read(&request.job, 32 << 10)?;
    let tokenizer_bytes = read(&request.tokenizer, 32 << 20)?;
    let prompt = Qf1Prompt::from_registered_tokenizer(
        &tokenizer_bytes,
        tokenizer,
        descriptor,
        std::str::from_utf8(&input)?,
        32 << 20,
        32 << 10,
    )?;
    let owner = ml_dsa_65::generate_key_pair(seed(&request.owner_seed)?);
    let terms = ExecInputTerms {
        qf1: Some(Qf1Use::PrivatePaid { prompt: &prompt, accepted: request.accepted }),
        registration_anchor: preparation,
        candidate_set: rounds.panel().roster_root,
        beneficiary: request.beneficiary.as_bytes(),
        model_root: inventory,
        class_id: class,
        tokenizer,
        job_tokens: prompt.job_tokens(),
        vocab: qf1::VOCAB,
        max_positions: qf1::CONTEXT,
        decode_tokens: request.decode_limit,
        max_leaves: request.max_leaves,
        nonce: request.nonce,
        policy: quote.policy.as_bytes(),
        difficulty: params.genesis.hash.as_bytes(),
        target: private_paid::TARGET,
        accounting: request.accounting.as_bytes(),
        moe2_quote: Some(quote),
        open_daa: point.daa_score,
        deadline_exclusive_daa: request.deadline_exclusive,
    };
    let context = terms.registration_preimage(preparation, rounds, &owner.verification_key, qf1::CONTEXT as usize)?;
    let key = registration_key(&context);
    let signature = ml_dsa_65::sign(&owner.signing_key, &key, REGISTRATION_DOMAIN, randomness()?).map_err(|_| "owner signature")?;
    let funding_ref = Moe2ExecSlot::consent_ref(key, request.slot);
    let consent = ml_dsa_87::sign(&funder.signing_key, &funding_ref, Moe2ExecSlot::CONSENT_DOMAIN, randomness()?)
        .map_err(|_| "funding signature")?;
    let row = SignedExecRegistration {
        context: &context,
        owner_signature: &signature,
        slot: request.slot,
        funding_ref,
        quote_consent: Some(&consent),
    };
    let root =
        input_set_root(preparation, rounds.commitment(), &[(request.slot, (key, funding_ref))].into()).map_err(|_| "input root")?;
    let closure =
        Tb1MiningClosure { round: *rounds.exec(), qual_root: rounds.exec_qual(), consumer_set_root: root, policy_root: terms.policy };
    let close = ExecCloseCarrier::encode(
        &closure,
        preparation,
        Hash64::from_bytes(rounds.commitment()),
        &[row],
        1,
        params.max_block_mass as usize,
    )
    .map_err(|_| "invalid signed paid close")?;
    let (layout, metadata): (Vec<u8>, qf1::ReadoutMetadata) = borsh::from_slice(&instance.program_disclosure()?)?;
    let program =
        kaspa_consensus_core::palw_tb1::moe2_exec_close::ballot_program_payload(descriptor, &borsh::from_slice(&layout)?, &metadata)?;
    let config = Config::new(params.clone());
    let fund = |funding: Funding, bytes| -> Result<_, Box<dyn std::error::Error>> {
        let payer = ml_dsa_87::generate_key_pair(seed(&funding.payer_seed)?);
        let entry = UtxoEntry::new(funding.output.value, funding.output.script_public_key, funding.accepting_daa, false);
        let mut tx = kaspa_pq_validator_core::palw_carrier::fund_holder_carrier(
            &config,
            &payer,
            funding.point,
            &entry,
            bytes,
            funding.fee_cap,
        )?;
        tx.finalize();
        Ok(kaspa_rpc_core::RpcTransaction::from(&tx))
    };
    let transactions = [fund(request.close_funding, close)?, fund(request.program_funding, program)?];
    println!(
        "{}",
        serde_json::json!({"transactions":transactions,"freeze":Hash64::from_bytes(closure.commitment(request.parent)),
        "registrationKey":Hash64::from_bytes(key),"fundingConsent":Hash64::from_bytes(funding_ref),"slot":request.slot,"class":class,"descriptor":descriptor})
    );
    Ok(())
}
