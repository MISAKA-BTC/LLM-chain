//! Account management remains dual-authorized. An ordinary, independently
//! approved native UTXO funds the carrier; it cannot authorize the command.
use super::super::SignedStage;
use super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS,
    palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    pq_accounts::{
        LaunchRules,
        wallet::{Authority, Freeze, NATIVE_VIEW, Snapshot, VIEW},
    },
    tx::Transaction,
};
use misaka_pq_auth::account::COMMAND_MAGIC;
use kaspa_pq_validator_core::palw_carrier::{CarrierFeeQuote, PreparedFeeCarrier};
use std::path::Path;

#[derive(Debug, clap::Args)]
pub struct Packet {
    #[arg(long)]
    pub(super) owner: Hash64,
    #[arg(long, value_enum)]
    operation: Operation,
    /// Hex output of wallet auth assemble, with an optional trailing newline.
    #[arg(long)]
    payload: PathBuf,
    #[arg(long)]
    funding: PathBuf,
    #[arg(long)]
    out: PathBuf,
    /// Re-verify and reuse the saved transaction without signing again.
    #[arg(long)]
    resume: bool,
    #[arg(long)]
    submit: bool,
}

impl Packet {
    pub(super) async fn execute(&self, review: &Review<'_>) -> CliResult {
        if !review.first_launch() || self.owner != review.owner {
            return Err(error("account carrier requires a matching owner and approved first-launch contract"));
        }
        let body = self.operation.payload(self.owner, &self.payload)?;
        let static_auth = kaspa_consensus_core::pq_accounts::auth_limits::authority_static(&body).map_err(error)?;
        let expected = review.check_command(&body).await?;
        if matches!(self.operation, Operation::Rotate) && !self.resume {
            // Keep the signed packet channel byte compatible. This is an
            // observation only and confers no spend or migration authority.
            let (snapshot, status) = review.owner_status().await?;
            eprintln!(
                "{}",
                json!({
                    "owner":self.owner,"selected":snapshot.selected,
                    "authorityOnlyEstimateV1":static_auth,"includesCarrierFunding":false,
                    "beforeKeyRotation":status["beforeKeyRotation"],
                    "nativeOwnerInventory":status["nativeOwnerInventory"]
                })
            );
            review.unchanged(&snapshot).await?;
        }
        review.fund(expected, None, body, &self.funding, &self.out, self.resume, self.submit).await
    }
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum Operation {
    Register,
    Rotate,
}

impl Operation {
    pub(super) fn payload(self, owner: Hash64, path: &Path) -> Result<Vec<u8>, CliError> {
        let size = 74
            + (KEY_PAIR_BYTES + SIGNATURE_PAIR_BYTES)
                * match self {
                    Self::Register => 1,
                    Self::Rotate => 2,
                };
        let source = paid_hex64::read(path, 2 * size + 2).map_err(error)?;
        let text = std::str::from_utf8(&source).map_err(error)?;
        let hex = text.strip_suffix("\r\n").or_else(|| text.strip_suffix('\n')).unwrap_or(text);
        if hex.len() != 2 * size {
            return Err(error("expected wallet auth assemble hex for this operation"));
        }
        let payload = decode(hex)?;
        if payload.len() != size
            || !payload.starts_with(COMMAND_MAGIC)
            || payload[8]
                != match self {
                    Self::Register => 0,
                    Self::Rotate => 1,
                }
            || &payload[9..73] != owner.as_byte_slice()
            || payload[73] > 1
        {
            return Err(error("wrong account command, owner or policy"));
        }
        Ok(payload)
    }
}

#[derive(Debug, clap::Args)]
pub struct Emergency {
    /// Subject of the account observation. The freeze itself applies to the profile.
    #[arg(long)]
    pub(super) owner: Hash64,
    /// Binary certificate for this exact authenticated parent.
    #[arg(long, required_unless_present_any = ["recovery", "backup_keys"], conflicts_with_all = ["recovery", "backup_keys"])]
    freeze: Option<PathBuf>,
    /// Recovery hex from wallet auth assemble.
    #[arg(long, conflicts_with = "backup_keys")]
    recovery: Option<PathBuf>,
    /// Local binary ML-DSA-87 + SLH public key pair (wallet auth prior.keys). No secrets.
    #[arg(long)]
    backup_keys: Option<PathBuf>,
}

// A freeze is an immutable insertion. On a branch where it is new the
// selected parent and clock must be the ones authorizing that insertion.
fn check_freeze_transition(prior: Option<Freeze>, current: Option<Freeze>, parent: Hash64, daa: u64) -> CliResult {
    match (prior, current) {
        (Some(old), Some(new)) if old == new => Ok(()),
        (None, Some(new)) if new.signed_parent == parent && new.boundary > daa => Ok(()),
        (None, None) => Ok(()),
        _ => Err(error("selected account lost, replaced or misdated a freeze decision")),
    }
}

// Projection of a verified LMCAUTH1 tag 2 candidate only. The frozen
// registry remains authoritative. There is no recovery window or fee grant
// in this command and it does not install a successor.
fn recovery_candidate(
    network: Hash64, owner: Hash64, old: Authority, freeze: Freeze, daa: u64, keys: &[u8],
) -> Result<serde_json::Value, CliError> {
    use misaka_pq_auth::account::AccountPolicy;
    if freeze.decision == Hash64::default() || freeze.boundary > daa {
        return Err(error("recovery candidate needs an effective committed freeze"));
    }
    let prior = AccountPolicy {
        owner, generation:old.generation, key_commitment:old.key_commitment, require_both_for_spend:old.dual_required,
    };
    let (next, _) = AccountPolicy::prepare(network, owner, Some(&prior), keys, old.dual_required)
        .ok_or_else(|| error("invalid recovery candidate generation or keys"))?;
    Ok(json!({"operation":"recover","priorGeneration":old.generation.to_string(),"preservesDualPolicy":true,
        "freezeDecision":freeze.decision, "freezeEffectiveDaa":freeze.boundary.to_string(),
        "candidateGeneration":next.generation.to_string(), "candidateKeyCommitment":next.key_commitment,
        "candidateDualRequired":next.require_both_for_spend,
        "verificationScope":"legacyAccountCommandOnly","independentOwnerRecoveryVerified":null}))
}

// The legacy public key pair is the one opened by LMCAUTH1 recovery.
// Matching it does not prove possession, an independent recovery window,
// a separate cancellation credential or permission to pay a recovery fee.
fn backup_review(
    owner: Hash64, committed: Option<Authority>, selected: Option<Authority>, keys: &[u8],
) -> Result<serde_json::Value, CliError> {
    if keys.len() != KEY_PAIR_BYTES || committed != selected {
        return Err(error("expected an exact public key pair and unchanged committed authority"));
    }
    let matches = committed.map(|row| {
        let policy = misaka_pq_auth::account::AccountPolicy {
            owner, generation:row.generation, key_commitment:row.key_commitment, require_both_for_spend:row.dual_required,
        };
        policy.matches_keys(keys)
    });
    Ok(json!({
        "operation":"backup","verificationScope":"legacyAccountPublicKeysOnly",
        "registered":committed.is_some(),"generation":committed.map(|a|a.generation.to_string()),
        "matchesCommittedKeySet":matches,"possessionVerified":null,"independentOwnerRecoveryVerified":null,
    }))
}

impl Emergency {
    pub(super) async fn inspect(&self, review: &Review<'_>) -> CliResult {
        if self.owner != review.owner || review.view.parent_daa < review.launch.activation_daa {
            return Err(error("wrong emergency owner or inactive parent"));
        }
        let registry = review.view.state.kernel_route().ok_or_else(|| error("missing emergency registry"))?;
        let (latest, authorization) = review.inspect().await?;
        if let Some(path) = &self.backup_keys {
            if self.freeze.is_some() || self.recovery.is_some() || review.window.epoch.is_none()
                || review.window.sample.virtual_generation().is_none()
            {
                return Err(error("backup review requires a pinned publication and no emergency packet"));
            }
            let mut source = std::fs::OpenOptions::new().read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).map_err(error)?;
            let metadata = source.metadata().map_err(error)?;
            if !metadata.is_file() || metadata.len() != KEY_PAIR_BYTES as u64 {
                return Err(error("expected a regular wallet auth public key pair file"));
            }
            let mut keys = Zeroizing::new(vec![0; KEY_PAIR_BYTES]);
            source.read_exact(&mut keys).map_err(error)?;
            if source.read(&mut [0u8]).map_err(error)? != 0 {
                return Err(error("public key pair file changed during review"));
            }
            let prior = Authority::read_for(registry, self.owner, review.launch.falcon).map_err(error)?;
            let backup = backup_review(self.owner, prior, latest.account, &keys)?;
            if selected(review.node, review.pinned, review.daa, latest.network, self.owner, &review.launch).await? != latest {
                return Err(error("selected owner changed during public backup review"));
            }
            review.stable().await?;
            println!("{}", json!({
                "backup":backup,"owner":self.owner,"selected":review.pinned,"authenticatedParent":review.view.parent,
                "stateRoot":review.view.state_root,"authorization":authorization,"detachedPacketVerified":null,
                "submitted":false,"recoveryActivation":null,"transportAuthorized":false,
            }));
            return Ok(());
        }
        let candidate = match (&self.freeze, &self.recovery) {
            (Some(path), None) => {
                let payload = paid_hex64::read(path, 16 + 64 * (1 + 29_792)).map_err(error)?;
                let observed = review.detail(&latest, review.pinned).await?;
                let prior = kaspa_consensus_core::pq_accounts::wallet::Freeze::read(registry, &review.launch).map_err(error)?;
                let installed = match observed {
                    Some(row) => {
                        check_freeze_transition(prior, row.freeze, review.view.parent, review.daa)?;
                        row.freeze
                    }
                    None => prior,
                };
                let (boundary, votes) = payload.strip_prefix(b"LMCFRZ01").and_then(|raw| raw.split_first_chunk::<8>())
                    .ok_or_else(|| error("expected a complete LMCFRZ01 freeze certificate"))?;
                let boundary = u64::from_be_bytes(*boundary);
                let signed_parent = installed.map_or(review.view.parent, |row| row.signed_parent);
                let context = misaka_pq_auth::freeze::FreezeContext {
                    network:latest.network, parent:signed_parent, generation:review.launch.recovery_generation,
                    recovery_keys:review.launch.recovery_roster,
                };
                let decision = context.message(boundary).ok_or_else(|| error("invalid recovery roster"))?;
                if let Some(record) = installed {
                    // Recheck a previously committed certificate in its own
                    // historical context. Its activation may already have passed.
                    let parent = review.node.client.get_block(signed_parent, false).await.map_err(error)?;
                    let header = kaspa_consensus_core::header::Header::try_from(&parent.header).map_err(error)?;
                    let chunks = votes.chunks_exact(1 + 29_792);
                    if !chunks.remainder().is_empty() || header.hash != signed_parent || parent.header.hash != signed_parent
                        || kaspa_consensus_core::hashing::header::hash(&header) != signed_parent
                        || !parent.verbose_data.is_some_and(|v| v.hash == signed_parent && v.is_chain_block)
                        || record.boundary != boundary || record.decision != decision
                        || !context.authorizes_mldsa_freeze(header.daa_score, boundary,
                            &chunks.map(|r| (r[0], &r[1..])).collect::<Vec<_>>())
                    {
                        return Err(error("freeze packet differs from the selected recovery decision"));
                    }
                } else {
                    registry.pq_freeze_certificate(&review.launch, signed_parent, review.daa, &payload).map_err(error)?;
                }
                json!({"operation":"freeze","scope":"ML-DSA-87","effectiveDaa":boundary.to_string(),
                    "signedParent":signed_parent,"decision":decision,"matchesSelectedDecision":installed.map(|_| true),
                    "packetInclusion":null})
            }
            (None, Some(path)) => {
                const SIZE: usize = 74 + 2 * KEY_PAIR_BYTES + 29_792 + SIGNATURE_PAIR_BYTES;
                let source = paid_hex64::read(path, 2 * SIZE + 2).map_err(error)?;
                let text = std::str::from_utf8(&source).map_err(error)?;
                let body = decode(text.strip_suffix("\r\n").or_else(|| text.strip_suffix('\n')).unwrap_or(text))?;
                if body.len() != SIZE || !body.starts_with(COMMAND_MAGIC) || body[8] != 2
                    || &body[9..73] != self.owner.as_byte_slice() || latest.normal_active
                    || latest.account != Authority::read_for(registry, self.owner, review.launch.falcon).map_err(error)?
                {
                    return Err(error("recovery requires matching frozen authority and detached recovery payload"));
                }
                registry.pq_account_command(review.daa, &body, |_| Ok(false)).map_err(error)?;
                let old = latest.account.ok_or_else(|| error("missing pre-enrolled recovery policy"))?;
                let freeze = Freeze::read(registry, &review.launch).map_err(error)?
                    .ok_or_else(|| error("missing committed freeze for this recovery candidate"))?;
                let start = 74 + KEY_PAIR_BYTES + 29_792;
                recovery_candidate(latest.network, self.owner, old, freeze, review.daa, &body[start..start+KEY_PAIR_BYTES])?
            }
            _ => return Err(error("supply exactly one freeze certificate or recovery payload")),
        };
        review.stable().await?;
        println!("{}", json!({
            "candidate":candidate,"owner":self.owner,"selected":review.pinned,"authenticatedParent":review.view.parent,
            "stateRoot":review.view.state_root,"authorization":authorization,"detachedPacketVerified":true,
            "submitted":false,"recoveryActivation":null,"transportAuthorized":false
        }));
        Ok(())
    }
}

