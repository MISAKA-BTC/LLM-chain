//! Selected-parent Falcon management and calls. Key generation is offline.
//! No Falcon key is accepted for UTXO fees, administration or recovery.
mod account;
mod custody;
mod migration;
mod limits;
mod owner_inventory;
mod outbox;
pub(super) use outbox::{account_fee_holds, account_slots};
pub(crate) use outbox::observe_carrier_delivery;
#[cfg(feature = "paid-devnet")]
pub(crate) mod native;
use super::{error, save, selected_carriage, spendable_fee_input};
use crate::{CliError, CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64,
    config::Config,
    evm::{EVM_CHAIN_ID, MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK},
    pq_accounts::wallet::{call_limit, reader_launch},
    pq_accounts::internal_address,
};
use kaspa_rpc_core::api::rpc::RpcApi;
use misaka_cli::paid_hex64;
use misaka_pq_auth::{
    account::{KEY_PAIR_BYTES, SIGNATURE_PAIR_BYTES},
    evm::{EvmRequest, SpendContext, falcon512::*},
};
use serde_json::json;
use std::{
    io::Read,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::PathBuf,
};
use zeroize::Zeroizing;

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// Offline. Write a new 0600 Falcon key and print only the public hex.
    Generate {
        #[arg(long)]
        out: PathBuf,
        /// Seal with KWE1 in a private 0700 directory. Pipe a separate Falcon
        /// password on stdin (raw bytes including any newline). Default is raw 0600.
        #[arg(long)]
        encrypted: bool,
    },
    /// Offline. Reopen the key and print only its public hex. Pipe the exact
    /// password bytes on stdin for KWE1. Does not establish registration.
    Inspect {
        #[arg(long)]
        secret: PathBuf,
        /// Require the independently retained public hex to match.
        #[arg(long)]
        public: Option<String>,
    },
    /// Offline. Copy a raw or KWE1 key to a fresh KWE1 file in another
    /// private 0700 directory. Pipe the Falcon password on stdin, including any newline.
    Backup {
        #[arg(long)]
        secret: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        public: Option<String>,
    },
    /// Offline. Restore a KWE1 backup into a separate 0700 directory using
    /// the same piped password. Requires independently retained public hex.
    Restore {
        #[arg(long)]
        secret: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        public: String,
    },
    /// Read the authenticated parent and the pinned Falcon boundaries. Does not load a key.
    Status {
        #[arg(long)]
        owner: Option<Hash64>,
        /// Read selected POSITION, freeze and committed account history for one block.
        #[arg(long, requires = "owner")]
        at: Option<Hash64>,
    },
    /// Review a detached emergency packet or local public backup against the authenticated parent. Never sends.
    ReviewEmergency(account::Emergency),
    /// Find retained operation IDs offline, without a key or RPC call.
    Operations {
        #[arg(long)]
        owner: Hash64,
        /// Last operation on the preceding page, in ascending hexadecimal order.
        #[arg(long)]
        after: Option<Hash64>,
    },
    /// Inspect the original invocation without a signing key or submission authority.
    Receipt(outbox::Receipt),
    /// Fund a dual-authorized wallet auth assemble packet before Falcon enrollment.
    Account(account::Packet),
    /// Produce the digest for the existing two management signers.
    Prepare {
        #[arg(long)]
        owner: Hash64,
        #[arg(long)]
        public: String,
        #[arg(long)]
        expires: u64,
    },
    /// Verify both management signatures and create a funded lifecycle packet.
    Register {
        #[arg(long)]
        owner: Hash64,
        #[arg(long, required_unless_present_any = ["resume", "continue_funding"], conflicts_with_all = ["resume", "continue_funding"])]
        secret: Option<PathBuf>,
        /// Require KWE1. Both modes recognize KWE1 and read its Falcon password
        /// from a pipe on stdin (raw bytes including any newline).
        #[arg(long, requires = "secret")]
        encrypted: bool,
        /// Reopen the saved registration and fee packet without new signatures.
        #[arg(long)]
        resume: bool,
        /// Use a completed possession proof to sign the first fee carrier
        /// only. Requires its unused continuation and fresh shared holds.
        #[arg(long, conflicts_with = "resume")]
        continue_funding: bool,
        #[arg(long)]
        expires: u64,
        #[arg(long)]
        keys: PathBuf,
        #[arg(long)]
        approval: PathBuf,
        #[arg(long)]
        funding: PathBuf,
        #[arg(long)]
        out: PathBuf,
        /// Save the exact funded packet before sending it once.
        #[arg(long)]
        submit: bool,
    },
    /// Quote or sign exactly the specified nonce. Only --submit sends the bytes.
    ///
    /// Solidity ABI encoding is supported for permitted calls. Signing,
    /// authentication and submission require a PQ wallet or SDK. An unchanged
    /// Ethereum wallet cannot authorize these calls. Use the registered
    /// Falcon-padded-512 key only after the selected spending boundary.
    /// High-protection accounts retain both required signatures and cannot use this lane.
    Call {
        #[arg(long)]
        owner: Hash64,
        #[arg(long, required_unless_present_any = ["quote_only", "resume"], conflicts_with_all = ["quote_only", "resume"])]
        secret: Option<PathBuf>,
        /// Require KWE1. Both modes recognize KWE1 and read its Falcon password
        /// from a pipe on stdin (raw bytes including any newline).
        #[arg(long, requires = "secret")]
        encrypted: bool,
        /// Reopen the same signed call. Submission still requires an unused grant.
        #[arg(long, conflicts_with = "quote_only")]
        resume: bool,
        /// Check the selected account and report maximum debit in wei without loading a key.
        #[arg(long, conflicts_with = "submit")]
        quote_only: bool,
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long)]
        submit: bool,
    },
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Call {
    nonce: u64,
    expires: u64,
    destination: Option<String>,
    value: String,
    gas_limit: u64,
    max_fee: u128,
    priority_fee: u128,
    calldata: Option<String>,
    legacy_position: Option<migration::Claim>,
    recipient_owner: Option<Hash64>,
    #[serde(default, deserialize_with = "limits::explicit")]
    auth_limits_v1: Option<limits::Limits>,
}

