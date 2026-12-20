//! Selected-parent Falcon management and calls. Key generation is offline.
//! No Falcon key is accepted for UTXO fees, administration or recovery.
use super::{error, save, selected_carriage, spendable_fee_input};
use crate::{CliError, CliResult, keys, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64,
    config::Config,
    evm::{EVM_CHAIN_ID, EvmExecutionPayload, MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK},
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
    /// Sign exactly the specified nonce. Only --submit also sends the bytes.
    Call {
        #[arg(long)]
        owner: Hash64,
        #[arg(long)]
        secret: PathBuf,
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
        let owner = match &self {
            Self::Generate { out } => {
                let key =
                    WalletKey::generate().ok_or_else(|| error("Falcon key generation failed"))?;
                keys::write_key_file_0600(out, key.secret_for_storage())?;
                println!("{}", faster_hex::hex_string(key.public()));
                return Ok(());
            }
            Self::Prepare { owner, .. }
            | Self::Register { owner, .. }
            | Self::Call { owner, .. } => *owner,
        };
        let node = wallet::connect(ctx).await?;
        let schedule = node
            .params
            .evm_pq_launch
            .and_then(|r| r.falcon)
            .ok_or_else(|| error("no Falcon profile installed"))?;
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
        let registry = view
            .state
            .kernel_route()
            .ok_or_else(|| error("missing selected registry"))?;
        let network = Hash64::from_bytes(registry.header.policy.network_domain);
        let address = internal_address(network, owner);
        let (account, prior) = registry
            .evm_binding(owner, address, Some(schedule))
            .map_err(error)?
            .ok_or_else(|| error("missing owner"))?;
        let daa = head.daa_score;
        if !registry.pq_normal_active(daa).map_err(error)?
            || account.require_both_for_spend
            || daa < schedule.register_from
        {
            return Err(error("account ineligible for Falcon at this boundary"));
        }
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
            Self::Generate { .. } => unreachable!(),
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
                let input = spendable_fee_input(&node, &funding).await?;
                paid_hex64::check_fee_inputs(&view.state, std::slice::from_ref(&input))
                    .map_err(error)?;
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
                let limit = MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK
                    - EvmExecutionPayload::default().payload_bytes().len()
                    - 4;
                if submit {
                    use crate::eth::{parse_hex_u128, rpc_call};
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
                    .sign_call(&auth, &request, m.expires, limit)
                    .ok_or_else(|| error("invalid Falcon key or call"))?;
                let wire = format!("0x{}", faster_hex::hex_string(&raw));
                if submit {
                    check().await?;
                    let id = crate::eth::rpc_call(ctx, "eth_sendRawTransaction", json!([wire]))?;
                    println!(
                        "{}",
                        json!({"transactionId":id,"nonce":m.nonce,"selected":pinned})
                    );
                } else {
                    println!("{wire}")
                }
            }
        }
        Ok(())
    }
}