pub(super) async fn selected(
    node: &wallet::NodeView,
    pinned: Hash64,
    daa: u64,
    network: Hash64,
    owner: Hash64,
    launch: &LaunchRules,
) -> Result<Snapshot, CliError> {
    let view = if launch.falcon.is_some() { VIEW } else { NATIVE_VIEW };
    let reply = node
        .client
        .get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest { view: view.into(), key: format!("{pinned}:{owner}") })
        .await
        .map_err(error)?;
    if !reply.available || !reply.found || reply.now_daa != daa {
        return Err(error("missing or stale selected account data"));
    }
    let snapshot = Snapshot::from_rpc(&reply.view_json).map_err(error)?;
    snapshot.check(pinned, daa, network, owner, launch).map_err(error)?;
    Ok(snapshot)
}

pub(super) struct Window {
    pub(super) session: kaspa_wrpc_client::client::ReadSession,
    pub(super) epoch: Option<u64>,
    pub(super) sample: kaspa_rpc_core::market_position::PositionPublication,
}

impl Window {
    pub(super) async fn start(node: &wallet::NodeView) -> Result<Self, CliError> {
        let session = node.client.read_session();
        let epoch = crate::palw_position::publication_epoch(node).await?;
        let tip = node.client.get_sink().await.map_err(error)?.sink;
        let sample = kaspa_rpc_core::market_position::PositionPublication::read(
            &node.client, node.params.net, node.params.genesis.hash, tip,
        ).await.map_err(error)?;
        if !sample.matches_params(&node.params) || sample.import_epoch() != epoch || !node.client.same_read_session(&session) {
            return Err(error("account publication differs from the selected profile"));
        }
        Ok(Self { session, epoch, sample })
    }

