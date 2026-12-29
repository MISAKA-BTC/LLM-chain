use crate::imports::*;
use crate::result::Result;
use crate::tx::generator as native;
use crate::wasm::PrivateKeyArrayT;
use kaspa_consensus_client::{Transaction, TransactionT};
use kaspa_consensus_client::{numeric, string};
use kaspa_consensus_core::hashing::wasm::SighashType;
use kaspa_wallet_keys::privatekey::PrivateKey;
use kaspa_wasm_core::types::{BinaryT, HexString};
use kaspa_wrpc_wasm::RpcClient;

/// @category Wallet SDK
#[wasm_bindgen(inspectable)]
pub struct PendingTransaction {
    inner: native::PendingTransaction,
}

#[wasm_bindgen]
impl PendingTransaction {
    /// Transaction Id
    #[wasm_bindgen(getter)]
    pub fn id(&self) -> String {
        self.inner.id().to_string()
    }

    /// Total amount transferred to the destination (aggregate output - change).
    #[wasm_bindgen(getter, js_name = paymentAmount)]
    pub fn payment_value(&self) -> JsValue {
        if let Some(payment_value) = self.inner.payment_value() { BigInt::from(payment_value).into() } else { JsValue::UNDEFINED }
    }

    /// Change amount (if any).
    #[wasm_bindgen(getter, js_name = changeAmount)]
    pub fn change_value(&self) -> BigInt {
        BigInt::from(self.inner.change_value())
    }

    /// Total transaction fees (network fees + priority fees).
    #[wasm_bindgen(getter, js_name = feeAmount)]
    pub fn fees(&self) -> BigInt {
        BigInt::from(self.inner.fees())
    }

    /// Calculated transaction mass.
    #[wasm_bindgen(getter)]
    pub fn mass(&self) -> BigInt {
        BigInt::from(self.inner.mass())
    }

    /// Minimum number of signatures required by the transaction.
    /// (as specified during the transaction creation).
    #[wasm_bindgen(getter, js_name = "minimumSignatures")]
    pub fn minimum_signatures(&self) -> u16 {
        self.inner.minimum_signatures()
    }

    /// Total aggregate input amount.
    #[wasm_bindgen(getter, js_name = aggregateInputAmount)]
    pub fn aggregate_input_value(&self) -> BigInt {
        BigInt::from(self.inner.aggregate_input_value())
    }

    /// Total aggregate output amount.
    #[wasm_bindgen(getter, js_name = aggregateOutputAmount)]
    pub fn aggregate_output_value(&self) -> BigInt {
        BigInt::from(self.inner.aggregate_output_value())
    }

    /// Transaction type ("batch" or "final").
    #[wasm_bindgen(getter, js_name = "type")]
    pub fn kind(&self) -> String {
        if self.inner.is_batch() { "batch".to_string() } else { "final".to_string() }
    }

    /// List of unique addresses used by transaction inputs.
    /// This method can be used to determine addresses used by transaction inputs
    /// in order to select private keys needed for transaction signing.
    pub fn addresses(&self) -> Array {
        self.inner.addresses().iter().map(|address| JsValue::from(address.to_string())).collect()
    }

    /// Provides a list of UTXO entries used by the transaction.
    #[wasm_bindgen(js_name = getUtxoEntries)]
    pub fn get_utxo_entries(&self) -> Array {
        self.inner.utxo_entries().values().map(|utxo_entry| JsValue::from(utxo_entry.clone())).collect()
    }

    /// On an issuer-protected network partial signatures are withheld.
    /// Use signChecked or signMlDsa87Checked for the entire online payment.
    /// Synchronous signing uses cached locks for a context and has no live
    /// lock view for explicit UTXOs. Use createInputSignatureChecked online.
    /// Creates and returns a signature for the input at the specified index.
    #[wasm_bindgen(js_name = createInputSignature)]
    pub fn create_input_signature(
        &self,
        input_index: u8,
        private_key: &PrivateKey,
        sighash_type: Option<SighashType>,
    ) -> Result<HexString> {
        let signature = self.inner.create_input_signature(
            input_index.into(),
            &private_key.secret_bytes(),
            sighash_type.unwrap_or(SighashType::All).into(),
        )?;

        Ok(signature.to_hex().into())
    }

    /// Sets a signature to the input at the specified index.
    #[wasm_bindgen(js_name = fillInput)]
    pub fn fill_input(&self, input_index: u8, signature_script: BinaryT) -> Result<()> {
        self.inner.fill_input(input_index.into(), signature_script.try_as_vec_u8()?)
    }

