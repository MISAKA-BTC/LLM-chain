//! Selected-parent Falcon management and calls. Key generation is offline.
//! No Falcon key is accepted for UTXO fees, administration or recovery.
mod account;
use super::{error, save, selected_carriage, spendable_fee_input};
use crate::{CliError, CliResult, keys, node::Ctx, wallet};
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
    /// Write a new binary secret with mode 0600. Prints only public bytes.
    Generate {
        #[arg(long)]
        out: String,
    },
    /// Read the authenticated parent and the pinned Falcon boundaries. Does not load a key.
    Status {
        #[arg(long)]
        owner: Option<Hash64>,
    },
    /// Fund a dual-authorized wallet auth assemble packet before Falcon enrollment.
    Account {
        #[arg(long)]
        owner: Hash64,
        #[arg(long, value_enum)]
        operation: account::Operation,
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
    },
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
        #[arg(long)]
        secret: PathBuf,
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
    Call {
        #[arg(long)]
        owner: Hash64,
        #[arg(long, required_unless_present = "quote_only", conflicts_with = "quote_only")]
        secret: Option<PathBuf>,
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
    destination: String,
    value: String,
    gas_limit: u64,
    max_fee: u128,
    priority_fee: u128,
    calldata: String,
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

fn open(path: &std::path::Path) -> Result<WalletKey, CliError> {
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(error)?;
    let m = f.metadata().map_err(error)?;
    if !m.is_file() || m.permissions().mode() & 0o777 != 0o600 || m.len() != SECRET_SIZE as u64 {
        return Err(error("expected a regular mode 0600 Falcon key file"));
    }
    let mut buf = Zeroizing::new(vec![0; SECRET_SIZE]);
    f.read_exact(&mut buf).map_err(error)?;
    WalletKey::open(buf).ok_or_else(|| error("invalid Falcon secret"))
}

impl Command {
    pub async fn run(self, ctx: &Ctx) -> CliResult {
        let requested = match &self {
            Self::Generate { out } => {
                let key =
                    WalletKey::generate().ok_or_else(|| error("Falcon key generation failed"))?;
                keys::write_key_file_0600(out, key.secret_for_storage())?;
                println!("{}", faster_hex::hex_string(key.public()));
                return Ok(());
            }
            Self::Status { owner } => *owner,
            Self::Account { owner, .. }
            | Self::Prepare { owner, .. }
            | Self::Register { owner, .. }
            | Self::Call { owner, .. } => Some(*owner),
        };
        let node = wallet::connect(ctx).await?;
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
        if matches!(&self, Self::Status { .. }) {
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
                "genesis":schedule.genesis, "paramsId":info.consensus_params_id, "scheduleId":info.consensus_schedule_id,
                "committedBy":pinned, "selectedParent":view.parent, "parentDaa":daa,
                "root":view.state_root, "committedRoot":view.committed_root,
                "activationDaa":launch.activation_daa, "registerFrom":schedule.register_from, "spendFrom":schedule.spend_from,
                "generation":schedule.generation, "suite":schedule.suite, "phase":phase,
                "recoveryGeneration":launch.recovery_generation, "recoverySeats":launch.recovery_roster.len(),
                "slhVerifyGas":launch.slh_verify_gas.get(),
                "registryAvailable":registry.is_some(), "owner":requested,
            });
            if let Some(registry) = registry {
                let network = Hash64::from_bytes(registry.header.policy.network_domain);
                result["networkDomain"] = json!(network);
                result["normalActive"] = json!(daa >= launch.activation_daa && registry.pq_normal_active(daa).map_err(error)?);
                if let Some(owner) = requested {
                    let address = internal_address(network, owner);
                    if head.daa_score >= launch.activation_daa {
                        let latest = account::selected(&node, pinned, head.daa_score, network, owner, &launch).await?;
                        result["selectedPostState"] = json!(latest);
                    }
                    let account = registry.evm_binding(owner, address, Some(schedule)).map_err(error)?;
                    result["address"] = json!(faster_hex::hex_string(&address));
                    result["account"] = json!(account.map(|(a, key)| json!({
                        "generation":a.generation, "keyCommitment":a.key_commitment, "dualRequired":a.require_both_for_spend,
                        "falcon":key.map(|b| json!({"generation":b.generation, "digest":b.key_digest})),
                    })));
                }
            }
            if node.client.get_sink().await.map_err(error)?.sink != pinned {
                return Err(error("selected header changed during Falcon status read"));
            }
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
        let review = account::Review { node:&node, view:&view, pinned, daa, launch, owner };
        if let Self::Account { operation,payload,funding,out,resume,submit,.. } = &self {
            if !node.params.is_paid_devnet() { return Err(error("account trial requires a paid devnet")); }
            let body = operation.payload(owner, payload)?;
            review.check_command(&body).await?;
            return review.fund(body, funding, out, *resume, *submit).await;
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
        let check = || async {
            if node.client.get_sink().await.map_err(error)?.sink != pinned {
                return Err(error("stale selected parent"));
            }
            Ok(())
        };
        match self {
            Self::Generate { .. } | Self::Status { .. } | Self::Account { .. } => unreachable!(),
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
                keys,
                approval,
                funding,
                out,
                submit,
                expires,
                ..
            } => {
                let keys = paid_hex64::read(&keys, KEY_PAIR_BYTES).map_err(error)?;
                let approval = paid_hex64::read(&approval, SIGNATURE_PAIR_BYTES).map_err(error)?;
                if expires < daa || out.try_exists().map_err(error)? {
                    return Err(error("expired registration or existing packet"));
                }
                check().await?;
                let reg = registration(expires);
                let payload = reg
                    .command(&open(&secret)?, &keys, &approval)
                    .ok_or_else(|| error("management approval or possession failed"))?;
                reg.verify(&payload, daa)
                    .ok_or_else(|| error("invalid registration"))?;
                check().await?;
                if node.params.is_paid_devnet() {
                    return review.fund(payload,&funding,&out,false,submit).await;
                }
                let input = spendable_fee_input(&node, &funding).await?;
                paid_hex64::check_fee_inputs(&view.state, std::slice::from_ref(&input)).map_err(error)?;
                check().await?;
                let tx = paid_hex64::fund(&Config::new(node.params.clone()), input, payload)
                    .map_err(error)?;
                save(
                    &out,
                    pinned,
                    &node.params,
                    &json!({"point":view.parent,"transactions":[tx]}),
                )?;
                let native = kaspa_consensus_core::tx::Transaction::try_from(tx.clone()).map_err(error)?;
                let id = native.id();
                if submit {
                    check().await?;
                    let actual = node.client.submit_transaction(tx, false).await
                        .map_err(|e|error(format!("registration {id}: {e}, reconcile saved packet before any retry")))?;
                    if actual != id {
                        return Err(error("registration response differs from the saved transaction"));
                    }
                }
                println!(
                    "{}",
                    json!({"selected":pinned,"packet":out,"submitted":submit,"transactionId":id})
                );
            }
            Self::Call {
                secret,
                quote_only,
                manifest,
                submit,
                ..
            } => {
                let m: Call = serde_json::from_slice(
                    &paid_hex64::read(&manifest, 3 * MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK)
                        .map_err(error)?,
                )
                .map_err(error)?;
                let data = decode(&m.calldata)?;
                let request = EvmRequest {
                    nonce: m.nonce,
                    destination: Some(
                        decode(&m.destination)?
                            .try_into()
                            .map_err(|_| error("invalid destination"))?,
                    ),
                    value: decode(&m.value)?
                        .try_into()
                        .map_err(|_| error("expected 32-byte value"))?,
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
                let quote = selected.check_call(pinned, network, &auth, &request, m.expires).map_err(error)?;
                let summary = || json!({
                    "nonce":m.nonce, "selected":pinned, "daa":daa, "owner":owner,
                    "wireBytes":quote.resources.wire_bytes, "intrinsicGas":quote.resources.intrinsic_gas,
                    "verifications":quote.resources.verifications, "gasFeeCap":quote.gas_fee_cap,
                    "maximumDebit":quote.maximum_debit, "unit":"wei"
                });
                if quote_only {
                    if submit || secret.is_some() {
                        return Err(error("quote-only cannot sign or submit"));
                    }
                    check().await?;
                    println!("{}", summary());
                    return Ok(());
                }
                let secret = secret.ok_or_else(|| error("missing Falcon key path"))?;
                if submit {
                    use crate::eth::{parse_hex_u128, rpc_call};
                    if node.params.is_paid_devnet() && !ctx.evm_rpc.strip_prefix("http://")
                        .is_some_and(|s| crate::node::paid_devnet_rpc_is_loopback(s.strip_suffix('/').unwrap_or(s))) {
                        return Err(error("isolated Falcon submission requires a numeric loopback EVM RPC"));
                    }
                    let sender = format!("0x{}", faster_hex::hex_string(&address));
                    if parse_hex_u128(&rpc_call(ctx, "eth_chainId", json!([]))?)?
                        != u128::from(EVM_CHAIN_ID)
                        || parse_hex_u128(&rpc_call(
                            ctx,
                            "eth_getTransactionCount",
                            json!([sender, "pending"]),
                        )?)? != u128::from(m.nonce)
                    {
                        return Err(error("wrong chain or stale nonce"));
                    }
                }
                check().await?;
                let raw = open(&secret)?
                    .sign_call(&auth, &request, m.expires, call_limit())
                    .ok_or_else(|| error("invalid Falcon key or call"))?;
                let wire = format!("0x{}", faster_hex::hex_string(&raw));
                if submit {
                    check().await?;
                    let id = crate::eth::rpc_call(ctx, "eth_sendRawTransaction", json!([wire]))?;
                    let mut result = summary();
                    result["transactionId"] = id;
                    println!("{result}");
                } else {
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
        assert!(parse(&["--secret", "test.key"]).is_ok());
        assert!(parse(&["--secret", "test.key", "--submit"]).is_ok());
    }
}
