//! Display-only approval. No model admission, control, funding or network publication.
use super::{
    ReviewedBlock, error, mad2_intake_carriage,
    signing_journal::{Journal, Step, digest},
    write_new_json,
};
use crate::{CliError, CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64,
    palw_tb1::mad2_admission::metadata::{Bundle, Draft, MAX_BUNDLE_BYTES, MAX_PNG_BYTES, SIGN_DOMAIN, Scope, Vote},
};
use kaspa_rpc_core::api::rpc::RpcApi;
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::{monetary_material::try_exclusive_lease, tb1_exposure::holder_key};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const VOTE_LIMIT: usize = 32 << 10;

#[derive(Debug, clap::Args)]
pub(crate) struct Selection {
    #[command(flatten)]
    reviewed: ReviewedBlock,
    #[arg(long)]
    model: Hash64,
}

#[derive(Debug, clap::Subcommand)]
pub(crate) enum Action {
    /// Write an unsigned draft containing the exact PNG and selected committee.
    Prepare {
        #[command(flatten)]
        selection: Selection,
        #[arg(long)]
        name: String,
        #[arg(long)]
        symbol: String,
        #[arg(long, default_value = "")]
        description: String,
        #[arg(long)]
        image_png: PathBuf,
        #[arg(long)]
        revision: u64,
        #[arg(long)]
        valid_from_daa: u64,
        #[arg(long)]
        valid_until_daa_exclusive: u64,
        #[arg(long)]
        out: PathBuf,
    },
    /// Approve only the reviewed display ballot. Reuse the original committee custody directory.
    Sign {
        #[command(flatten)]
        selection: Selection,
        #[arg(long)]
        draft: PathBuf,
        #[arg(long)]
        approved_message: Hash64,
        #[arg(long)]
        slot: u32,
        #[arg(long)]
        directory: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Combine one --vote file per distinct approving seat into a local bundle.
    Assemble {
        #[command(flatten)]
        selection: Selection,
        #[arg(long)]
        draft: PathBuf,
        #[arg(long, required = true)]
        vote: Vec<PathBuf>,
        #[arg(long)]
        out: PathBuf,
    },
    /// Check a draft or quorum bundle at the selected tip, optionally extracting its PNG.
    Inspect {
        #[command(flatten)]
        selection: Selection,
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        extract_png: Option<PathBuf>,
    },
}

fn read(path: &Path, limit: usize) -> Result<Vec<u8>, CliError> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).map_err(error)?;
    let meta = file.metadata().map_err(error)?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(error("expected a bounded regular metadata input"));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes).map_err(error)?;
    if bytes.len() > limit {
        return Err(error("metadata input grew during read"));
    }
    Ok(bytes)
}

fn new_output(path: &Path) -> CliResult {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if !parent.is_dir() {
        return Err(error("metadata output directory is missing"));
    }
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(error("metadata output exists or is inaccessible")),
    }
}

fn write(path: &Path, value: &impl Serialize) -> CliResult {
    if serde_json::to_vec(value).map_err(error)?.len() > MAX_BUNDLE_BYTES {
        return Err(error("metadata output exceeds bundle limit"));
    }
    write_new_json(path, value)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Selected {
    selected_tip: Hash64,
    scope: Scope,
}

async fn current(node: &wallet::NodeView, tip: Hash64, daa: u64, scope: &Scope) -> CliResult {
    let response = node
        .client
        .get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
            view: "model-nft-scope".into(),
            key: format!("{}:{}", scope.model, scope.anchor),
        })
        .await
        .map_err(error)?;
    check_selected(&response, tip, daa, scope)?;
    if node.client.get_block_dag_info().await.map_err(error)?.sink != tip {
        return Err(error("selected tip changed during metadata review"));
    }
    Ok(())
}

fn check_selected(response: &kaspa_rpc_core::GetPalwFenceScheduleResponse, tip: Hash64, daa: u64, scope: &Scope) -> CliResult {
    if !response.available || !response.found || response.now_daa != daa || response.view_json.len() > MAX_BUNDLE_BYTES {
        return Err(error("model metadata authority unavailable at the reviewed tip"));
    }
    let selected: Selected = serde_json::from_str(&response.view_json).map_err(error)?;
    if selected.selected_tip != tip || selected.scope != *scope {
        return Err(error("model metadata scope or selected tip changed"));
    }
    Ok(())
}

