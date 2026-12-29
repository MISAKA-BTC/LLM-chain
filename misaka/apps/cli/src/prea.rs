//! PREA PQ smart-account signer (`prea` feature).
//!
//! Produces the ML-DSA-87 root authorization for MisakaPqSmartAccount.
//!
//!   misaka prea sign-root    --key-file <ml-dsa-seed> --account 0x… --version 1
//!         --nonce 0 --valid-after 0 --valid-until <n> --max-relayer-fee 0
//!         --to 0x… --value <wei> --calldata 0x…
//!
//! `sign-root` signs an `executeRoot` op with the ML-DSA-87 Operational Root key and
//! emits the F003 v0x02 precompile input + the ready-to-submit `executeRoot(...)`
//! calldata. Load the secret only from a file or stdin.

use std::str::FromStr;
use std::time::Duration;

use alloy_primitives::{Address, Bytes, U256};
use alloy_sol_types::{SolCall, sol};
use kaspa_consensus_core::config::params::Params;
use kaspa_consensus_core::evm::{
    EVM_CHAIN_ID, F003_MAX_PREA_PREIMAGE_BYTES, F003_PREA_OP_MLDSA87_CONTEXT, F003_PREA_ROOT_MLDSA87_CONTEXT, F003_VERSION_PREA_ROOT,
};
use kaspa_consensus_core::network::NetworkId;
use kaspa_hashes::{blake2b_512_address_payload, blake2b_512_keyed};
use kaspa_rpc_core::api::rpc::RpcApi;
use kaspa_wrpc_client::{
    KaspaRpcClient, WrpcEncoding,
    client::{ConnectOptions, ConnectStrategy},
};
use serde_json::json;

use crate::keys::KeySource;
use crate::node::Ctx;
use crate::{CliError, CliResult, OutputFormat, exit};

/// Audit H-3: the F003 `MLDSA87_VERIFY` precompile is activation-fenced
/// (`evm_f003_mldsa_verify_activation_daa_score`, `u64::MAX` ⇒ inert on every
/// network today). While F003 is inactive the precompile is NOT registered, so a
/// `0x…F003` call behaves as an empty account — every PREA PQ-smart-account ROOT
/// (ML-DSA-87) authorization this signer produces is INOPERABLE: the account's
/// `executeRoot` would revert because the signature can never verify. Refuse the
/// op up front (clear error) rather than emitting an authorization that cannot be
/// submitted, so the operator does not burn a root nonce / relayer fee against a
/// fence. `virtual_daa` is the connected node's consensus virtual DAA score.
pub fn ensure_f003_active(network: NetworkId, virtual_daa: u64) -> CliResult {
    let activation = Params::from(network).evm_f003_mldsa_verify_activation_daa_score;
    check_f003_schedule(network, virtual_daa, activation)
}

fn check_f003_schedule(network: NetworkId, virtual_daa: u64, activation: u64) -> CliResult {
    if activation == u64::MAX || virtual_daa < activation {
        let when = if activation == u64::MAX {
            "F003 is fence-inert on this network (no activation DAA score is scheduled)".to_string()
        } else {
            format!("F003 activates at DAA score {activation}; the node is at {virtual_daa}")
        };
        return Err(CliError::new(
            exit::UNSAFE_REFUSED,
            format!(
                "refusing PREA root op: the ML-DSA-87 F003 precompile is NOT active on '{network}' — \
                 {when}. An executeRoot authorization produced now CANNOT be verified on-chain (the \
                 precompile is unregistered, so the account would revert). Retry once F003 is active."
            ),
        ));
    }
    Ok(())
}