    /// Synchronous signing cannot fetch new node reservations. Use signInputChecked online.
    /// Signs the input at the specified index with the supplied private key
    /// and an optional SighashType.
    #[wasm_bindgen(js_name = signInput)]
    pub fn sign_input(&self, input_index: u8, private_key: &PrivateKey, sighash_type: Option<SighashType>) -> Result<()> {
        self.inner.sign_input(input_index.into(), &private_key.secret_bytes(), sighash_type.unwrap_or(SighashType::All).into())?;

        Ok(())
    }

    /// Synchronous signing cannot fetch new node reservations. Use signChecked online.
    /// Signs transaction with supplied [`Array`] or [`PrivateKey`] or an array of
    /// raw private key bytes (encoded as `Uint8Array` or as hex strings)
    pub fn sign(&self, js_value: PrivateKeyArrayT, check_fully_signed: Option<bool>) -> Result<()> {
        if let Ok(keys) = js_value.dyn_into::<Array>() {
            let keys = keys
                .iter()
                .map(PrivateKey::try_owned_from)
                .collect::<std::result::Result<Vec<_>, kaspa_wallet_keys::error::Error>>()?;
            let mut keys = keys.iter().map(|key| key.secret_bytes()).collect::<Vec<_>>();
            let result = self.inner.try_sign_with_keys(&keys, check_fully_signed);
            keys.zeroize();
            result
        } else {
            Err(Error::custom("Please supply an array of keys"))
        }
    }

    /// Refresh the bound node's reservations before creating a signature.
    #[wasm_bindgen(js_name = createInputSignatureChecked)]
    pub async fn create_input_signature_checked(
        &self, rpc: &RpcClient, input_index: u8, private_key: &PrivateKey, sighash_type: Option<SighashType>,
    ) -> Result<HexString> {
        self.check_node(rpc).await?;
        self.create_input_signature(input_index, private_key, sighash_type)
    }

    /// Refresh the bound node's reservations before signing this input.
    #[wasm_bindgen(js_name = signInputChecked)]
    pub async fn sign_input_checked(
        &self, rpc: &RpcClient, input_index: u8, private_key: &PrivateKey, sighash_type: Option<SighashType>,
    ) -> Result<()> {
        self.check_node(rpc).await?;
        self.sign_input(input_index, private_key, sighash_type)
    }

    /// Check every input on the intended submission node, then sign.
    /// Explicit UTXOs use the supplied RPC. A live context requires its own RPC.
    /// Submission repeats the check even at the same tip.
    #[wasm_bindgen(js_name = signChecked)]
    pub async fn sign_checked(
        &self, rpc: &RpcClient, js_value: PrivateKeyArrayT, check_fully_signed: Option<bool>,
    ) -> Result<()> {
        self.check_node(rpc).await?;
        if !check_fully_signed.unwrap_or(true) {
            // An explicit partial signature is not a dispatchable original.
            return self.sign(js_value, check_fully_signed);
        }
        if !js_value.is_array() {
            return Err(Error::custom("Please supply an array of keys"));
        }
        let keys: Vec<PrivateKey> = js_value.try_into()?;
        if keys.is_empty() {
            return Err(Error::custom("missing payment keys"));
        }
        let rpc: Arc<DynRpcApi> = rpc.client().clone();
        self.inner.sign_online(&rpc, || Ok(()), |tx| {
            let mut bytes = keys.iter().map(|key| key.secret_bytes()).collect::<Vec<_>>();
            let signed = kaspa_consensus_core::sign::sign_with_multiple_v2(tx, &bytes);
            bytes.zeroize();
            Ok(signed.fully_signed()?)
        }).await
    }