async fn selected_header(node: &wallet::NodeView, id: Hash64) -> Result<kaspa_rpc_core::RpcHeader, CliError> {
    let block = node.client.get_block(id, false).await.map_err(error)?;
    let header = kaspa_consensus_core::header::Header::try_from(&block.header).map_err(error)?;
    if block.header.hash != id
        || kaspa_consensus_core::hashing::header::hash(&header) != id
        || !block.verbose_data.is_some_and(|v| v.hash == id && v.is_chain_block)
    {
        return Err(error("metadata anchor or governing decision is not selected"));
    }
    Ok(block.header)
}

async fn selected_scope(
    node: &wallet::NodeView,
    tip: Hash64,
    model: Hash64,
    supplied: Option<&Scope>,
) -> Result<(Scope, u64), CliError> {
    let (view, head) = mad2_intake_carriage(node, tip).await?;
    let scope = match supplied {
        None => Scope::from_selected(&view.state, &node.params, model),
        Some(s) => Scope::at_anchor(&view.state, &node.params, model, s.anchor, s.anchor_daa),
    }
    .map_err(error)?
    .ok_or_else(|| error("model has no eligible display committee"))?;
    if supplied.is_some_and(|s| *s != scope) {
        return Err(error("metadata draft differs from the selected authority or model"));
    }
    let anchor = selected_header(node, scope.anchor).await?;
    if anchor.daa_score != scope.anchor_daa || anchor.blue_score >= head.blue_score {
        return Err(error("invalid metadata anchor clock"));
    }
    for id in [Some(scope.authority), scope.decision_block].into_iter().flatten() {
        if id != scope.anchor && selected_header(node, id).await?.blue_score >= anchor.blue_score {
            return Err(error("metadata authority or model decision postdates its anchor"));
        }
    }
    current(node, tip, head.daa_score, &scope).await?;
    Ok((scope, head.daa_score))
}

fn message(draft: &Draft, daa: u64) -> Result<Hash64, CliError> {
    if daa >= draft.valid_until_daa_exclusive {
        return Err(error("expired model metadata"));
    }
    draft.ballot().map(Hash64::from_bytes).map_err(error)
}

fn summary(draft: &Draft, daa: u64, quorum: bool) -> Result<serde_json::Value, CliError> {
    Ok(json!({"displayOnly":true, "model":draft.scope.model,
        "genesis":draft.scope.genesis, "artifactRoot":draft.scope.artifact_root,
        "authority":draft.scope.authority, "generation":draft.scope.generation, "roster":draft.scope.roster, "revision":draft.revision, "anchor":draft.scope.anchor,
        "validFromDaa":draft.valid_from_daa, "validUntilDaaExclusive":draft.valid_until_daa_exclusive,
        "selectedDaa":daa, "quorumVerified":quorum, "active":quorum && daa >= draft.valid_from_daa && daa < draft.valid_until_daa_exclusive,
        "name":draft.name, "symbol":draft.symbol, "description":draft.description,
        "imageDigest":draft.image_digest().map_err(error)?, "message":message(draft, daa)?}))
}

/// A seat may be renumbered. Bind the local reservation to its public key,
/// and retain the exact slot and reviewed message inside the reservation.
struct Approval {
    path: PathBuf,
    binding: Hash64,
    intent: serde_json::Value,
}

impl Approval {
    fn new(root: &Path, vote_key: Hash64, signer: &[u8; 2592], slot: u32, reviewed: Hash64) -> Result<Self, CliError> {
        let binding = digest(&("model-metadata-v1", vote_key, faster_hex::hex_string(signer)))?;
        Ok(Self {
            path: root.join(format!("model-metadata-{binding}")),
            binding,
            intent: json!({"slot":slot,"message":reviewed,"voteKey":vote_key}),
        })
    }

    // The caller holds the custody directory lease across lookup and creation.
    fn saved(&self) -> Result<Option<Vote>, CliError> {
        match self.path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(error(e)),
            Ok(_) => (),
        }
        Journal::resume(&self.path, self.binding)?
            .inspect("approve", &self.intent, VOTE_LIMIT)?
            .map(Some)
            .ok_or_else(|| error("incomplete model metadata reservation; recover the original signature"))
    }

    fn record(&self, sign: impl FnOnce() -> Result<Vote, CliError>) -> Result<Vote, CliError> {
        new_output(&self.path)?;
        let journal = Journal::open(&self.path, self.binding)?;
        let Step::Fresh(pending) = journal.begin::<Vote>("approve", &self.intent, VOTE_LIMIT)? else {
            return Err(error("concurrent model metadata approval"));
        };
        let vote = sign()?;
        pending.complete(&vote)?;
        Ok(vote)
    }
}