fn decode(s: &str) -> Result<Vec<u8>, CliError> {
    let s = s.strip_prefix("0x").unwrap_or(s);
    if s.len() % 2 != 0 {
        return Err(error("odd hex length"));
    }
    let mut v = vec![0; s.len() / 2];
    if !v.is_empty() {
        faster_hex::hex_decode(s.as_bytes(), &mut v).map_err(error)?
    }
    Ok(v)
}

fn quantity(value: &serde_json::Value) -> Result<u64, CliError> {
    let number = value.as_str().and_then(|s| s.strip_prefix("0x"))
        .filter(|digits| !digits.is_empty() && (digits.len() == 1 || !digits.starts_with('0'))
            && digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| error("missing or invalid EVM quantity"))?;
    u64::from_str_radix(number, 16).map_err(error)
}

// Eth RPC exposes a 32-byte prefix. This correspondence can veto a
// transfer, but cannot replace the native header and authority checks.
fn same_evm_parent(parent: Hash64, row: &serde_json::Value) -> Result<u64, CliError> {
    let id = format!("0x{}", faster_hex::hex_string(&parent.as_bytes()[..32]));
    if !row["hash"].as_str().is_some_and(|h| h.eq_ignore_ascii_case(&id)) {
        return Err(error("EVM destination differs from the reviewed native parent"));
    }
    quantity(&row["number"])
}

