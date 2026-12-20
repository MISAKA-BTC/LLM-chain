//! Offline SDK signing for registered ordinary accounts. No UTXO or
//! high-protection account signing, no key export and no RPC submission.
use kaspa_consensus_core::{
    Hash64,
    evm::{EVM_CHAIN_ID, EvmExecutionPayload, MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK, MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK},
    pq_accounts::internal_address,
};
use misaka_pq_auth::{
    account::AccountPolicy,
    evm::{
        EvmRequest, SpendContext,
        falcon512::{Binding, Schedule, WalletKey},
    },
};
use wasm_bindgen::prelude::*;
use zeroize::Zeroizing;

fn hash(bytes: &[u8]) -> Result<Hash64, JsError> {
    let h = Hash64::from_bytes(bytes.try_into().map_err(|_| JsError::new("expected 64-byte identity"))?);
    if h == Hash64::default() {
        return Err(JsError::new("empty identity"));
    }
    Ok(h)
}

/// Local Falcon-padded-512 wallet. Clear the caller's secret Uint8Array
/// after import and call free() on the wallet after use.
#[wasm_bindgen]
pub struct FalconEvmWallet {
    key: WalletKey,
}

#[wasm_bindgen]
impl FalconEvmWallet {
    #[wasm_bindgen(constructor)]
    pub fn new(secret: Vec<u8>) -> Result<Self, JsError> {
        let key = WalletKey::open(Zeroizing::new(secret)).ok_or_else(|| JsError::new("invalid Falcon key"))?;
        Ok(Self { key })
    }

    #[wasm_bindgen(js_name = publicKey)]
    pub fn public_key(&self) -> Vec<u8> {
        self.key.public().to_vec()
    }

    /// Use a single authenticated selected snapshot for the account and
    /// schedule. The node rechecks the active binding and nonce on execution.
    /// The fee fields are unsigned 16-byte big-endian integers. Value is 32
    /// bytes, destination 20 bytes. Returns a raw LMC-EVM2 envelope.
    #[wasm_bindgen(js_name = signCall)]
    pub fn sign_call(
        &self,
        genesis: &[u8],
        network_domain: &[u8],
        owner: &[u8],
        account_generation: u64,
        key_commitment: &[u8],
        dual_required: bool,
        normal_active: bool,
        policy_generation: u64,
        suite: u32,
        register_from: u64,
        spend_from: u64,
        key_generation: u64,
        registered_digest: &[u8],
        daa: u64,
        expires: u64,
        nonce: u64,
        destination: &[u8],
        value: &[u8],
        gas_limit: u64,
        max_fee: &[u8],
        priority_fee: &[u8],
        data: &[u8],
    ) -> Result<Vec<u8>, JsError> {
        let genesis = hash(genesis)?;
        let owner = hash(owner)?;
        let schedule = Schedule { genesis, generation: policy_generation, suite, register_from, spend_from };
        if !schedule.valid(0) || dual_required || !normal_active {
            return Err(JsError::new("account or schedule does not permit ordinary Falcon calls"));
        }
        let ctx = SpendContext {
            genesis,
            chain_id: EVM_CHAIN_ID,
            daa,
            sender: internal_address(hash(network_domain)?, owner),
            policy: AccountPolicy {
                owner,
                generation: account_generation,
                key_commitment: hash(key_commitment)?,
                require_both_for_spend: dual_required,
            },
            normal_active,
            falcon: Some(schedule),
            falcon_key: Some(Binding { generation: key_generation, key_digest: hash(registered_digest)? }),
        };
        let fee = |bytes: &[u8]| -> Result<u128, JsError> {
            Ok(u128::from_be_bytes(bytes.try_into().map_err(|_| JsError::new("expected 16-byte fee"))?))
        };
        if gas_limit > MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK {
            return Err(JsError::new("gas limit exceeds chain block capacity"));
        }
        let request = EvmRequest {
            nonce,
            destination: Some(destination.try_into().map_err(|_| JsError::new("expected 20-byte destination"))?),
            value: value.try_into().map_err(|_| JsError::new("expected 32-byte value"))?,
            gas_limit,
            max_fee: fee(max_fee)?,
            priority_fee: fee(priority_fee)?,
            data,
        };
        let limit = MAX_EVM_PAYLOAD_BYTES_PER_DAG_BLOCK - EvmExecutionPayload::default().payload_bytes().len() - 4;
        self.key.sign_call(&ctx, &request, expires, limit).ok_or_else(|| JsError::new("invalid Falcon binding, boundary or call"))
    }
}