fn roster(scope: &Scope) -> Result<Vec<[u8; 2592]>, CliError> {
    scope
        .keys_hex
        .iter()
        .map(|text| {
            let mut key = [0; 2592];
            if text.len() != 2 * key.len() {
                return Err(error("invalid metadata committee key length"));
            }
            faster_hex::hex_decode(text.as_bytes(), &mut key).map_err(error)?;
            Ok(key)
        })
        .collect()
}

fn check_vote(draft: &Draft, slot: u32, vote: &Vote) -> CliResult {
    if vote.slot != slot {
        return Err(error("saved metadata approval has the wrong seat"));
    }
    vote.verify(draft).map_err(error)
}

fn sign_vote(draft: &Draft, approved: Hash64, slot: u32, key: &ml_dsa_87::MLDSA87KeyPair, random: [u8; 32]) -> Result<Vote, CliError> {
    let ballot = draft.ballot().map_err(error)?;
    if ballot != approved.as_bytes() {
        return Err(error("metadata ballot differs from approval"));
    }
    let sig = ml_dsa_87::sign(&key.signing_key, &ballot, SIGN_DOMAIN, random).map_err(|_| error("model metadata signing failed"))?;
    let vote = Vote { slot, signature_hex: faster_hex::hex_string(sig.as_slice()) };
    check_vote(draft, slot, &vote)?;
    Ok(vote)
}

async fn sign(
    node: &wallet::NodeView,
    tip: Hash64,
    daa: u64,
    draft: &Draft,
    approved: Hash64,
    slot: u32,
    directory: &Path,
) -> Result<Vote, CliError> {
    if message(draft, daa)? != approved {
        return Err(error("reviewed metadata message differs from draft"));
    }
    let keys = roster(&draft.scope)?;
    let signer = keys.get(slot as usize).ok_or_else(|| error("invalid metadata seat"))?;
    let approval = Approval::new(directory, draft.vote_key().map_err(error)?, signer, slot, approved)?;
    let lease = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(directory).map_err(error)?;
    if lease.metadata().map_err(error)?.mode() & 0o077 != 0 {
        return Err(error("expected a private committee custody directory"));
    }
    try_exclusive_lease(&lease).map_err(error)?;
    let vote = if let Some(saved) = approval.saved()? {
        check_vote(draft, slot, &saved)?;
        saved
    } else {
        let key = holder_key::load_signing_seat(directory, &keys, slot as usize).map_err(error)?;
        let random = misaka_cli::paid_hex64::randomness().map_err(error)?;
        current(node, tip, daa, &draft.scope).await?;
        let _writer = node.writer()?;
        approval.record(|| sign_vote(draft, approved, slot, &key, random))?
    };
    current(node, tip, daa, &draft.scope).await?;
    Ok(vote)
}

fn load_draft(path: &Path) -> Result<Draft, CliError> {
    serde_json::from_slice(&read(path, MAX_BUNDLE_BYTES)?).map_err(error)
}

// A quorum can be checked before its start. Never report a future bundle
// as active, and never move the validation clock backwards past expiry.
fn verified_summary(bundle: &Bundle, scope: &Scope, daa: u64) -> Result<serde_json::Value, CliError> {
    let marker = bundle.verify(scope, daa.max(bundle.draft.valid_from_daa)).map_err(error)?;
    let mut report = summary(&bundle.draft, daa, true)?;
    report["quorumMarker"] = json!(marker);
    report["approvingSlots"] = json!(bundle.votes.iter().map(|v| v.slot).collect::<Vec<_>>());
    Ok(report)
}

fn extract(draft: &Draft, path: &Path) -> CliResult {
    let png = draft.image_png().map_err(error)?;
    super::persist_new(path, |file| io::Write::write_all(file, &png).map_err(error))
}