/// Connect to the node's wRPC, confirm it matches `--network`, and refuse the PREA
/// root op unless F003 is active at the node's current virtual DAA score (audit
/// H-3). Mirrors `wallet::connect`'s endpoint resolution + network-match guard.
pub async fn gate_root_op(ctx: &Ctx) -> CliResult {
    let net = NetworkId::from_str(&ctx.network)
        .map_err(|e| CliError::new(exit::GENERIC, format!("bad --network '{}': {e}", ctx.network)))?;
    let hostport = ctx.rpc.clone().unwrap_or_else(|| format!("127.0.0.1:{}", net.network_type().default_borsh_rpc_port()));
    let url = misaka_endpoints::wrpc_url(&hostport);
    let client = KaspaRpcClient::new(WrpcEncoding::Borsh, Some(&url), None, None, None)
        .map_err(|e| CliError::new(exit::CONNECTION, format!("build wRPC client: {e}")))?;
    let options = ConnectOptions {
        block_async_connect: true,
        connect_timeout: Some(Duration::from_secs(ctx.timeout_secs.clamp(2, 15))),
        strategy: ConnectStrategy::Fallback,
        ..Default::default()
    };
    client
        .connect(Some(options))
        .await
        .map_err(|e| CliError::new(exit::CONNECTION, format!("connect {url}: {e} (node up with --rpclisten-borsh?)")))?;
    let server = client.get_server_info().await.map_err(|e| CliError::new(exit::CONNECTION, format!("getServerInfo: {e}")))?;
    let _ = client.disconnect().await;
    if server.network_id.to_string() != ctx.network {
        return Err(CliError::new(
            exit::NETWORK_MISMATCH,
            format!("node is '{}' but --network is '{}'", server.network_id, ctx.network),
        ));
    }
    ensure_f003_active(server.network_id, server.virtual_daa_score)
}

sol! {
    function executeRoot(
        address target,
        uint256 value,
        bytes callData,
        uint64 validAfterBlock,
        uint64 validUntilBlock,
        uint64 nonce,
        bytes publicKey,
        bytes signature,
        uint256 maxRelayerFee
    ) external returns (bytes);
}

/// Signed root operation fields.
pub struct OpFields {
    pub account: Address,
    pub version: u64,
    pub target: Address,
    pub value: U256,
    pub call_data: Vec<u8>,
    pub max_relayer_fee: U256,
}

/// `executeRoot`'s canonical preimage — the exact `abi.encodePacked(...)` the contract
/// builds in `_opPreimage`. Tight packing (no field padding): domain ‖ chainId(32) ‖
/// account(20) ‖ version(8) ‖ nonce(8) ‖ validAfter(8) ‖ validUntil(8) ‖
/// maxRelayerFee(32) ‖ target(20) ‖ value(32) ‖ callData.
fn root_preimage(f: &OpFields, valid_after: u64, valid_until: u64, nonce: u64) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(b"MISAKA_PQ_EXECUTE_ROOT_V1");
    p.extend_from_slice(&U256::from(EVM_CHAIN_ID).to_be_bytes::<32>());
    p.extend_from_slice(f.account.as_slice());
    p.extend_from_slice(&f.version.to_be_bytes());
    p.extend_from_slice(&nonce.to_be_bytes());
    p.extend_from_slice(&valid_after.to_be_bytes());
    p.extend_from_slice(&valid_until.to_be_bytes());
    p.extend_from_slice(&f.max_relayer_fee.to_be_bytes::<32>());
    p.extend_from_slice(f.target.as_slice());
    p.extend_from_slice(&f.value.to_be_bytes::<32>());
    p.extend_from_slice(&f.call_data);
    p
}

/// Sign an `executeRoot` op with the ML-DSA-87 Operational Root key. The signer
/// commits to `keyed_blake2b_512(F003_PREA_OP_MLDSA87_CONTEXT, preimage)` under
/// `F003_PREA_ROOT_MLDSA87_CONTEXT`; F003 binds the pubkey to its address payload.
#[allow(clippy::too_many_arguments)]
pub fn sign_root(out: OutputFormat, key: &KeySource, f: &OpFields, valid_after: u64, valid_until: u64, nonce: u64) -> CliResult {
    let (call, input) = prepare_root(key, f, valid_after, valid_until, nonce)?;
    emit_root(out, &call.publicKey, &call.signature, &input, &call.abi_encode());
    Ok(())
}

