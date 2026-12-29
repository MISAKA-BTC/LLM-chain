//! Offline SDK signing for registered ordinary accounts. No UTXO or
//! high-protection account signing, no key export and no RPC submission.
use kaspa_consensus_core::{
    Hash64,
    evm::EVM_CHAIN_ID,
    pq_accounts::{
        auth_limits::check_legacy_falcon_call,
        internal_address,
        wallet::{CallQuote, Snapshot, call_limit, quote_call},
    },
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
        if dual_required || !normal_active {
            return Err(JsError::new("account does not permit ordinary Falcon calls"));
        }
        let ctx = ordinary_context(
            genesis,
            network_domain,
            owner,
            account_generation,
            key_commitment,
            policy_generation,
            suite,
            register_from,
            spend_from,
            key_generation,
            registered_digest,
            daa,
        )?;
        let request = call_request(nonce, destination, value, gas_limit, max_fee, priority_fee, data)?;
        quote_call(&request).map_err(JsError::new)?;
        check_legacy_falcon_call(ctx.genesis, ctx.daa, request.gas_limit).map_err(JsError::new)?;
        self.key
            .sign_call(&ctx, &request, expires, call_limit())
            .ok_or_else(|| JsError::new("invalid Falcon binding, boundary or call"))
    }
    /// Pass the original paid-pq-account-v1 viewJson and independently
    /// pinned tip, identity, profile and key. Never round-trip u64 via JS Number.
    #[wasm_bindgen(js_name = signSelectedCall)]
    pub fn sign_selected_call(
        &self,
        tip: &[u8],
        snapshot_json: &str,
        genesis: &[u8],
        network_domain: &[u8],
        owner: &[u8],
        account_generation: u64,
        key_commitment: &[u8],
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
        let ctx = ordinary_context(
            genesis,
            network_domain,
            owner,
            account_generation,
            key_commitment,
            policy_generation,
            suite,
            register_from,
            spend_from,
            key_generation,
            registered_digest,
            daa,
        )?;
        let request = call_request(nonce, destination, value, gas_limit, max_fee, priority_fee, data)?;
        let selected = Snapshot::from_rpc(snapshot_json).map_err(JsError::new)?;
        selected.check_call(hash(tip)?, hash(network_domain)?, &ctx, &request, expires).map_err(JsError::new)?;
        self.key
            .sign_call(&ctx, &request, expires, call_limit())
            .ok_or_else(|| JsError::new("invalid Falcon binding, boundary or call"))
    }
}

fn call_request<'a>(
    nonce: u64,
    destination: &[u8],
    value: &[u8],
    gas_limit: u64,
    max_fee: &[u8],
    priority_fee: &[u8],
    data: &'a [u8],
) -> Result<EvmRequest<'a>, JsError> {
    let fee = |bytes: &[u8]| -> Result<u128, JsError> {
        Ok(u128::from_be_bytes(bytes.try_into().map_err(|_| JsError::new("expected 16-byte fee"))?))
    };
    Ok(EvmRequest {
        nonce,
        destination: Some(destination.try_into().map_err(|_| JsError::new("expected 20-byte destination"))?),
        value: value.try_into().map_err(|_| JsError::new("expected 32-byte value"))?,
        gas_limit,
        max_fee: fee(max_fee)?,
        priority_fee: fee(priority_fee)?,
        data,
    })
}

/// Unsigned maximum fee and debit. Monetary fields are 32-byte big-endian.
#[wasm_bindgen]
pub struct FalconCallQuote {
    quote: CallQuote,
}

#[wasm_bindgen]
impl FalconCallQuote {
    #[wasm_bindgen(getter, js_name = wireBytes)]
    pub fn wire_bytes(&self) -> usize {
        self.quote.resources.wire_bytes
    }
    #[wasm_bindgen(getter, js_name = intrinsicGas)]
    pub fn intrinsic_gas(&self) -> u64 {
        self.quote.resources.intrinsic_gas
    }
    #[wasm_bindgen(getter)]
    pub fn verifications(&self) -> u32 {
        self.quote.resources.verifications
    }
    #[wasm_bindgen(getter, js_name = gasFeeCap)]
    pub fn gas_fee_cap(&self) -> Vec<u8> {
        self.quote.gas_fee_cap.to_be_bytes().to_vec()
    }
    #[wasm_bindgen(getter, js_name = maximumDebit)]
    pub fn maximum_debit(&self) -> Vec<u8> {
        self.quote.maximum_debit.to_be_bytes().to_vec()
    }
}

#[wasm_bindgen(js_name = quoteFalconCall)]
pub fn quote_falcon_call(
    nonce: u64,
    destination: &[u8],
    value: &[u8],
    gas_limit: u64,
    max_fee: &[u8],
    priority_fee: &[u8],
    data: &[u8],
) -> Result<FalconCallQuote, JsError> {
    let request = call_request(nonce, destination, value, gas_limit, max_fee, priority_fee, data)?;
    Ok(FalconCallQuote { quote: quote_call(&request).map_err(JsError::new)? })
}

fn ordinary_context(
    genesis: &[u8],
    network_domain: &[u8],
    owner: &[u8],
    account_generation: u64,
    key_commitment: &[u8],
    policy_generation: u64,
    suite: u32,
    register_from: u64,
    spend_from: u64,
    key_generation: u64,
    registered_digest: &[u8],
    daa: u64,
) -> Result<SpendContext, JsError> {
    let genesis = hash(genesis)?;
    let owner = hash(owner)?;
    let schedule = Schedule { genesis, generation: policy_generation, suite, register_from, spend_from };
    if !schedule.valid(0) {
        return Err(JsError::new("account or schedule does not permit ordinary Falcon calls"));
    }
    Ok(SpendContext {
        genesis,
        chain_id: EVM_CHAIN_ID,
        daa,
        sender: internal_address(hash(network_domain)?, owner),
        policy: AccountPolicy {
            owner,
            generation: account_generation,
            key_commitment: hash(key_commitment)?,
            require_both_for_spend: false,
        },
        normal_active: true,
        falcon: Some(schedule),
        falcon_key: Some(Binding { generation: key_generation, key_digest: hash(registered_digest)? }),
    })
}