pub(crate) async fn run(ctx: &Ctx, action: Action) -> CliResult {
    let selection = match &action {
        Action::Prepare { selection, .. }
        | Action::Sign { selection, .. }
        | Action::Assemble { selection, .. }
        | Action::Inspect { selection, .. } => selection,
    };
    let node = wallet::connect(ctx).await?;
    let tip = selection.reviewed.resolve_at(&node).await?;
    let model = selection.model;
    let report = match action {
        Action::Prepare { name, symbol, description, image_png, revision, valid_from_daa, valid_until_daa_exclusive, out, .. } => {
            let image_png_hex = faster_hex::hex_string(&read(&image_png, MAX_PNG_BYTES)?);
            let (scope, daa) = selected_scope(&node, tip, model, None).await?;
            let draft = Draft { scope, revision, valid_from_daa, valid_until_daa_exclusive, name, symbol, description, image_png_hex };
            let report = summary(&draft, daa, false)?;
            write(&out, &draft)?;
            report
        }
        Action::Sign { draft, approved_message, slot, directory, out, .. } => {
            new_output(&out)?;
            let draft = load_draft(&draft)?;
            let (_, daa) = selected_scope(&node, tip, model, Some(&draft.scope)).await?;
            let mut report = summary(&draft, daa, false)?;
            let vote = sign(&node, tip, daa, &draft, approved_message, slot, &directory).await?;
            let _writer = node.writer()?;
            write(&out, &vote)?;
            report["slot"] = json!(slot);
            report
        }
        Action::Assemble { draft, vote, out, .. } => {
            let draft = load_draft(&draft)?;
            let (scope, daa) = selected_scope(&node, tip, model, Some(&draft.scope)).await?;
            if vote.len() > scope.keys_hex.len() {
                return Err(error("too many metadata votes"));
            }
            let mut votes = vote
                .iter()
                .map(|p| serde_json::from_slice::<Vote>(&read(p, VOTE_LIMIT)?).map_err(error))
                .collect::<Result<Vec<_>, CliError>>()?;
            votes.sort_by_key(|v| v.slot);
            let bundle = Bundle { draft, votes };
            let report = verified_summary(&bundle, &scope, daa)?;
            write(&out, &bundle)?;
            report
        }
        Action::Inspect { input, extract_png, .. } => {
            let bytes = read(&input, MAX_BUNDLE_BYTES)?;
            let (draft, report) = if let Ok(bundle) = Bundle::decode(&bytes) {
                let (scope, daa) = selected_scope(&node, tip, model, Some(&bundle.draft.scope)).await?;
                let report = verified_summary(&bundle, &scope, daa)?;
                (bundle.draft, report)
            } else {
                let draft: Draft = serde_json::from_slice(&bytes).map_err(error)?;
                let (_, daa) = selected_scope(&node, tip, model, Some(&draft.scope)).await?;
                let report = summary(&draft, daa, false)?;
                (draft, report)
            };
            if let Some(path) = extract_png {
                extract(&draft, &path)?;
            }
            report
        }
    };
    println!("{report}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use kaspa_consensus_core::palw_tb1::mad2_authority::roster_marker;

    fn hash(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }

    fn fixture() -> (Draft, Vec<ml_dsa_87::MLDSA87KeyPair>) {
        let keys: Vec<_> = (1..=4).map(|i| ml_dsa_87::generate_key_pair([i; 32])).collect();
        let network = hash(2);
        let roster = Hash64::from_bytes(roster_marker(network.as_bytes(), 1, 1, keys.iter().map(|k| k.verification_key.as_slice())));
        let scope = Scope {
            genesis: hash(1),
            network,
            model: hash(3),
            artifact_root: hash(4),
            registration_ref: None,
            decision_block: None,
            authority: hash(5),
            roster,
            policy: hash(6),
            policy_version: 1,
            generation: 1,
            service_until_exclusive: 900,
            anchor: hash(7),
            anchor_daa: 10,
            keys_hex: keys.iter().map(|k| faster_hex::hex_string(k.verification_key.as_slice())).collect(),
        };
        (
            Draft {
                scope,
                revision: 1,
                valid_from_daa: 20,
                valid_until_daa_exclusive: 100,
                name: "Example".into(),
                symbol: "EX".into(),
                description: String::new(),
                image_png_hex: concat!(
                    "89504e470d0a1a0a0000000d4948445200000001000000010804000000b51c0c02",
                    "0000000b4944415478da6364f80f00010501012718e3660000000049454e44ae426082"
                )
                .into(),
            },
            keys,
        )
    }

    #[test]
    fn draft_and_quorum_round_trip_with_exact_png_and_exclusive_end() {
        let (draft, keys) = fixture();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("draft.json");
        write(&path, &draft).unwrap();
        assert!(write(&path, &draft).is_err());
        let draft = load_draft(&path).unwrap();
        assert_eq!(summary(&draft, 20, false).unwrap()["active"], false);
        let image = dir.path().join("image.png");
        extract(&draft, &image).unwrap();
        assert_eq!(faster_hex::hex_string(&read(&image, MAX_PNG_BYTES).unwrap()), draft.image_png_hex);
        assert!(read(&image, 1).is_err());
        assert!(extract(&draft, &image).is_err());
        let approved = message(&draft, 15).unwrap();
        let votes = (0..3).map(|i| sign_vote(&draft, approved, i as u32, &keys[i], [42; 32]).unwrap()).collect();
        let mut bundle = Bundle { draft: draft.clone(), votes };
        assert_eq!(verified_summary(&bundle, &draft.scope, 19).unwrap()["active"], false);
        assert_eq!(verified_summary(&bundle, &draft.scope, 20).unwrap()["active"], true);
        assert!(verified_summary(&bundle, &draft.scope, 100).is_err());
        let file = dir.path().join(format!("{}.json", draft.scope.model));
        write(&file, &bundle).unwrap();
        let loaded = Bundle::decode(&read(&file, MAX_BUNDLE_BYTES).unwrap()).unwrap();
        assert_eq!(verified_summary(&loaded, &draft.scope, 99).unwrap()["quorumVerified"], true);
        assert!(check_vote(&draft, 1, &bundle.votes[0]).is_err());
        bundle.draft.name.push('x');
        assert!(verified_summary(&bundle, &draft.scope, 20).is_err());
        bundle.draft = draft.clone();
        bundle.votes[1] = bundle.votes[0].clone();
        assert!(verified_summary(&bundle, &draft.scope, 20).is_err());
        bundle.votes.remove(1);
        assert!(verified_summary(&bundle, &draft.scope, 20).is_err());
    }

    #[test]
    fn no_resign_on_reanchor_retiming_seat_change_or_lost_completion() {
        let (mut draft, keys) = fixture();
        let signer = roster(&draft.scope).unwrap()[0];
        let dir = tempfile::tempdir().unwrap();
        let approval = |draft: &Draft, slot| {
            Approval::new(dir.path(), draft.vote_key().unwrap(), &signer, slot, message(draft, 15).unwrap()).unwrap()
        };
        let first = approval(&draft, 0);
        assert!(first.saved().unwrap().is_none());
        let vote = first.record(|| sign_vote(&draft, message(&draft, 15)?, 0, &keys[0], [42; 32])).unwrap();
        let saved = first.saved().unwrap().unwrap();
        check_vote(&draft, 0, &saved).unwrap();
        assert_eq!(saved.signature_hex, vote.signature_hex);
        assert!(first.record(|| panic!("second call to signer")).is_err());
        assert!(approval(&draft, 1).saved().is_err());
        draft.scope.anchor = hash(9);
        assert!(approval(&draft, 0).saved().is_err());
        draft.scope.anchor = hash(7);
        draft.valid_from_daa += 1;
        assert!(approval(&draft, 0).saved().is_err());
        std::fs::remove_file(first.path.join("approve.completed.json")).unwrap();
        assert!(first.saved().is_err());
        std::fs::remove_file(first.path.join("approve.intent.json")).unwrap();
        assert!(first.saved().is_err());
        assert!(first.record(|| panic!("lost original")).is_err());
    }

    #[test]
    fn check_selected_binds_tip_clock_and_scope() {
        let (draft, _) = fixture();
        let scope = draft.scope;
        let tip = hash(12);
        let mut reply = kaspa_rpc_core::GetPalwFenceScheduleResponse {
            available: true,
            found: true,
            now_daa: 13,
            view_json: json!({"selectedTip":tip,"scope":scope}).to_string(),
        };
        check_selected(&reply, tip, 13, &scope).unwrap();
        assert!(check_selected(&reply, hash(13), 13, &scope).is_err());
        assert!(check_selected(&reply, tip, 14, &scope).is_err());
        let mut other = scope.clone();
        other.policy_version += 1;
        assert!(check_selected(&reply, tip, 13, &other).is_err());
        reply.found = false;
        assert!(check_selected(&reply, tip, 13, &scope).is_err());
    }

    #[test]
    fn sign_requires_review_pin_model_and_explicit_approval() {
        let id = hash(1).to_string();
        let mut args = vec![
            "misaka",
            "--output",
            "json",
            "mining",
            "model-metadata",
            "sign",
            "--draft",
            "draft.json",
            "--slot",
            "0",
            "--directory",
            "seat",
            "--out",
            "vote.json",
        ];
        for option in ["--model", "--pinned-block", "--approved-message"] {
            assert!(crate::Cli::try_parse_from(&args).is_err());
            args.extend([option, id.as_str()]);
        }
        assert!(matches!(
            crate::Cli::try_parse_from(&args).unwrap().command,
            crate::Command::Mining(crate::MiningCmd::ModelMetadata(Action::Sign { slot: 0, .. }))
        ));
    }
}