fn prepare_root(
    key: &KeySource,
    f: &OpFields,
    valid_after: u64,
    valid_until: u64,
    nonce: u64,
) -> Result<(executeRootCall, Vec<u8>), CliError> {
    let preimage = root_preimage(f, valid_after, valid_until, nonce);
    if valid_after > valid_until || preimage.len() > F003_MAX_PREA_PREIMAGE_BYTES {
        return Err(CliError::new(exit::UNSAFE_REFUSED, "invalid PREA validity window or oversized F003 preimage".to_string()));
    }
    let vk = key.load_key()?;
    let pubkey = vk.public_key().to_vec();
    let expected = blake2b_512_address_payload(&pubkey);
    let digest = blake2b_512_keyed(F003_PREA_OP_MLDSA87_CONTEXT, &preimage);
    let signature = vk.sign_with_context(digest.as_byte_slice(), F003_PREA_ROOT_MLDSA87_CONTEXT);

    // The exact F003 v0x02 input: version ‖ payload64 ‖ pubkey ‖ sig ‖ preimage.
    let mut f003 = Vec::with_capacity(1 + 64 + pubkey.len() + signature.len() + preimage.len());
    f003.push(F003_VERSION_PREA_ROOT);
    f003.extend_from_slice(expected.as_byte_slice());
    f003.extend_from_slice(&pubkey);
    f003.extend_from_slice(&signature);
    f003.extend_from_slice(&preimage);

    let call = executeRootCall {
        target: f.target,
        value: f.value,
        callData: Bytes::copy_from_slice(&f.call_data),
        validAfterBlock: valid_after,
        validUntilBlock: valid_until,
        nonce,
        publicKey: Bytes::copy_from_slice(&pubkey),
        signature: Bytes::copy_from_slice(&signature),
        maxRelayerFee: f.max_relayer_fee,
    };
    Ok((call, f003))
}

fn emit_root(out: OutputFormat, pubkey: &[u8], sig: &[u8], f003: &[u8], calldata: &[u8]) {
    match out {
        OutputFormat::Json => {
            println!(
                "{}",
                json!({
                    "kind": "executeRoot",
                    "publicKey": hex0x(pubkey),
                    "signature": hex0x(sig),
                    "f003Input": hex0x(f003),
                    "calldata": hex0x(calldata),
                })
            );
        }
        OutputFormat::Human => {
            println!("executeRoot authorization (ML-DSA-87, F003 v0x02):");
            println!("  publicKey  ({} bytes): {}", pubkey.len(), hex0x(pubkey));
            println!("  signature  ({} bytes): {}", sig.len(), hex0x(sig));
            println!("  F003 input ({} bytes): {}", f003.len(), hex0x(f003));
            println!("  calldata   (submit to the account or via the EntryPoint):");
            println!("    {}", hex0x(calldata));
        }
    }
}

fn hex0x(b: &[u8]) -> String {
    format!("0x{}", faster_hex::hex_string(b))
}

/// Parse the `sign-root` CLI args and emit the executeRoot authorization.
#[allow(clippy::too_many_arguments)]
pub fn run_sign_root(
    ctx: &Ctx,
    key: &KeySource,
    account: &str,
    version: u64,
    nonce: u64,
    valid_after: u64,
    valid_until: u64,
    max_relayer_fee: &str,
    to: &str,
    value: &str,
    calldata: &str,
) -> CliResult {
    let f = OpFields {
        account: parse_address(account)?,
        version,
        target: parse_address(to)?,
        value: parse_u256(value)?,
        call_data: parse_hex(calldata)?,
        max_relayer_fee: parse_u256(max_relayer_fee)?,
    };
    let _writer = crate::wallet::writer::offline(ctx)?;
    sign_root(ctx.output, key, &f, valid_after, valid_until, nonce)
}

/// Parse an `Address` from a 0x-prefixed 20-byte hex string.
pub fn parse_address(s: &str) -> Result<Address, CliError> {
    s.parse::<Address>().map_err(|e| CliError::new(exit::GENERIC, format!("bad address {s}: {e}")))
}

/// Parse a `U256` wei amount from decimal or 0x-hex.
pub fn parse_u256(s: &str) -> Result<U256, CliError> {
    let v = if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        U256::from_str_radix(h, 16)
    } else {
        U256::from_str_radix(s, 10)
    };
    v.map_err(|e| CliError::new(exit::GENERIC, format!("bad uint256 {s}: {e}")))
}