    pub(super) async fn check(&self, node: &wallet::NodeView, pinned: Hash64) -> CliResult {
        let server = node.client.get_server_info().await.map_err(error)?;
        let after = kaspa_rpc_core::market_position::PositionPublication::read(
            &node.client, node.params.net, node.params.genesis.hash, pinned,
        ).await.map_err(error)?;
        if self.sample != after || !server.is_synced || server.network_id != node.params.net
            || self.epoch != crate::palw_position::publication_epoch(node).await?
            || node.client.get_sink().await.map_err(error)?.sink != pinned
            || !node.client.same_read_session(&self.session)
        {
            return Err(error("account observer, selected header or import changed; reconcile the original packet"));
        }
        Ok(())
    }
}

pub(super) struct Review<'a> {
    pub window: &'a Window,
    pub node: &'a wallet::NodeView,
    pub view: &'a PalwStateCarriageVerifiedV1,
    pub pinned: Hash64,
    pub daa: u64,
    pub launch: LaunchRules,
    pub owner: Hash64,
}

// This compares two committed registry rows, not the selected tip's
// tentative post-state. A policy change alone does not identify its cause.
pub(super) fn historical_authority(
    owner: Hash64, block: Hash64, child: Hash64, prior: Option<Authority>, current: Option<Authority>,
) -> serde_json::Value {
    json!({
        "owner":owner,"block":block,"committedBy":child,
        "account":prior.map(|row| json!({
            "generation":row.generation.to_string(),"keyCommitment":row.key_commitment,"dualRequired":row.dual_required,
            "falconGeneration":row.falcon.map(|(generation, _)| generation.to_string()),
            "falconKeyDigest":row.falcon.map(|(_, digest)| digest),
        })),
        "matchesCurrentCommitted":prior == current,"recoveryAccepted":null,
    })
}

