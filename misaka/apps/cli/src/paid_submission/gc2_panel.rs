//! Independently journal owner and worker consent and fund the exact sealed P2 carrier.
use super::{
    error,
    signing_journal::{self, Journal, Step},
};
use crate::{CliError, CliResult, node::Ctx, wallet};
use clap::{Subcommand, ValueEnum};
use kaspa_consensus_core::{
    Hash64,
    config::Config,
    palw_gc2::{
        panel,
        panel_v2::{self, PanelEnrollmentTermsV2, PanelEnrollmentV2},
    },
    palw_state_v2::PalwBondKeyV2,
    palw_tb1::exec_registration::ExecRegistration,
    tx::TransactionOutpoint,
};
use kaspa_rpc_core::api::rpc::RpcApi;
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use misaka_cli::paid_hex64::{fund, read};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Subcommand, Debug)]
pub(crate) enum Cmd {
    /// Create the funded slot owner's pre-close registration. The next steps require independent Panel and fee grants.
    PrepareOriginal {
        #[arg(long)]
        grant: PathBuf,
        #[arg(long)]
        preparation: Hash64,
        #[arg(long)]
        journal: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Review the terms, per-position capital and replay count under the selected registration.
    Inspect {
        #[arg(long)]
        spec: PathBuf,
    },
    /// Sign as the registered Bond owner or worker, retaining a restart-safe intent.
    Sign {
        #[arg(long)]
        spec: PathBuf,
        #[arg(long, value_enum)]
        party: Party,
        #[command(flatten)]
        key: crate::KeyArgs,
        #[arg(long)]
        journal: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Verify both consents and persist a fee-funded transaction before optional submission.
    Fund {
        #[arg(long)]
        spec: PathBuf,
        #[arg(long)]
        owner_approval: PathBuf,
        #[arg(long)]
        worker_approval: PathBuf,
        #[arg(long)]
        funding: PathBuf,
        #[arg(long)]
        journal: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        submit: bool,
    },
}
#[derive(Clone, Copy, Debug, ValueEnum, Serialize, Deserialize, Eq, PartialEq)]
pub(crate) enum Party {
    Owner,
    Worker,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Spec {
    profile: Hash64,
    pinned_block: Hash64,
    registration_context: Option<PathBuf>,
    registration_signature: Option<PathBuf>,
    descriptor: Option<PathBuf>,
    prepared_original: Option<PathBuf>,
    exec_slot: u64,
    bond: TransactionOutpoint,
    worker_public_key: String,
    role_generation: u64,
    gate_c_capital: u64,
    gate_c_positions: u16,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    party: Party,
    enrollment: Hash64,
    message: Hash64,
    signature: String,
}
fn bytes<const N: usize>(hex: &str) -> Result<[u8; N], CliError> {
    if hex.len() != N * 2 {
        return Err(error("invalid Panel key or signature length"));
    }
    let mut raw = [0; N];
    faster_hex::hex_decode(hex.as_bytes(), &mut raw).map_err(error)?;
    Ok(raw)
}
fn check(approval: &Approval, party: Party, id: Hash64, message: Hash64, expected: &[u8; 2592]) -> Result<[u8; 4627], CliError> {
    if (approval.party, approval.enrollment, approval.message) != (party, id, message) {
        return Err(error("P2 approval scope differs"));
    }
    let sig = bytes(&approval.signature)?;
    ml_dsa_87::portable::verify(
        &MLDSA87VerificationKey::new(*expected),
        message.as_byte_slice(),
        panel_v2::ENROLLMENT_DOMAIN_V2,
        &MLDSA87Signature::new(sig),
    )
    .map_err(|_| error("invalid P2 party consent"))?;
    Ok(sig)
}
fn read_approval(path: &Path) -> Result<Approval, CliError> {
    serde_json::from_slice(&read(path, 16 << 10).map_err(error)?).map_err(error)
}

/// Read the real Bond output before consent, funding or submission. This is a
/// conservative preflight; native candidate admission remains authoritative.
pub(super) async fn check_native_backing_at_sink(
    node: &wallet::NodeView,
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    sink: Hash64,
    selected_daa: u64,
    point: TransactionOutpoint,
) -> CliResult {
    use kaspa_consensus_core::{
        palw_state_v2::gc2_panel_v2::verify_panel_funding_owner_v2,
        tx::{ScriptPublicKey, ScriptVec, UtxoEntry},
    };
    let bond = state.bond(&PalwBondKeyV2(point)).ok_or_else(|| error("selected P2 funding Bond is absent"))?;
    if bond.pubkey.len() != 2592 {
        return Err(error("invalid selected P2 Bond owner key"));
    }
    let before = node.client.get_block_dag_info().await.map_err(error)?;
    if before.sink != sink || before.virtual_daa_score < selected_daa {
        return Err(error("P2 backing preflight requires its current selected sink"));
    }
    let requested = format!("{}:{}", point.transaction_id, point.index);
    let read = node
        .client
        .get_palw_acceptance_reads(kaspa_rpc_core::GetPalwAcceptanceReadsRequest {
            reserve_blocks: Vec::new(),
            outpoints: vec![requested.clone()],
        })
        .await
        .map_err(error)?;
    if !read.available
        || read.sink != sink.to_string()
        || read.virtual_daa != before.virtual_daa_score
        || !read.reserve_balances.is_empty()
        || read.outpoints.len() != 1
    {
        return Err(error("P2 native backing view is unavailable or changed"));
    }
    let entry = &read.outpoints[0];
    if entry.outpoint != requested || !entry.present {
        return Err(error("P2 responsibility outpoint is absent or spent"));
    }
    let mut script = [0u8; 69];
    if entry.script_hex.len() != 2 * script.len() {
        return Err(error("P2 responsibility output has no canonical owner script"));
    }
    faster_hex::hex_decode(entry.script_hex.as_bytes(), &mut script).map_err(error)?;
    let held = UtxoEntry::new(
        entry.amount,
        ScriptPublicKey::new(entry.script_version, ScriptVec::from_slice(&script)),
        entry.block_daa_score,
        entry.is_coinbase,
    );
    verify_panel_funding_owner_v2(&bond.pubkey, &held).map_err(error)?;
    if bond.collateral.checked_add(bond.slashed).is_none_or(|amount| held.amount < amount) {
        return Err(error("P2 native backing amount does not cover its Bond"));
    }
    // A child's DAA need not be head + 1. Already mature at the selected
    // head is a sufficient condition and never borrows maturity from a guess.
    if held.is_coinbase
        && held.block_daa_score.checked_add(node.params.coinbase_maturity()).is_none_or(|maturity| maturity > selected_daa)
    {
        return Err(error("P2 native backing is not mature at the selected head"));
    }
    let after = node.client.get_block_dag_info().await.map_err(error)?;
    if after.sink != before.sink || after.virtual_daa_score != before.virtual_daa_score {
        return Err(error("P2 selected context changed during native backing preflight"));
    }
    Ok(())
}

async fn prepare_original(ctx: &Ctx, grant: &Path, preparation: Hash64, journal: &Path, out: &Path) -> CliResult {
    use misaka_cli::paid_registration::p2_opening::{MAX_OPENING_BYTES, OpenGrant, SignedOpening, Source};
    let grant_bytes = read(grant, 64 << 10).map_err(error)?;
    let grant: OpenGrant = serde_json::from_slice(&grant_bytes).map_err(error)?;
    let node = wallet::connect(ctx).await?;
    super::check_paid_profile(&node).await?;
    let (view, head) = super::selected_carriage(&node, grant.opening_header).await?;
    let profile = node
        .params
        .isolated_gc2_profile_at(head.daa_score)
        .filter(|p| p.manifest().version == 2 && p.id() == grant.profile)
        .ok_or_else(|| error("requested P2 opening profile is not active"))?;
    let rounds = view
        .state
        .tb1_prepared_mining_pair(preparation, view.parent)
        .map_err(error)?
        .ok_or_else(|| error("selected state does not retain the qualified EXEC/PANEL preparation"))?;
    let (snapshot, prep) = super::selected_carriage(&node, preparation).await?;
    let source = Source {
        genesis: node.params.genesis.hash,
        profile: profile.id(),
        preparation,
        slot: grant.slot(),
        header: head.hash,
        parent: view.parent,
        root: view.committed_root,
        blue: head.blue_score,
        daa: head.daa_score,
    };
    let (review, owner) = grant.review(&node.params, &view.state, &rounds, source, (snapshot.state, prep.daa_score)).map_err(error)?;
    let binding = signing_journal::digest(&("GC2-P2-open", source.genesis, source.profile, source.preparation, source.slot))?;
    let journal = Journal::open(journal, binding)?;
    let request = signing_journal::digest(&(signing_journal::digest(&grant_bytes)?, &review))?;
    if journal.inspect::<SignedOpening>("owner-original", &request, MAX_OPENING_BYTES + 4096)?.is_none() {
        super::mad2_intake_carriage(&node, source.header).await?;
    }
    let opening = match journal.begin::<SignedOpening>("owner-original", &request, MAX_OPENING_BYTES + 4096)? {
        Step::Saved(opening) => opening,
        Step::Fresh(pending) => {
            let opening = review.seal(&owner).map_err(error)?;
            pending.complete(&opening)?;
            opening
        }
    };
    opening.check_source(&node.client, &node.params).await.map_err(error)?;
    opening.parts().map_err(error)?;
    signing_journal::retain(out, &opening, MAX_OPENING_BYTES)
}

pub(crate) async fn run(ctx: &Ctx, cmd: Cmd) -> CliResult {
    use misaka_cli::paid_registration::p2_opening::{MAX_OPENING_BYTES, SignedOpening};
    if let Cmd::PrepareOriginal { grant, preparation, journal, out } = &cmd {
        return prepare_original(ctx, grant, *preparation, journal, out).await;
    }
    let path = match &cmd {
        Cmd::PrepareOriginal { .. } => unreachable!(),
        Cmd::Inspect { spec } | Cmd::Sign { spec, .. } | Cmd::Fund { spec, .. } => spec,
    };
    let spec: Spec = serde_json::from_slice(&read(path, 32 << 10).map_err(error)?).map_err(error)?;
    let node = wallet::connect(ctx).await?;
    let (view, head) = super::mad2_intake_carriage(&node, spec.pinned_block).await?;
    let profile = node
        .params
        .isolated_gc2_profile_at(head.daa_score)
        .filter(|p| p.id() == spec.profile && p.manifest().version == 2)
        .ok_or_else(|| error("P2 enrollment needs the specified adopted isolated profile at this point"))?;
    let (context, descriptor, original_sig) =
        match (&spec.prepared_original, &spec.registration_context, &spec.descriptor, &spec.registration_signature) {
            (Some(path), None, None, None) => {
                let opening: SignedOpening = serde_json::from_slice(&read(path, MAX_OPENING_BYTES).map_err(error)?).map_err(error)?;
                opening.check_source(&node.client, &node.params).await.map_err(error)?;
                if (opening.review.source.profile, opening.review.source.slot) != (spec.profile, spec.exec_slot) {
                    return Err(error("P2 opening differs from the selected profile or slot"));
                }
                opening.parts().map_err(error)?
            }
            (None, Some(context), Some(descriptor), Some(signature)) => (
                read(context, panel::MAX_CONTEXT_BYTES).map_err(error)?,
                read(descriptor, panel::MAX_DESCRIPTOR_BYTES).map_err(error)?,
                read(signature, 4627)
                    .map_err(error)?
                    .try_into()
                    .map_err(|_| error("invalid original registration signature length"))?,
            ),
            _ => return Err(error("provide the retained P2 opening or the three constituent files")),
        };
    let (original, _) = ExecRegistration::verify(&context, &MLDSA87Signature::new(original_sig))
        .map_err(|_| error("invalid signed original registration"))?;
    panel_v2::check_registered_descriptor(&original, &view.state, &node.params, head.daa_score, &descriptor).map_err(error)?;
    let contract = original.gc2_terms.ok_or_else(|| error("missing original GC2 contract"))?;
    let post = original.post_final.ok_or_else(|| error("missing signed G14 liability"))?;
    let quote = original.quote.ok_or_else(|| error("missing funded registration quote"))?;
    let terms = PanelEnrollmentTermsV2 {
        version: 2,
        protocol_profile: profile.id(),
        registration_id: Hash64::from_bytes(original.key),
        exec_slot: spec.exec_slot,
        model: original.class_id,
        bond: PalwBondKeyV2(spec.bond),
        worker_key: bytes(&spec.worker_public_key)?,
        role_generation: spec.role_generation,
        gate_c_capital: spec.gate_c_capital,
        g14_liability: post.panel_liability_sompi,
        not_before_daa: original.open_daa,
        until_daa_exclusive: original.deadline_exclusive_daa,
        retention_until_daa: quote.deadline,
        resource_envelope: contract.resource_envelope,
        gate_c_positions: spec.gate_c_positions,
    };
    terms.check_registration(profile, &original).map_err(error)?;
    let bond = view.state.bond(&terms.bond).ok_or_else(|| error("selected Panel funding Bond is absent"))?;
    let owner: [u8; 2592] = bond.pubkey.as_slice().try_into().map_err(|_| error("invalid selected Bond owner key"))?;
    let owner_vk = MLDSA87VerificationKey::new(owner);
    let id = terms.enrollment_id().map_err(error)?;
    let message = terms.consent_message(&owner_vk).map_err(error)?;
    let request = serde_json::json!({"enrollment":id,"message":message,"profile":spec.profile,
        "registration":terms.registration_id,"slot":spec.exec_slot,"bond":spec.bond,"positions":terms.gate_c_positions});
    let rounds = view
        .state
        .tb1_prepared_mining_pair(original.preparation, view.parent)
        .map_err(error)?
        .ok_or_else(|| error("P2 signed PREPARED is absent at the selected sink"))?;
    if rounds.commitment() != original.qualified_rounds.as_bytes()
        || !rounds.exec().registration_open_at(head.blue_score, head.daa_score)
    {
        return Err(error("P2 enrollment requires the signed PREPARED pair and open EXEC window"));
    }
    check_native_backing_at_sink(&node, &view.state, head.hash, head.daa_score, spec.bond).await?;
    match cmd {
        Cmd::PrepareOriginal { .. } => unreachable!(),
        Cmd::Inspect { .. } => {
            let positions =
                (0..terms.gate_c_positions).map(|i| terms.position_liability(i)).collect::<Result<Vec<_>, _>>().map_err(error)?;
            println!(
                "{}",
                serde_json::json!({"enrollment":request,"g14Sompi":terms.g14_liability,"gateCCapitalSompi":terms.gate_c_capital,
                "workerActor":kaspa_consensus_core::palw_tb1::panel_reply_carrier::actor_id(&libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(terms.worker_key)),
                "positionSompi":positions,"fullReplays":terms.full_replay_units().map_err(error)?,"retentionUntilDaa":terms.retention_until_daa})
            );
        }
        Cmd::Sign { party, key, journal, out, .. } => {
            let expected = if party == Party::Owner { &owner } else { &terms.worker_key };
            if let Some(path) = &key.key_file {
                crate::keys::require_key_file_mode(path)?;
            }
            let signer = key.source().load_key()?;
            if signer.public_key() != expected {
                return Err(error("local key differs from selected P2 party"));
            }
            let binding =
                signing_journal::digest(&("GC2-P2", spec.profile, terms.registration_id, terms.exec_slot, spec.bond, party))?;
            let journal = Journal::open(&journal, binding)?;
            let approval = match journal.begin::<Approval>("panel-consent", &request, 16 << 10)? {
                Step::Saved(saved) => saved,
                Step::Fresh(intent) => {
                    let signature = signer.sign_with_context(message.as_byte_slice(), panel_v2::ENROLLMENT_DOMAIN_V2);
                    let approval = Approval { party, enrollment: id, message, signature: faster_hex::hex_string(&signature) };
                    check(&approval, party, id, message, expected)?;
                    intent.complete(&approval)?;
                    approval
                }
            };
            check(&approval, party, id, message, expected)?;
            signing_journal::retain(&out, &approval, 16 << 10)?;
        }
        Cmd::Fund { owner_approval, worker_approval, funding, journal, out, submit, .. } => {
            let owner_sig = check(&read_approval(&owner_approval)?, Party::Owner, id, message, &owner)?;
            let worker_sig = check(&read_approval(&worker_approval)?, Party::Worker, id, message, &terms.worker_key)?;
            let packet = panel_v2::encode_enrollment_v2(&terms, &context, &descriptor, &original_sig, &owner_sig, &worker_sig)
                .map_err(error)?;
            PanelEnrollmentV2::decode(&packet).map_err(error)?.verify_signatures(profile, &owner_vk).map_err(error)?;
            let raw_funding = read(&funding, 64 << 10).map_err(error)?;
            let input: misaka_cli::paid_hex64::Funding = serde_json::from_slice(&raw_funding).map_err(error)?;
            if input.point == spec.bond || view.state.bond(&PalwBondKeyV2(input.point)).is_some() {
                return Err(error("P2 fee input is a liability Bond"));
            }
            let binding = signing_journal::digest(&("GC2-P2-funding", spec.profile, input.point))?;
            let journal = Journal::open(&journal, binding)?;
            let request = serde_json::json!({"pinned":spec.pinned_block,"parent":view.parent,"profile":profile.id(),
                "packet":signing_journal::digest(&packet)?,"fee":signing_journal::digest(&raw_funding)?});
            let stage = match journal.begin::<super::SignedStage>("panel-transaction", &request, 512 << 10)? {
                Step::Saved(saved) => saved,
                Step::Fresh(intent) => {
                    super::check_spendable_fee_input(&node, &input).await?;
                    let tx = fund(&Config::new(node.params.clone()), input, packet).map_err(error)?;
                    let stage = super::SignedStage {
                        genesis: node.params.genesis.hash,
                        pinned_block: spec.pinned_block,
                        source_parent: view.parent,
                        expected_producer_peer: None,
                        common_panel_close: None,
                        g14_approval: None,
                        public_final: None,
                        model_admission: None,
                        fresh_commitment: None,
                        transactions: vec![tx],
                    };
                    intent.complete(&stage)?;
                    stage
                }
            };
            signing_journal::retain(&out, &stage, 512 << 10)?;
            if submit {
                super::submit(ctx, &out).await?;
            }
        }
    }
    Ok(())
}