    /// Sign every input locally with the same ML-DSA-87 key. Holds each
    /// online payment input before signing. Use submit on the same session.
    #[cfg(target_arch = "wasm32")]
    #[wasm_bindgen(js_name = signMlDsa87Checked)]
    pub async fn sign_ml_dsa87_checked(
        &self, rpc: &RpcClient, keypair: &kaspa_wallet_keys::kaspa_pq_wasm::KaspaPqKeyPair, randomness: Vec<u8>,
    ) -> Result<()> {
        if randomness.len() != 32 {
            return Err(Error::custom("expected 32 bytes of payment signing randomness"));
        }
        let prefix = Prefix::from(self.inner.generator().network_id());
        let address = keypair.address(&prefix.to_string()).map_err(|_| Error::custom("invalid payment network"))?;
        let script = kaspa_txscript::pay_to_address_script_pq(&address)?;
        let entries = self.inner.utxo_entries();
        if entries.len() != self.inner.transaction().inputs.len()
            || entries.values().any(|entry| entry.script_public_key() != script)
        {
            return Err(Error::custom("payment inputs are not owned by this ML-DSA key"));
        }
        let rpc: Arc<DynRpcApi> = rpc.client().clone();
        self.inner.sign_online(&rpc, || Ok(()), |mut original| {
            let tx = Transaction::from_cctx_transaction(&original.tx, entries);
            // sign_online already holds the exact payment issuer for this
            // synchronous call. Do not recursively lock a waiting writer.
            let signed = crate::wasm::signer::sign_payment_inputs(&tx, keypair, randomness)?;
            original.tx = signed.tx_and_utxos()?.0;
            Ok(original)
        }).await
    }

    /// Submit transaction to the supplied [`RpcClient`]
    /// **IMPORTANT:** This method will remove UTXOs from the associated
    /// {@link UtxoContext} if one was used to create the transaction
    /// and reserve them while delivery is uncertain. A foreign receipt or
    /// transport failure never authorizes repeating a PALW payment.
    /// Use UtxoContext.paymentStatus to review the selected acceptance.
    ///
    /// # Important
    ///
    /// Make sure to consume the returned `txid` value. Always invoke this method
    /// as follows `let txid = await pendingTransaction.submit(rpc);`. If you do not
    /// consume the returned value and the rpc object is temporary, the GC will
    /// collect the `rpc` object passed to submit() potentially causing a panic.
    ///
    /// @see {@link RpcClient.submitTransaction}
    pub async fn submit(&self, wasm_rpc_client: &RpcClient) -> Result<String> {
        let rpc: Arc<DynRpcApi> = wasm_rpc_client.client().clone();
        let txid = self.inner.try_submit(&rpc).await?;
        Ok(txid.to_string())
    }

    /// Returns encapsulated network [`Transaction`]
    #[wasm_bindgen(getter)]
    pub fn transaction(&self) -> Result<Transaction> {
        Ok(Transaction::from_cctx_transaction(&self.inner.transaction(), self.inner.utxo_entries()))
    }

    /// Serializes the transaction to a pure JavaScript Object.
    /// The schema of the JavaScript object is defined by {@link ISerializableTransaction}.
    /// @see {@link ISerializableTransaction}
    /// @see {@link Transaction}, {@link ISerializableTransaction}
    #[wasm_bindgen(js_name = "serializeToObject")]
    pub fn serialize_to_object(&self) -> Result<TransactionT> {
        Ok(numeric::SerializableTransaction::from_cctx_transaction(&self.inner.transaction(), self.inner.utxo_entries())?
            .serialize_to_object()?
            .into())
    }

    /// Serializes the transaction to a JSON string.
    /// The schema of the JSON is defined by {@link ISerializableTransaction}.
    /// Once serialized, the transaction can be deserialized using {@link Transaction.deserializeFromJSON}.
    /// @see {@link Transaction}, {@link ISerializableTransaction}
    #[wasm_bindgen(js_name = "serializeToJSON")]
    pub fn serialize_to_json(&self) -> Result<String> {
        Ok(numeric::SerializableTransaction::from_cctx_transaction(&self.inner.transaction(), self.inner.utxo_entries())?
            .serialize_to_json()?)
    }

    /// Serializes the transaction to a "Safe" JSON schema where it converts all `bigint` values to `string` to avoid potential client-side precision loss.
    /// Once serialized, the transaction can be deserialized using {@link Transaction.deserializeFromSafeJSON}.
    /// @see {@link Transaction}, {@link ISerializableTransaction}
    #[wasm_bindgen(js_name = "serializeToSafeJSON")]
    pub fn serialize_to_json_safe(&self) -> Result<String> {
        Ok(string::SerializableTransaction::from_cctx_transaction(&self.inner.transaction(), self.inner.utxo_entries())?
            .serialize_to_json()?)
    }
}

impl PendingTransaction {
    async fn check_node(&self, client: &RpcClient) -> Result<()> {
        let rpc: Arc<DynRpcApi> = client.client().clone();
        self.inner.check_inputs_for_rpc(&rpc).await
    }
}

impl From<native::PendingTransaction> for PendingTransaction {
    fn from(pending_transaction: native::PendingTransaction) -> Self {
        Self { inner: pending_transaction }
    }
}