/// Use the installed launch, including the Genesis contract selected by
/// the public reader. A legacy migration or a network label alone cannot
/// authorize a fresh account packet or exempt a registered fee payer.
fn first_launch_matches(params: &kaspa_consensus_core::config::params::Params, launch: LaunchRules) -> bool {
    use kaspa_consensus_core::{
        config::genesis::PALW_T12_GENESIS,
        pq_accounts::wallet::Reader,
    };
    if params.genesis.hash == PALW_T12_GENESIS.hash || params.t12_pq_rules.is_some() {
        return false;
    }
    if launch.falcon.is_none() {
        // The isolated native reader shares this packet and has no EVM schedule.
        return params.is_paid_devnet() && Reader::Native.launch(params) == Some(launch);
    }
    // For a public launch the network selector below performs the
    // approved-card check. An isolated Falcon profile also needs its reader.
    if params.is_paid_devnet() {
        return reader_launch(params) == Some(launch);
    }
    params.evm_pq_launch == Some(launch)
}

impl Review<'_> {
    pub(super) fn first_launch(&self) -> bool {
        if !first_launch_matches(&self.node.params, self.launch) {
            return false;
        }
        let params = &self.node.params;
        params.is_paid_devnet() || (params.uses_genesis_contract() && reader_launch(params) == Some(self.launch))
    }

    /// The server's post-state is additional refusal evidence only. Verify
    /// authority independently against the header-authenticated parent.
    pub async fn current(&self, owner: Hash64) -> Result<Snapshot, CliError> {
        if self.window.sample.virtual_generation().is_none() {
            return Err(error("account publication generation unavailable; inspect status or receipt only"));
        }
        let registry = self.view.state.kernel_route().ok_or_else(|| error("missing account registry"))?;
        let network = Hash64::from_bytes(registry.header.policy.network_domain);
        if self.view.parent_daa < self.launch.activation_daa || !registry.pq_normal_active(self.daa).map_err(error)? {
            return Err(error("inactive or frozen ordinary funding"));
        }
        let snap = selected(self.node, self.pinned, self.daa, network, owner, &self.launch).await?;
        if !snap.normal_active || snap.account != Authority::read_for(registry, owner, self.launch.falcon).map_err(error)? {
            return Err(error("authority changed or frozen at the selected block; refresh after confirmation"));
        }
        Ok(snap)
    }

    async fn check_command(&self, payload: &[u8]) -> Result<Authority, CliError> {
        let snap = self.current(self.owner).await?;
        let registry = self.view.state.kernel_route().ok_or_else(|| error("missing account registry"))?;
        registry
            .pq_account_command(self.daa, payload, |address| {
                Ok(address == snap.address.as_bytes()
                    && snap.enrollment_vacant(&self.launch)
                    && !self.view.state.pq_position_or_settlement(snap.address))
            })
            .map_err(error)?;
        let prior = snap.account.map(|p| misaka_pq_auth::account::AccountPolicy {
            owner:self.owner, generation:p.generation, key_commitment:p.key_commitment, require_both_for_spend:p.dual_required,
        });
        let offset = 74 + if prior.is_some() { KEY_PAIR_BYTES + SIGNATURE_PAIR_BYTES } else { 0 };
        let keys = payload.get(offset..offset + KEY_PAIR_BYTES).ok_or_else(|| error("missing successor keys"))?;
        let (next, _) = misaka_pq_auth::account::AccountPolicy::prepare(
            snap.network, self.owner, prior.as_ref(), keys, payload[73] == 1,
        ).ok_or_else(|| error("invalid successor policy"))?;
        Ok(Authority { generation:next.generation, key_commitment:next.key_commitment,
            dual_required:next.require_both_for_spend, falcon:None })
    }

    pub(super) async fn stable(&self) -> CliResult {
        if self.window.sample.selected_daa().is_some_and(|daa| daa != self.daa) {
            return Err(error("account publication differs from selected header clock"));
        }
        self.window.check(self.node, self.pinned).await
    }

    pub(super) async fn unchanged(&self, expected: &Snapshot) -> CliResult {
        if &self.current(expected.owner).await? != expected {
            return Err(error("selected account changed during review"));
        }
        self.stable().await
    }

    pub(super) async fn detail(&self, snapshot: &Snapshot, block: Hash64) -> Result<Option<kaspa_rpc_core::pq_account::Detail>, CliError> {
        use kaspa_consensus_core::pq_accounts::wallet::Reader;
        let reader = if self.launch.falcon.is_some() { Reader::Falcon } else { Reader::Native };
        let result = kaspa_rpc_core::pq_account::observe(
            &self.node.client, reader, self.node.params.genesis.hash, snapshot, block,
        ).await.map_err(error)?;
        if let Some(row) = &result
            && (!row.matches_publication(self.window.epoch, self.window.sample.virtual_generation())
                || row.daa < self.launch.activation_daa || row.freeze.is_some_and(|f| {
                let context = misaka_pq_auth::freeze::FreezeContext {
                    network:snapshot.network, parent:f.signed_parent, generation:self.launch.recovery_generation,
                    recovery_keys:self.launch.recovery_roster,
                };
                f.roster_generation != self.launch.recovery_generation || f.boundary <= self.launch.activation_daa
                    || context.message(f.boundary) != Some(f.decision)
            }))
        {
            return Err(error("wrong activation or recovery decision for wallet profile"));
        }
        self.stable().await?;
        Ok(result)
    }

    // Historical account material can be matched to the PALW post-state
    // only once its committing child is selected. Never use the tip's
    // parent state as the result of a transaction at the tip itself.
    pub(super) async fn check_position_history(
        &self, detail: &kaspa_rpc_core::pq_account::Detail,
    ) -> Result<Option<Hash64>, CliError> {
        Ok(self.committed_history(detail).await?.map(|(child, _)| child))
    }

    pub(super) async fn committed_history(
        &self, detail: &kaspa_rpc_core::pq_account::Detail,
    ) -> Result<Option<(Hash64, Option<Authority>)>, CliError> {
        self.committed_history_with(detail, None).await
    }

    pub(super) async fn committed_history_with(
        &self, detail: &kaspa_rpc_core::pq_account::Detail, registration: Option<kaspa_rpc_core::pq_account::credentials::Credentials>,
    ) -> Result<Option<(Hash64, Option<Authority>)>, CliError> {
        if detail.block == self.pinned {
            return Ok(None);
        }
        let current = self.view.state.kernel_route().ok_or_else(|| error("missing current account registry"))?;
        let verify = |post: &PalwStateCarriageVerifiedV1| -> Result<Option<Authority>, CliError> {
            detail.check_position_carriage(post).map_err(error)?;
            if let Some(row) = registration {
                let schedule = self.launch.falcon.ok_or_else(|| error("missing Falcon schedule"))?;
                if misaka_palw_sdk::state_carriage_rpc::committed_falcon_credentials(post, self.owner, schedule).map_err(error)? != row {
                    return Err(error("historical Falcon registration differs from its committing child"));
                }
            }
            let registry = post.state.kernel_route().ok_or_else(|| error("missing historical account registry"))?;
            let network = Hash64::from_bytes(registry.header.policy.network_domain);
            if registry.header.policy.network_domain != current.header.policy.network_domain
                || detail.owner != self.owner || internal_address(network, detail.owner) != detail.address.as_bytes()
                || detail.freeze != Freeze::read(registry, &self.launch).map_err(error)?
                || detail.normal_active != registry.pq_normal_active(detail.daa).map_err(error)?
            {
                return Err(error("selected historical owner or freeze differs from its committing child"));
            }
            Authority::read_for(registry, detail.owner, self.launch.falcon).map_err(error)
        };
        let result = if self.view.parent == detail.block {
            (self.pinned, verify(self.view)?)
        } else {
            let page = self.node.client.get_virtual_chain_from_block(detail.block, false, Some(0)).await.map_err(error)?;
            let child = page.added_chain_block_hashes.first().copied()
                .filter(|_| page.removed_chain_block_hashes.is_empty())
                .ok_or_else(|| error("selected account history lacks its committing child"))?;
            let (post, _) = selected_carriage(self.node, child).await?;
            (child, verify(&post)?)
        };
        self.stable().await?;
        Ok(Some(result))
    }

    // Recovery authority and the migration inventory are distinct from
    // the selected ordinary account. Do not turn a missing row into a
    // successful recovery or an asset with zero value.
    pub(super) async fn inspect(&self) -> Result<(Snapshot, serde_json::Value), CliError> {
        let registry = self.view.state.kernel_route().ok_or_else(|| error("missing account registry"))?;
        let network = Hash64::from_bytes(registry.header.policy.network_domain);
        let latest = selected(self.node, self.pinned, self.daa, network, self.owner, &self.launch).await?;
        let address = latest.address.as_bytes();
        let prior = Authority::read_for(registry, self.owner, self.launch.falcon).map_err(error)?;
        let parent_active = self.view.parent_daa >= self.launch.activation_daa;
        let normal = registry.pq_normal_active(self.daa).map_err(error)?;
        let vacant = latest.enrollment_vacant(&self.launch) && !self.view.state.pq_position_or_settlement(latest.address);
        let eligible = parent_active && normal && latest.normal_active && latest.account == prior
            && self.window.sample.virtual_generation().is_some();
        let parent_freeze = kaspa_consensus_core::pq_accounts::wallet::Freeze::read(registry, &self.launch).map_err(error)?;
        let detail = self.detail(&latest, self.pinned).await?;
        if let Some(post) = detail.as_ref() {
            check_freeze_transition(parent_freeze, post.freeze, self.view.parent, self.daa)?;
        }
        let status = json!({
            "assetDetail":detail.as_ref().map(|row| row.display()),
            "importEpoch":self.window.epoch.map(|n|n.to_string()),
            "virtualGeneration":self.window.sample.virtual_generation().map(|n|n.to_string()),
            "committedFreeze":parent_freeze.map(|f| json!({"decision":f.decision,"effectiveDaa":f.boundary.to_string(),
                "signedParent":f.signed_parent,"rosterGeneration":f.roster_generation.to_string()})),
            "daa":self.daa.to_string(), "activationDaa":self.launch.activation_daa.to_string(),
            "committedAuthority":prior, "authorityUnchanged":latest.account == prior,
            "normalActive":latest.normal_active, "normalFrozen":!latest.normal_active, "committedRulesNormalAtHead":normal,
            "ordinaryReviewReady":eligible, "registrationVacant":vacant,
            "legacyAddressReserved":self.launch.legacy_reserved.binary_search(&address).is_ok(),
            "legacyMigrationReceipt":null, "recoveryReceipt":null,
            "legacyAmounts":{"usable":null,"requiresMigration":null,"nonMigratable":null},
            "recoveryWindow":null,"independentRecoveryFee":null,
            "independentRecovery":{"eligible":null,"submitted":null,"successorActive":null,
                "holdReason":"independentOwnerAndFeeStateUnavailable",
                "resumeCondition":"verifySelectedOwnerEnrollmentSuccessorAndRestrictedFee"},
            "recoveryRosterGeneration":self.launch.recovery_generation.to_string(),
            "recoverySeats":self.launch.recovery_roster.len(),
            "falcon":self.launch.falcon.map(|schedule| json!({
                "registrationWindowOpen":self.daa >= schedule.register_from,
                "spendingWindowOpen":self.daa >= schedule.spend_from,
                "bindingObserved":latest.account.is_some_and(|a|a.falcon.is_some()),
                "eligibleForCallReview":eligible && self.daa >= schedule.spend_from
                    && latest.account.is_some_and(|a|!a.dual_required && a.falcon.is_some()),
            })),
            "spendAuthorized":false
        });
        if selected(self.node, self.pinned, self.daa, network, self.owner, &self.launch).await? != latest {
            return Err(error("selected account changed during status read"));
        }
        self.stable().await?;
        Ok((latest, status))
    }

    async fn priced_fee(
        &self, funding: &Path, payload: Vec<u8>,
    ) -> Result<(paid_hex64::Funding, Hash64, PreparedFeeCarrier, CarrierFeeQuote, Hash64), CliError> {
        let input = spendable_fee_input(self.node, funding).await?;
        paid_hex64::check_fee_inputs(&self.view.state, std::slice::from_ref(&input)).map_err(error)?;
        let payer = p2pkh_mldsa87_payload(&input.output.script_public_key).ok_or_else(|| error("expected ML-DSA-87 fee input"))?;
        if self.first_launch() && self.current(payer).await?.account.is_some() {
            return Err(error(
                "registered fee payer requires a policy witness; choose a separately authorized unregistered fee output",
            ));
        }
        let config = Config::new(self.node.params.clone());
        let (prepared, quote) = input.prepare_holder_payment_with_quote(&config, payload).map_err(error)?;
        let masses = [quote.compute_mass, quote.transient_mass, quote.storage_mass];
        if masses.into_iter().any(|v| v > PALW_MIRRORED_STANDARD_TX_MASS || v > self.node.params.max_block_mass) {
            return Err(error("account command exceeds native relay or block mass"));
        }
        let binding = crate::paid_submission::signing_journal::digest(&(
            input.point, &input.output, input.accepting_daa, input.approved_fee_cap(), quote.fee_sompi,
        ))?;
        Ok((input, payer, prepared, quote, binding))
    }

    /// Check authority and price the fixed-width payload before the Falcon
    /// possession stage. Only the real verified registration may be funded.
    pub(super) async fn registration_fee(&self, funding: &Path, resume: bool) -> Result<Hash64, CliError> {
        let len = BIND.len() + 64 + 8 + std::mem::size_of::<Public>() + KEY_PAIR_BYTES + SIGNATURE_PAIR_BYTES
            + std::mem::size_of::<Signature>();
        let mut sizing = vec![0; len];
        sizing[..BIND.len()].copy_from_slice(BIND);
        let (input, _, _, _, binding) = self.priced_fee(funding, sizing).await?;
        if !resume {
            wallet::ordinary_locks::check(self.node, None, [input.point]).await?;
        }
        Ok(binding)
    }

    pub(super) async fn fund(
        &self, expected: Authority, possession: Option<(&outbox::Outbox, Hash64)>, payload: Vec<u8>,
        funding: &Path, out: &Path, resume: bool, submit: bool,
    ) -> CliResult {
        let exported = out.try_exists().map_err(error)?;
        if exported && !resume {
            return Err(error("packet already exists; review the original with --resume"));
        }
        let (input, payer, prepared, quote, fee) = self.priced_fee(funding, payload.clone()).await?;
        if possession.is_some() != payload.starts_with(BIND) || possession.is_some_and(|(_, original)| original != fee) {
            return Err(error("registration fee differs from the reviewed possession stage"));
        }
        if !resume && let Some((original, _)) = possession {
            original.check_funding(&payload)?;
        }
        let config = Config::new(self.node.params.clone());
        let authority = self.current(self.owner).await?;
        self.stable().await?;
        let generation = authority.account.map(|a| a.generation);
        let sequence = if payload.starts_with(BIND) {
            ("falcon-registration", generation, authority.account.and_then(|a| a.falcon.map(|b| b.0)))
        } else {
            ("account", generation, None)
        };
        let saved = if exported {
            let stage: SignedStage = serde_json::from_slice(&paid_hex64::read(out, 2 << 20).map_err(error)?).map_err(error)?;
            if stage.genesis != self.node.params.genesis.hash
                || (self.launch.falcon.is_none() && (stage.pinned_block != self.pinned || stage.source_parent != self.view.parent))
                || stage.transactions.len() != 1
                || stage.common_panel_close.is_some()
                || stage.expected_producer_peer.is_some()
                || stage.g14_approval.is_some()
                || stage.public_final.is_some()
                || stage.model_admission.is_some()
                || stage.fresh_commitment.is_some()
            {
                return Err(error("not a saved account carrier for this chain"));
            }
            let (original, _) = selected_carriage(self.node, stage.pinned_block).await?;
            if original.parent != stage.source_parent {
                return Err(error("saved account packet refers to a different parent"));
            }
            let tx = stage.transactions.into_iter().next().ok_or_else(|| error("missing saved transaction"))?;
            let native = Transaction::try_from(tx).map_err(error)?;
            prepared.verify_signed(&native).map_err(error)?;
            // Legacy packets have no one-time grant. Read them without creating
            // a new journal or inventing an unsent state.
            if !submit && !outbox::Outbox::recorded(self, sequence)? {
                self.unchanged(&authority).await?;
                println!("{}", json!({
                    "selected":self.pinned, "owner":self.owner, "packet":out, "resumed":true,
                    "submitted":false, "transactionId":native.id(), "feeSompi":quote.fee_sompi,
                    "computeMass":quote.compute_mass,"transientMass":quote.transient_mass,"storageMass":quote.storage_mass,
                    "originalSelected":stage.pinned_block,"originalParent":stage.source_parent,"submission":null,
                    "originalJournalMatched":null,"resendAuthorized":false
                }));
                return Ok(());
            }
            Some(((stage.pinned_block, stage.source_parent), borsh::to_vec(&native).map_err(error)?))
        } else {
            None
        };
        let point = input.point;
        let reviewed_cap = input.approved_fee_cap();
        let reviewed_daa = input.accepting_daa;
        if !resume {
            wallet::ordinary_locks::check(self.node, None, [point]).await?;
        }
        let terms = (authority.account, faster_hex::hex_string(&payload), payer, point, &input.output,
            input.accepting_daa, input.approved_fee_cap(), quote.fee_sompi);
        let carrier = outbox::CarrierReview::new(authority.account, &input)?;
        let ledger = outbox::Outbox::open(
            self, outbox::Kind::Carrier(expected), sequence, terms, None, resume, None, Some(carrier),
        ).await?;
        eprintln!("account operation {}", ledger.slot());
        ledger.reserve_input(point, resume)?;
        ledger.check_input(self, point).await?;
        self.unchanged(&authority).await?;
        ledger.verify_slot()?;
        if let Some((original, _)) = possession {
            if !resume {
                original.claim_funding(&payload, ledger.slot())?;
            }
            original.verify_funding_link(&ledger)?;
        }
        let raw = ledger.retain(|| {
            let tx = paid_hex64::fund(&config, input, payload).map_err(error)?;
            let native = Transaction::try_from(tx).map_err(error)?;
            prepared.verify_signed(&native).map_err(error)?;
            borsh::to_vec(&native).map_err(error)
        })?;
        let native: Transaction = borsh::from_slice(&raw).map_err(error)?;
        prepared.verify_signed(&native).map_err(error)?;
        if borsh::to_vec(&native).map_err(error)? != raw || !native.id_is_current()
            || saved.is_some_and(|(pin, bytes)| pin != ledger.original() || bytes != raw)
        {
            return Err(error("saved packet differs from original account signature"));
        }
        let id = native.id();
        let tx = kaspa_rpc_core::RpcTransaction::from(&native);
        let binding = ledger.grant(&raw)?;
        let (pin, parent) = ledger.original();
        if !exported {
            save(out, pin, &self.node.params, &json!({"point":parent,"transactions":[tx]}))?;
        }
        if submit {
            let refreshed = spendable_fee_input(self.node, funding).await?;
            if refreshed.point != point || refreshed.approved_fee_cap() != reviewed_cap
                || refreshed.accepting_daa != reviewed_daa
                || (self.first_launch() && self.current(payer).await?.account.is_some())
            {
                return Err(error("funding input changed before account dispatch"));
            }
            refreshed.prepare_holder_payment(&config, native.payload.clone()).map_err(error)?
                .verify_signed(&native).map_err(error)?;
            ledger.check_input(self, point).await?;
            self.unchanged(&authority).await?;
            ledger.dispatch(binding, self)?;
            let actual = self.node.client.submit_transaction(tx, false).await
                .map_err(|_| error(format!("delivery of account carrier {id} unknown; reconcile operation {}", ledger.slot())))?;
            if actual != id {
                return Err(error("response differs from saved account transaction; delivery unknown"));
            }
            self.stable().await?;
            ledger.acknowledge(binding)?;
        } else {
            self.unchanged(&authority).await?;
        }
        println!("{}", json!({
            "selected":self.pinned,"parent":self.view.parent,"owner":self.owner,"originalSelected":pin,"originalParent":parent,
            "packet":out,"submitted":submit,"resumed":resume,"originalJournalMatched":true,"transactionId":id,"feeSompi":quote.fee_sompi,
            "computeMass":quote.compute_mass,"transientMass":quote.transient_mass,"storageMass":quote.storage_mass,
            "operation":ledger.slot(),"submission":ledger.delivery(binding)?
        }));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_account_requires_the_installed_launch_and_excludes_a_relabelled_migration() {
        use kaspa_consensus_core::{
            config::params::{DEVNET_PARAMS, MAINNET_PARAMS, palw_t12_shipped_params},
            pq_accounts::FalconSchedule,
        };
        let mut legacy = palw_t12_shipped_params();
        let mut launch = LaunchRules {
            falcon: Some(FalconSchedule {
                genesis: legacy.genesis.hash, generation: 1, suite: 42, register_from: 5, spend_from: 10,
            }),
            activation_daa: 4,
            slh_verify_gas: std::num::NonZeroU64::new(500_000).unwrap(),
            contracts: &[], legacy_reserved: &[],
            recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
            recovery_generation: 0,
        };
        legacy.net = MAINNET_PARAMS.net;
        legacy.t12_pq_rules = None;
        legacy.evm_pq_launch = Some(launch);
        assert!(!first_launch_matches(&legacy, launch));
        let mut other = DEVNET_PARAMS;
        launch.falcon.as_mut().unwrap().genesis = other.genesis.hash;
        assert!(!first_launch_matches(&other, launch));
        other.evm_pq_launch = Some(launch);
        assert_ne!(reader_launch(&other), Some(launch));
        other.t12_pq_rules = Some(Hash64::from_u64_word(7));
        assert!(!first_launch_matches(&other, launch));
        launch.falcon = None;
        assert!(!first_launch_matches(&other, launch));
    }

    #[test]
    fn public_backup_is_generation_bound_and_never_a_recovery_grant() {
        let h = Hash64::from_u64_word;
        let prior = misaka_pq_auth::account::AccountPolicy {
            owner:h(1), generation:8, key_commitment:h(3), require_both_for_spend:true,
        };
        let keys = vec![12; KEY_PAIR_BYTES];
        let (next, _) = misaka_pq_auth::account::AccountPolicy::prepare(h(2), h(1), Some(&prior), &keys, true).unwrap();
        let row = Authority { generation:next.generation, key_commitment:next.key_commitment, dual_required:true, falcon:None };
        let inspect = |selected, keys: &[u8]| backup_review(h(1), Some(row), selected, keys);
        let matching = inspect(Some(row), &keys).unwrap();
        assert_eq!(matching["matchesCommittedKeySet"], true);
        assert_eq!(matching["generation"], "9");
        assert!(matching["independentOwnerRecoveryVerified"].is_null());
        assert!(matching["possessionVerified"].is_null());
        let mut wrong_slh = keys.clone();
        wrong_slh[KEY_PAIR_BYTES - 1] ^= 1;
        assert_eq!(inspect(Some(row), &wrong_slh).unwrap()["matchesCommittedKeySet"], false);
        assert!(inspect(Some(row), &keys[1..]).is_err());
        assert!(inspect(Some(Authority { generation:10, ..row }), &keys).is_err());
        assert!(inspect(None, &keys).is_err());
        let absent = backup_review(h(1), None, None, &keys).unwrap();
        assert_eq!(absent["registered"], false);
        assert!(absent["matchesCommittedKeySet"].is_null());
    }

    #[test]
    fn committed_history_compares_the_entire_authority_without_claiming_recovery() {
        let h = Hash64::from_u64_word;
        let old = Authority { generation:9_007_199_254_740_993, key_commitment:h(5), dual_required:false, falcon:Some((7, h(6))) };
        let inspect = |current| historical_authority(h(1), h(2), h(3), Some(old), current);
        let unchanged = inspect(Some(old));
        assert_eq!(unchanged["matchesCurrentCommitted"], true);
        assert_eq!(unchanged["block"], json!(h(2)));
        assert_eq!(unchanged["committedBy"], json!(h(3)));
        assert_eq!(unchanged["account"]["generation"], "9007199254740993");
        assert_eq!(unchanged["account"]["falconGeneration"], "7");
        assert_eq!(unchanged["account"]["falconKeyDigest"], json!(h(6)));
        for current in [
            None, Some(Authority { generation:old.generation + 1, ..old }),
            Some(Authority { key_commitment:h(7), ..old }), Some(Authority { dual_required:true, ..old }),
            Some(Authority { falcon:Some((7, h(8))), ..old }), Some(Authority { falcon:None, ..old }),
        ] {
            let comparison = inspect(current);
            assert_eq!(comparison["matchesCurrentCommitted"], false);
            assert!(comparison["recoveryAccepted"].is_null());
        }
        let vacant = historical_authority(h(1), h(2), h(3), None, Some(old));
        assert!(vacant["account"].is_null());
        assert_eq!(vacant["matchesCurrentCommitted"], false);
    }

    #[test]
    fn detached_recovery_candidate_keeps_the_frozen_policy_and_never_implies_activation() {
        let h = Hash64::from_u64_word;
        let freeze = Freeze { signed_parent:h(1), decision:h(2), roster_generation:3, boundary:9_007_199_254_740_993 };
        let current = Authority { generation:u64::MAX-1, key_commitment:h(5), dual_required:true, falcon:None };
        let keys = vec![19;KEY_PAIR_BYTES];
        let inspect = |a,daa,k:&[u8]| recovery_candidate(h(6), h(7), a, freeze, daa, k);
        assert!(inspect(current,freeze.boundary-1,&keys).is_err());
        assert!(inspect(current,freeze.boundary,&keys[1..]).is_err());
        assert!(inspect(Authority { generation:u64::MAX, ..current },freeze.boundary,&keys).is_err());
        let doc = inspect(current,freeze.boundary,&keys).unwrap();
        assert_eq!(doc["freezeDecision"],json!(freeze.decision));
        assert_eq!(doc["freezeEffectiveDaa"],"9007199254740993");
        assert_eq!(doc["candidateGeneration"],u64::MAX.to_string());
        assert_eq!(doc["candidateDualRequired"],true);
        assert!(doc["independentOwnerRecoveryVerified"].is_null());
        let other = inspect(current,freeze.boundary,&vec![20;KEY_PAIR_BYTES]).unwrap();
        assert_ne!(doc["candidateKeyCommitment"],other["candidateKeyCommitment"]);
    }

    #[test]
    fn new_freeze_requires_its_signed_parent_and_future_boundary_but_committed_freeze_survives() {
        let h = Hash64::from_u64_word;
        let freeze = Freeze { signed_parent:h(1), decision:h(2), roster_generation:3, boundary:9_007_199_254_740_993 };
        let signed = Some(freeze);
        assert!(check_freeze_transition(None,signed,h(1),freeze.boundary - 1).is_ok());
        assert!(check_freeze_transition(None,signed,h(3),freeze.boundary - 1).is_err());
        assert!(check_freeze_transition(None,signed,h(1),freeze.boundary).is_err());
        assert!(check_freeze_transition(signed,signed,h(3),freeze.boundary).is_ok());
        assert!(check_freeze_transition(signed,None,h(3),freeze.boundary).is_err());
        assert!(check_freeze_transition(signed,Some(Freeze { decision:h(4), ..freeze }),h(3),freeze.boundary).is_err());
    }
}