/// Parse 0x-hex calldata (empty string / "0x" → empty).
pub fn parse_hex(s: &str) -> Result<Vec<u8>, CliError> {
    let h = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    if h.is_empty() {
        return Ok(Vec::new());
    }
    if h.len() % 2 != 0 {
        return Err(CliError::new(exit::GENERIC, "calldata hex must have even length".to_string()));
    }
    let mut buf = vec![0u8; h.len() / 2];
    faster_hex::hex_decode(h.as_bytes(), &mut buf).map_err(|e| CliError::new(exit::GENERIC, format!("bad calldata hex: {e}")))?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    // A throwaway ML-DSA seed (test only — never a real key).
    const SEED_HEX: &str = "7777777777777777777777777777777777777777777777777777777777777777";

    fn fields() -> OpFields {
        OpFields {
            account: "0xACACacAcACACACacacacacaCAcacACacACacaCAc".parse().unwrap(),
            version: 1,
            target: "0x7A7a7A7a7a7a7a7A7A7a7A7A7A7a7a7A7a7a7a7A".parse().unwrap(),
            value: U256::ZERO,
            call_data: vec![0x12, 0x34],
            max_relayer_fee: U256::ZERO,
        }
    }

    /// The CLI signer's F003 v0x02 output verifies through the REAL precompile logic
    /// (kaspa-evm `run_f003_verify`) with a real ML-DSA-87 signature — proving the
    /// preimage encoding matches the contract and the signature is valid. A flipped
    /// preimage byte must NOT verify.
    #[test]
    fn sign_root_output_verifies_through_real_f003() {
        use std::io::Write;
        // Match the real loader's private-file requirement even under umask 022.
        let mut seed = tempfile::NamedTempFile::new().unwrap();
        seed.write_all(SEED_HEX.as_bytes()).unwrap();
        seed.flush().unwrap();
        let key = KeySource { key_file: Some(seed.path().to_str().unwrap().to_owned()), key_stdin: false };
        let f = fields();
        let (call, input) = prepare_root(&key, &f, 0, u64::MAX, 0).unwrap();
        let bytes = call.abi_encode();
        assert_eq!(&bytes[..4], &[0x96, 0x30, 0x68, 0xe2]);
        let decoded = executeRootCall::abi_decode(&bytes, true).unwrap();
        assert_eq!(decoded.target, f.target);
        assert_eq!(decoded.callData.as_ref(), f.call_data.as_slice());
        assert_eq!(&input[65..65 + 2592], decoded.publicKey.as_ref());
        assert_eq!(&input[65 + 2592..7284], decoded.signature.as_ref());
        assert!(kaspa_evm::mldsa_verify::run_f003_verify(&input), "CLI F003 input verifies");

        let mut tampered = input.clone();
        let off = 7284 + 25 + 32; // F003 prefix + OP_DOMAIN + chainId → first byte of `account`
        tampered[off] ^= 0x01;
        assert!(!kaspa_evm::mldsa_verify::run_f003_verify(&tampered), "tampered op does not verify");
    }

    /// Audit H-3: the root-op gate refuses while F003 is fence-inert (it is
    /// `u64::MAX` on every shipped network), with the UNSAFE_REFUSED exit code, and
    /// only admits an op once the node's virtual DAA reaches the activation score.
    #[test]
    fn ensure_f003_active_refuses_below_activation() {
        let net = NetworkId::from_str("testnet-10").unwrap();
        let activation = Params::from(net).evm_f003_mldsa_verify_activation_daa_score;
        // Today: fence-inert on every network — even an enormous DAA score is refused.
        assert_eq!(activation, u64::MAX, "F003 is expected fence-inert (governance fence)");
        let err = ensure_f003_active(net, u64::MAX - 1).expect_err("inert fence must refuse");
        assert_eq!(err.code, exit::UNSAFE_REFUSED);
        assert!(ensure_f003_active(net, u64::MAX).is_err());
        assert!(check_f003_schedule(net, 9, 10).is_err());
        assert!(check_f003_schedule(net, 10, 10).is_ok());
        assert!(check_f003_schedule(net, 11, 10).is_ok());
    }

    #[test]
    fn reject_inverted_window_and_oversize_before_opening_key() {
        let missing = KeySource { key_file: None, key_stdin: false };
        let mut f = fields();
        assert_eq!(prepare_root(&missing, &f, 2, 1, 0).err().unwrap().code, exit::UNSAFE_REFUSED);
        f.call_data.resize(F003_MAX_PREA_PREIMAGE_BYTES, 0);
        assert_eq!(prepare_root(&missing, &f, 0, 1, 0).err().unwrap().code, exit::UNSAFE_REFUSED);
    }
}