impl Command {
    pub async fn run(self, ctx: &Ctx) -> CliResult {
        let requested = match &self {
            Self::Generate { out, encrypted } => return custody::generate(out, *encrypted),
            Self::Inspect { secret, public } => return custody::inspect(secret, public.as_deref()),
            Self::Backup { secret, out, public } => return custody::copy(secret, out, public.as_deref(), false),
            Self::Restore { secret, out, public } => return custody::copy(secret, out, Some(public.as_str()), true),
            Self::Operations { owner, after } => return outbox::list_operations(ctx, *owner, *after),
            Self::Status { owner, .. } => *owner,
            Self::Receipt(receipt) => Some(receipt.owner),
            Self::ReviewEmergency(packet) => Some(packet.owner),
            Self::Account(account::Packet { owner, .. })
            | Self::Prepare { owner, .. }
            | Self::Register { owner, .. }
            | Self::Call { owner, .. } => Some(*owner),
        };
        let node = wallet::connect(ctx).await?;
        let window = account::Window::start(&node).await?;
        let launch = reader_launch(&node.params).ok_or_else(|| error("missing approved Falcon wallet profile"))?;
        let schedule = launch.falcon.ok_or_else(|| error("no Falcon profile installed"))?;
        let info = node.client.get_palw_node_status().await.map_err(error)?;
        if info.genesis_hash != schedule.genesis.to_string()
            || info.consensus_params_id != node.params.consensus_params_id().to_string()
            || info.consensus_schedule_id != node.params.consensus_schedule_id().to_string()
            || !node
                .client
                .get_server_info()
                .await
                .map_err(error)?
                .is_synced
        {
            return Err(error(
                "node not synchronized on the expected Falcon profile",
            ));
        }
        let pinned = node.client.get_sink().await.map_err(error)?.sink;
        let (view, head) = selected_carriage(&node, pinned).await?;
        if let Self::Status { at, .. } = &self {
            if at.is_some() && (head.daa_score < launch.activation_daa || view.state.kernel_route().is_none()) {
                return Err(error("selected PQ asset history is not available before activation"));
            }
            // The committing header authenticates the parent, not its own post-state.
            let daa = view.parent_daa;
            let registry = view.state.kernel_route();
            if daa >= launch.activation_daa && registry.is_none() {
                return Err(error("missing selected registry after PQ activation"));
            }
            let phase = if daa < launch.activation_daa { "before-pq" }
                else if daa < schedule.register_from { "before-registration" }
                else if daa < schedule.spend_from { "registration" }
                else { "spending" };
            let mut result = json!({
                "compatibility": {
                    "abi":"Solidity ABI for permitted calls only",
                    "authorization":"PQ wallet or SDK required for authentication, signing and submission",
                    "unmodifiedEthereumWalletSupported":false,
                    "ordinaryEvmAfterCutover":"Falcon-padded-512",
                    "highProtection":"ML-DSA-87 and SLH-DSA-SHAKE-256s",
                    "nativeUtxo":"ML-DSA-87, plus SLH-DSA-SHAKE-256s when policy requires both"
                },
                "genesis":schedule.genesis, "paramsId":info.consensus_params_id, "scheduleId":info.consensus_schedule_id,
                "committedBy":pinned, "selectedParent":view.parent, "parentDaa":daa,
                "root":view.state_root, "committedRoot":view.committed_root,
                "activationDaa":launch.activation_daa, "registerFrom":schedule.register_from, "spendFrom":schedule.spend_from,
                "generation":schedule.generation, "suite":schedule.suite, "phase":phase,
                "recoveryGeneration":launch.recovery_generation, "recoverySeats":launch.recovery_roster.len(),
                "slhVerifyGas":launch.slh_verify_gas.get(),
                "registryAvailable":registry.is_some(), "owner":requested,"selectedPostState":null,"authorization":null,
            });
            if let Some(registry) = registry {
                let network = Hash64::from_bytes(registry.header.policy.network_domain);
                result["networkDomain"] = json!(network);
                result["normalActive"] = json!(daa >= launch.activation_daa && registry.pq_normal_active(daa).map_err(error)?);
                if let Some(owner) = requested {
                    let address = internal_address(network, owner);
                    if head.daa_score >= launch.activation_daa {
                        let review = account::Review { window:&window, node:&node, view:&view, pinned, daa:head.daa_score, launch, owner };
                        let (latest, authorization) = review.registration_status().await?;
                        if let Some(block) = at {
                            let row = review.detail(&latest, *block).await?
                                .ok_or_else(|| error("selected PQ asset history unavailable"))?;
                            let detail = row.display();
                            let current = &authorization["assetDetail"];
                            if current.is_null() || current["importEpoch"] != detail["importEpoch"]
                                || current["virtualGeneration"] != detail["virtualGeneration"]
                            {
                                return Err(error("selected account publication changed during historical review"));
                            }
                            let registration = kaspa_rpc_core::pq_account::credentials::observe(&node.client, &latest, &row, schedule)
                                .await.map_err(error)?;
                            let history = review.committed_history_with(&row, registration.map(|r| r.credentials)).await?;
                            result["historicalRegistration"] = json!(registration.map(|r| r.display(schedule)).transpose().map_err(error)?);
                            if *block == pinned && result["historicalRegistration"] != authorization["selectedRegistration"] {
                                return Err(error("tip registration changed during historical review"));
                            }
                            result["historicalPositionCommittedBy"] = json!(history.map(|(child, _)| child));
                            result["historicalAuthority"] = match history {
                                Some((child, historical)) => {
                                    let current = kaspa_consensus_core::pq_accounts::wallet::Authority::read_for(
                                        registry, owner, Some(schedule),
                                    ).map_err(error)?;
                                    account::historical_authority(owner, *block, child, historical, current)
                                }
                                None => json!(null),
                            };
                            result["historicalAssetDetail"] = detail;
                        }
                        result["selectedPostState"] = json!(latest);
                        result["authorization"] = authorization;
                    }
                    let account = registry.evm_binding(owner, address, Some(schedule)).map_err(error)?;
                    result["address"] = json!(faster_hex::hex_string(&address));
                    result["account"] = json!(account.map(|(a, key)| json!({
                        "generation":a.generation, "keyCommitment":a.key_commitment, "dualRequired":a.require_both_for_spend,
                        "falcon":key.map(|b| json!({"generation":b.generation, "digest":b.key_digest})),
                    })));
                }
            }
            window.check(&node, pinned).await?;
            println!("{result}");
            return Ok(());
        }
        let owner = requested.ok_or_else(|| error("missing owner"))?;
        let registry = view
            .state
            .kernel_route()
            .ok_or_else(|| error("missing selected registry"))?;
        let network = Hash64::from_bytes(registry.header.policy.network_domain);
        let address = internal_address(network, owner);
        let daa = head.daa_score;
        let review = account::Review { window:&window, node:&node, view:&view, pinned, daa, launch, owner };
        if let Self::ReviewEmergency(packet) = &self {
            return packet.inspect(&review).await;
        }
        if let Self::Receipt(receipt) = &self {
            return receipt.observe(&review, ctx).await;
        }
        if let Self::Account(packet) = &self {
            return packet.execute(&review).await;
        }
        let (account, prior) = registry
            .evm_binding(owner, address, Some(schedule))
            .map_err(error)?
            .ok_or_else(|| error("missing owner"))?;
        if !registry.pq_normal_active(daa).map_err(error)?
            || account.require_both_for_spend
            || daa < schedule.register_from
        {
            return Err(error("account ineligible for Falcon at this boundary"));
        }
        let selected = review.current(owner).await?;
        let registration = |expires| Registration {
            schedule,
            network,
            chain_id: EVM_CHAIN_ID,
            account,
            address,
            prior,
            expires,
        };
        let check = || review.unchanged(&selected);
        match self {
            Self::Generate { .. } | Self::Inspect { .. } | Self::Backup { .. } | Self::Restore { .. }
            | Self::Operations { .. } | Self::Status { .. } | Self::Account(_) | Self::Receipt(_) | Self::ReviewEmergency(_) => unreachable!(),
            Self::Prepare {
                public, expires, ..
            } => {
                let pk: Public = decode(&public)?
                    .try_into()
                    .map_err(|_| error("invalid Falcon public key size"))?;
                if expires < daa {
                    return Err(error("expired key registration"));
                }
                let digest = registration(expires)
                    .management_digest(&pk)
                    .ok_or_else(|| error("invalid Falcon successor"))?;
                check().await?;
                println!(
                    "{}",
                    json!({"accountGeneration":account.generation,"address":faster_hex::hex_string(&address),
                    "owner":owner,"digest":digest,"context":std::str::from_utf8(MANAGE).map_err(error)?,"selected":pinned})
                );
            }
            Self::Register {
                secret,
                encrypted,
                resume,
                continue_funding,
                keys,
                approval,
                funding,
                out,
                submit,
                expires,
                ..
            } => {
                let source = secret.as_deref()
                    .map(|path| custody::Source::open(path, encrypted, &[&keys, &approval, &funding, &out]))
                    .transpose()?;
                let keys = paid_hex64::read(&keys, KEY_PAIR_BYTES).map_err(error)?;
                let approval = paid_hex64::read(&approval, SIGNATURE_PAIR_BYTES).map_err(error)?;
                if expires < daa || (!resume && out.try_exists().map_err(error)?) {
                    return Err(error("expired registration or existing packet"));
                }
                let reg = registration(expires);
                let key = source.map(custody::Source::unlock).transpose()?;
                if let Some(key) = &key {
                    let message = reg.management_digest(key.public()).ok_or_else(|| error("invalid Falcon successor"))?;
                    if !account.matches_keys(&keys) || !misaka_pq_auth::verify(
                        misaka_pq_auth::SignaturePolicy::Both, &keys, &approval, message.as_byte_slice(), MANAGE,
                    ) {
                        return Err(error("invalid management approval"));
                    }
                }
                let fee = review.registration_fee(&funding, resume).await?;
                check().await?;
                let sequence = ("falcon-possession", account.generation, prior.map(|b| b.generation));
                let opening = if continue_funding { outbox::Opening::ContinueFunding } else { outbox::Opening::from(resume) };
                let ledger = outbox::Outbox::open(
                    &review, outbox::Kind::Possession, sequence, (&keys, &approval, expires, selected.account, fee),
                    None, opening, None, None,
                ).await?;
                eprintln!("Falcon possession operation {}", ledger.slot());
                ledger.verify_slot()?;
                let _writer = if resume { None } else { Some(node.writer()?) };
                let payload = ledger.retain(|| {
                    reg.command(key.as_ref().ok_or_else(|| error("missing Falcon key"))?, &keys, &approval)
                        .ok_or_else(|| error("management approval or possession failed"))
                })?;
                drop(_writer);
                let binding = reg.verify(&payload, daa).ok_or_else(|| error("invalid registration"))?;
                let mut expected = selected.account.ok_or_else(|| error("missing binding owner"))?;
                expected.falcon = Some((binding.generation, binding.key_digest));
                check().await?;
                return review.fund(expected, Some((&ledger, fee)), payload, &funding, &out, resume, submit).await;
            }
            Self::Call {
                secret,
                encrypted,
                resume,
                quote_only,
                manifest,
                submit,
                ..
            } => {
                let source = secret.as_deref().map(|path| custody::Source::open(path, encrypted, &[&manifest])).transpose()?;
                let m: Call = serde_json::from_slice(
                    &paid_hex64::read(&manifest, 3 * MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK)
                        .map_err(error)?,
                )
                .map_err(error)?;
                let (destination, data, value) = m.target(network)?;
                let recipient = if let Some(receiver) = m.recipient_owner {
                    let row = review.current(receiver).await?;
                    if row.address.as_bytes() != destination || row.account.is_none()
                        || launch.legacy_reserved.binary_search(&destination).is_ok()
                        || launch.contracts.iter().any(|pin| pin.address == destination)
                        || kaspa_consensus_core::pq_accounts::protocol_address(destination)
                    {
                        return Err(error("recipient is not a confirmed ordinary PQ account"));
                    }
                    Some(row)
                } else { None };
                let claim = migration::Claim::direct(destination, &data, value)?;
                let migration = match claim {
                    Some(claim) => Some(claim.review(&review, &selected).await?),
                    None => None,
                };
                let recheck = || async {
                    if let Some(receiver) = &recipient {
                        review.unchanged(receiver).await?;
                    }
                    if let Some(claim) = &claim
                        && Some(claim.review(&review, &selected).await?) != migration
                    {
                        return Err(error("legacy POSITION changed during claim review"));
                    }
                    check().await
                };
                let request = EvmRequest {
                    nonce: m.nonce,
                    destination: Some(destination),
                    value,
                    gas_limit: m.gas_limit,
                    max_fee: m.max_fee,
                    priority_fee: m.priority_fee,
                    data: &data,
                };
                let auth = SpendContext {
                    genesis: schedule.genesis,
                    chain_id: EVM_CHAIN_ID,
                    daa,
                    sender: address,
                    policy: account,
                    normal_active: true,
                    falcon: Some(schedule),
                    falcon_key: prior,
                };
                if daa < schedule.spend_from || prior.is_none() || m.expires < daa {
                    return Err(error("inactive or expired Falcon call"));
                }
                let budget = m.auth_limits_v1.map(limits::Limits::budget).transpose()?;
                let from = kaspa_consensus_core::pq_accounts::auth_limits::scheduled(&node.params).map_err(error)?;
                let quote = match budget {
                    Some(b) if from.is_some_and(|at| daa >= at) =>
                        selected.check_metered_call(pinned, network, &auth, &request, m.expires, b),
                    Some(_) => Err("no active reviewed authorization limits"),
                    None if from.is_some_and(|at| daa >= at) && m.gas_limit >= kaspa_consensus_core::evm::F003_VERIFY_GAS =>
                        Err("no bounded legacy internal verification allowance"),
                    None => selected.check_call(pinned, network, &auth, &request, m.expires),
                }.map_err(error)?;
                let summary = || {
                    let mut details = json!({
                        "nonce":m.nonce, "selected":pinned, "daa":daa, "owner":owner,
                        "nonceDecimal":m.nonce.to_string(), "expiresDaa":m.expires.to_string(),
                        "legacyPosition":migration.map(|row|row.display(pinned)), "destination":faster_hex::hex_string(&destination),
                        "recipientOwner":m.recipient_owner, "valueWeiHex":faster_hex::hex_string(&value),
                        "recipientGeneration":recipient.as_ref().and_then(|r|r.account).map(|a|a.generation.to_string()),
                        "accountGeneration":account.generation.to_string(),"falconGeneration":prior.map(|b| b.generation.to_string()),
                        "wireBytes":quote.resources.wire_bytes, "intrinsicGas":quote.resources.intrinsic_gas,
                        "verifications":quote.resources.verifications, "gasFeeCap":quote.gas_fee_cap,
                        "authorityOnlyEstimateV1":kaspa_consensus_core::pq_accounts::auth_limits::Scheme::Falcon512.cost(),
                        "includesInternalCalls":budget.is_some(),
                        "maximumDebit":quote.maximum_debit, "unit":"wei"
                    });
                    if let Some(limits) = m.auth_limits_v1 {
                        details["authLimitsV1"] = json!(limits);
                    }
                    details
                };
                if quote_only {
                    if submit || secret.is_some() {
                        return Err(error("quote-only cannot sign or submit"));
                    }
                    recheck().await?;
                    println!("{}", summary());
                    return Ok(());
                }
                let key = source.map(custody::Source::unlock).transpose()?;
                if key.as_ref().is_some_and(|k| prior.is_none_or(|b| b.key_digest != key_digest(k.public()))) {
                    return Err(error("Falcon key differs from selected authority"));
                }
                let check_remote = || -> CliResult {
                    if !submit { return Ok(()); }
                    use crate::eth::rpc_call;
                    if node.params.is_paid_devnet() && !ctx.evm_rpc.strip_prefix("http://")
                        .is_some_and(|s| crate::node::paid_devnet_rpc_is_loopback(s.strip_suffix('/').unwrap_or(s))) {
                        return Err(error("isolated Falcon submission requires a numeric loopback EVM RPC"));
                    }
                    let sender = format!("0x{}", faster_hex::hex_string(&address));
                    let anchor = format!("0x{}", faster_hex::hex_string(&view.parent.as_bytes()[..32]));
                    let row = rpc_call(ctx, "eth_getBlockByHash", json!([anchor, false]))?;
                    let height = same_evm_parent(view.parent, &row)?;
                    let current = rpc_call(ctx, "eth_getBlockByNumber", json!([format!("0x{height:x}"), false]))?;
                    if same_evm_parent(view.parent, &current)? != height
                        || quantity(&rpc_call(ctx, "eth_chainId", json!([]))?)? != EVM_CHAIN_ID
                        || quantity(&rpc_call(
                            ctx,
                            "eth_getTransactionCount",
                            json!([sender, "pending"]),
                        )?)? != m.nonce
                    {
                        return Err(error("wrong chain or stale nonce"));
                    }
                    Ok(())
                };
                check_remote()?;
                recheck().await?;
                let terms = (selected.account, m.nonce, m.expires, request.destination, request.value, m.gas_limit,
                    m.max_fee.to_string(), m.priority_fee.to_string(), faster_hex::hex_string(&data), submit);
                let terms = limits::bind(terms, m.auth_limits_v1);
                let endpoint = submit.then_some(ctx.evm_rpc.as_str());
                let sequence = ("evm-call", m.nonce);
                let call_review = Some(outbox::CallReview {
                    authority: selected.account.ok_or_else(|| error("missing reviewed Falcon authority"))?,
                    recipient: recipient.as_ref().and_then(|row| row.account.map(|a| (row.owner, a))),
                    expires: m.expires,
                    position: migration,
                });
                let ledger = if let Some(row) = &recipient {
                    outbox::Outbox::open(
                        &review, outbox::Kind::Call, sequence, (terms, row.owner, row.account), endpoint, resume, call_review, None,
                    ).await?
                } else {
                    // Preserve the exact review digest for pre-existing raw calls.
                    outbox::Outbox::open(&review, outbox::Kind::Call, sequence, terms, endpoint, resume, call_review, None).await?
                };
                eprintln!("account operation {}", ledger.slot());
                recheck().await?;
                ledger.verify_slot()?;
                let _writer = if resume { None } else { Some(node.writer()?) };
                let raw = ledger.retain(|| {
                    let key = key.as_ref().ok_or_else(|| error("missing Falcon key path"))?;
                    match budget {
                        Some(b) => key.sign_metered_call(&auth, &request, m.expires, call_limit(), b),
                        None => key.sign_call(&auth, &request, m.expires, call_limit()),
                    }.ok_or_else(|| error("invalid Falcon key or call"))
                })?;
                drop(_writer);
                if limits::Limits::retained(&raw)? != m.auth_limits_v1 {
                    return Err(error("saved Falcon limits differ from the reviewed manifest"));
                }
                let restored = misaka_pq_auth::evm::authorize(&raw, &auth, call_limit())
                    .ok_or_else(|| error("saved Falcon call does not match the selected authority"))?;
                if !migration::matches_expiry(&raw, m.expires) || restored.nonce != request.nonce || restored.destination != request.destination || restored.value != request.value
                    || restored.data != request.data || restored.gas_limit != request.gas_limit
                    || restored.max_fee != request.max_fee || restored.priority_fee != request.priority_fee
                {
                    return Err(error("saved Falcon call differs from the reviewed manifest"));
                }
                let wire = format!("0x{}", faster_hex::hex_string(&raw));
                if submit {
                    let binding = ledger.grant(&raw)?;
                    ledger.check_call_history(&review, &raw, binding).await?;
                    check_remote()?;
                    recheck().await?;
                    let writer = node.writer()?;
                    ledger.dispatch(binding, &review)?;
                    let id = crate::eth::rpc_call(ctx, "eth_sendRawTransaction", json!([wire]))
                        .map_err(|_| error(format!("delivery of {} unknown; inspect operation {}", outbox::evm_id(&raw), ledger.slot())))?;
                    drop(writer);
                    outbox::verify_reply(&raw, &id)?;
                    review.stable().await?;
                    ledger.acknowledge(binding)?;
                    let mut result = summary();
                    result["transactionId"] = id;
                    result["operation"] = json!(ledger.slot());
                    result["submission"] = json!("rpc-acknowledged");
                    println!("{result}");
                } else {
                    recheck().await?;
                    ledger.verify_slot()?;
                    let _writer = node.writer()?;
                    println!("{wire}")
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Command;
    use clap::Parser;

    #[derive(Parser)]
    struct Wallet {
        #[command(subcommand)]
        command: Command,
    }

    #[test]
    fn falcon_custody_is_offline_and_has_no_password_argument_or_submit_flag() {
        let parse = |args: &[&str]| Wallet::try_parse_from(std::iter::once("falcon").chain(args.iter().copied()));
        assert!(matches!(parse(&["generate", "--out", "raw"]).unwrap().command, Command::Generate { encrypted: false, .. }));
        assert!(matches!(
            parse(&["generate", "--out", "sealed", "--encrypted"]).unwrap().command,
            Command::Generate { encrypted: true, .. }
        ));
        assert!(parse(&["inspect", "--secret", "key"]).is_ok());
        assert!(parse(&["inspect", "--secret", "key", "--password", "no"]).is_err());
        assert!(parse(&["backup", "--secret", "key", "--out", "copy"]).is_ok());
        assert!(parse(&["restore", "--secret", "key", "--out", "copy"]).is_err());
        let restore = ["restore", "--secret", "key", "--out", "copy", "--public", "hex"];
        assert!(parse(&restore).is_ok());
        assert!(parse(&["restore", "--secret", "key", "--out", "copy", "--public", "hex", "--submit"]).is_err());
    }

    #[test]
    fn falcon_help_separates_abi_compatibility_from_account_authorization() {
        let help = Wallet::try_parse_from(["falcon", "call", "--help"]).err().unwrap();
        assert_eq!(help.kind(), clap::error::ErrorKind::DisplayHelp);
        let text = help.to_string().split_whitespace().collect::<Vec<_>>().join(" ");
        for required in ["Solidity ABI", "PQ wallet or SDK", "Ethereum wallet cannot", "Falcon-padded-512", "both required signatures"]
        {
            assert!(text.contains(required));
        }
    }

    #[test]
    fn evm_destination_must_include_the_reviewed_parent_and_exact_height() {
        let parent = super::Hash64::from_bytes([1; 64]);
        let mut row = serde_json::json!({"hash":format!("0x{}", "01".repeat(32)), "number":"0x20000000000001"});
        assert_eq!(super::same_evm_parent(parent, &row).unwrap(), 9_007_199_254_740_993);
        assert!(super::same_evm_parent(super::Hash64::from_bytes([2; 64]), &row).is_err());
        for malformed in ["0x", "", "0x00", "0x10000000000000000"] {
            row["number"] = serde_json::json!(malformed);
            assert!(super::same_evm_parent(parent, &row).is_err());
        }
    }

    #[test]
    fn receipt_and_emergency_inputs_cannot_authorize_dispatch() {
        let owner = "01".repeat(64);
        let parse = |cmd: &str, args: &[&str]| {
            let base = ["falcon", cmd, "--owner", owner.as_str()];
            Wallet::try_parse_from(base.into_iter().chain(args.iter().copied()))
        };
        assert!(parse("operations", &[]).is_ok());
        assert!(parse("operations", &["--after", &owner]).is_ok());
        assert!(Wallet::try_parse_from(["falcon", "operations"]).is_err());
        for flag in ["--remember", "--submit", "--resume", "--continue-funding"] {
            assert!(parse("operations", &[flag]).is_err());
        }
        assert!(parse("operations", &["--secret", "key"]).is_err());
        assert!(parse("status", &["--at", &owner]).is_ok());
        assert!(Wallet::try_parse_from(["falcon", "status", "--at", &owner]).is_err());
        assert!(parse("receipt", &["--operation", &owner, "--remember"]).is_ok());
        assert!(parse("receipt", &["--operation", &owner, "--submit"]).is_err());
        assert!(parse("review-emergency", &[]).is_err());
        assert!(parse("review-emergency", &["--freeze", "a", "--recovery", "b"]).is_err());
        assert!(parse("review-emergency", &["--freeze", "a"]).is_ok());
        assert!(parse("review-emergency", &["--recovery", "b"]).is_ok());
        assert!(parse("review-emergency", &["--recovery", "b", "--submit"]).is_err());
        assert!(parse("review-emergency", &["--backup-keys", "prior.keys"]).is_ok());
        for other in ["--freeze", "--recovery", "--secret"] {
            assert!(parse("review-emergency", &["--backup-keys", "prior.keys", other, "b"]).is_err());
        }
        assert!(parse("review-emergency", &["--backup-keys", "prior.keys", "--submit"]).is_err());
    }

    #[test]
    fn falcon_continue_funding_is_explicit_and_never_loads_the_possession_key() {
        let owner = "01".repeat(64);
        let parse = |args: &[&str]| {
            let base = ["falcon", "register", "--owner", &owner, "--expires", "30", "--keys", "keys",
                "--approval", "approval", "--funding", "fee", "--out", "carrier"];
            Wallet::try_parse_from(base.into_iter().chain(args.iter().copied()))
        };
        assert!(parse(&[]).is_err());
        assert!(parse(&["--secret", "key"]).is_ok());
        assert!(parse(&["--secret", "key", "--encrypted"]).is_ok());
        assert!(parse(&["--continue-funding", "--encrypted"]).is_err());
        assert!(parse(&["--resume", "--encrypted"]).is_err());
        assert!(parse(&["--resume"]).is_ok());
        assert!(parse(&["--continue-funding", "--resume"]).is_err());
        assert!(parse(&["--continue-funding", "--secret", "key"]).is_err());
        let parsed = parse(&["--continue-funding"]).unwrap();
        assert!(matches!(parsed.command, Command::Register {
            secret:None, resume:false, continue_funding:true, submit:false, ..
        }));
    }

    #[test]
    fn falcon_quote_never_takes_a_secret_or_submits() {
        let owner = "01".repeat(64);
        let parse = |args: &[&str]| {
            let base = ["falcon", "call", "--owner", owner.as_str(), "--manifest", "input.json"];
            Wallet::try_parse_from(base.into_iter().chain(args.iter().copied()))
        };
        let quote = parse(&["--quote-only"]).unwrap();
        assert!(matches!(quote.command, Command::Call { quote_only: true, submit: false, secret: None, .. }));
        assert!(parse(&[]).is_err());
        assert!(parse(&["--quote-only", "--secret", "test.key"]).is_err());
        assert!(parse(&["--quote-only", "--submit"]).is_err());
        assert!(parse(&["--resume"]).is_ok());
        assert!(parse(&["--resume", "--submit"]).is_ok());
        assert!(parse(&["--resume", "--secret", "test.key"]).is_err());
        assert!(parse(&["--resume", "--quote-only"]).is_err());
        assert!(parse(&["--secret", "test.key"]).is_ok());
        assert!(parse(&["--secret", "test.key", "--encrypted"]).is_ok());
        assert!(parse(&["--resume", "--encrypted"]).is_err());
        assert!(parse(&["--quote-only", "--encrypted"]).is_err());
        assert!(parse(&["--secret", "test.key", "--submit"]).is_ok());
    }
}
