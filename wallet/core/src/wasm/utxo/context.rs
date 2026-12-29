use crate::imports::*;
use crate::result::Result;
use crate::utxo as native;
use crate::utxo::{UtxoContextBinding, UtxoContextId};
use crate::wasm::utxo::UtxoProcessor;
use crate::wasm::{Balance, BalanceStrings};
use kaspa_addresses::AddressOrStringArrayT;
use kaspa_consensus_client::UtxoEntryReferenceArrayT;
use kaspa_hashes::Hash;
use kaspa_wallet_macros::declare_typescript_wasm_interface as declare;

declare! {
    IUtxoContextArgs,
    r#"
    /**
     * UtxoContext constructor arguments.
     * 
     * @see {@link UtxoProcessor}, {@link UtxoContext}, {@link RpcClient}
     * @category Wallet SDK
     */
    export interface IUtxoContextArgs {
        /**
         * Associated UtxoProcessor.
         */
        processor: UtxoProcessor;
        /**
         * Optional id for the UtxoContext.
         * **The id must be a valid 32-byte hex string.**
         * You can use {@link sha256FromBinary} or {@link sha256FromText} to generate a valid id.
         * 
         * If not provided, a random id will be generated.
         * The IDs are deterministic, based on the order UtxoContexts are created.
         */
        id?: HexString;
    }
    "#,
}

///
/// UtxoContext is a class that provides a way to track addresses activity
/// on the Kaspa network.  When an address is registered with UtxoContext
/// it aggregates all UTXO entries for that address and emits events when
/// any activity against these addresses occurs.
///
/// UtxoContext constructor accepts {@link IUtxoContextArgs} interface that
/// can contain an optional id parameter.  If supplied, this `id` parameter
/// will be included in all notifications emitted by the UtxoContext as
/// well as included as a part of {@link ITransactionRecord} emitted when
/// transactions occur. If not provided, a random id will be generated. This id
/// typically represents an account id in the context of a wallet application.
/// The integrated Wallet API uses UtxoContext to represent wallet accounts.
///
/// **Exchanges:** if you are building an exchange wallet, it is recommended
/// to use UtxoContext for each user account.  This way you can track and isolate
/// each user activity (use address set, balances, transaction records).
///
/// UtxoContext maintains a real-time cumulative balance of all addresses
/// registered against it and provides balance update notification events
/// when the balance changes.
///
/// The UtxoContext balance is comprised of 3 values:
/// - `mature`: amount of funds available for spending.
/// - `pending`: amount of funds that are being received.
/// - `outgoing`: amount of funds that are being sent but are not yet accepted by the network.
///
/// Please see {@link IBalance} interface for more details.
///
/// UtxoContext can be supplied as a UTXO source to the transaction {@link Generator}
/// allowing the {@link Generator} to create transactions using the
/// UTXO entries it manages.
///
/// **IMPORTANT:** UtxoContext is meant to represent a single account.  It is not
/// designed to be used as a global UTXO manager for all addresses in a very large
/// wallet (such as an exchange wallet). For such use cases, it is recommended to
/// perform manual UTXO management by subscribing to UTXO notifications using
/// {@link RpcClient.subscribeUtxosChanged} and {@link RpcClient.getUtxosByAddresses}.
///
/// @see {@link IUtxoContextArgs},
/// {@link UtxoProcessor},
/// {@link Generator},
/// {@link createTransactions},
/// {@link IBalance},
/// {@link IBalanceEvent},
/// {@link IPendingEvent},
/// {@link IReorgEvent},
/// {@link IStasisEvent},
/// {@link IMaturityEvent},
/// {@link IDiscoveryEvent},
/// {@link IBalanceEvent},
/// {@link ITransactionRecord}
///
/// @category Wallet SDK
///
#[derive(Clone, CastFromJs)]
#[wasm_bindgen(inspectable)]
pub struct UtxoContext {
    inner: native::UtxoContext,
}

impl UtxoContext {
    pub fn inner(&self) -> &native::UtxoContext {
        &self.inner
    }

    pub fn context(&self) -> MutexGuard<'_, native::context::Context> {
        self.inner.context()
    }

    pub fn processor(&self) -> &native::UtxoProcessor {
        self.inner.processor()
    }
}

#[wasm_bindgen]
impl UtxoContext {
    #[wasm_bindgen(constructor)]
    pub fn ctor(js_value: IUtxoContextArgs) -> Result<UtxoContext> {
        let UtxoContextCreateArgs { processor, binding } = js_value.try_into()?;
        let inner = native::UtxoContext::new(processor.processor(), binding);
        Ok(UtxoContext { inner })
    }

    /// Performs a scan of the given addresses and registers them in the context for event notifications.
    #[wasm_bindgen(js_name = "trackAddresses")]
    pub async fn track_addresses(&self, addresses: AddressOrStringArrayT, optional_current_daa_score: Option<BigInt>) -> Result<()> {
        let current_daa_score = if let Some(big_int) = optional_current_daa_score {
            Some(big_int.try_into().map_err(|v| Error::custom(format!("Unable to convert BigInt value {v:?}")))?)
        } else {
            None
        };
        let addresses: Vec<Address> = addresses.try_into()?;
        self.inner().scan_and_register_addresses(addresses, current_daa_score).await?;
        Ok(())
    }

    /// Unregister a list of addresses from the context. This will stop tracking of these addresses.
    #[wasm_bindgen(js_name = "unregisterAddresses")]
    pub async fn unregister_addresses(&self, addresses: AddressOrStringArrayT) -> Result<()> {
        let addresses: Vec<Address> = addresses.try_into()?;
        self.inner().unregister_addresses(addresses).await
    }

    /// Clear the UtxoContext.  Unregister all addresses and clear all UTXO entries.
    /// IMPORTANT: This function must be manually called when disconnecting or re-connecting to the node
    /// (followed by address re-registration).  
    pub async fn clear(&self) -> Result<()> {
        self.inner().clear().await
    }

    #[wasm_bindgen(getter, js_name = "isActive")]
    pub fn active(&self) -> bool {
        let processor = self.inner().processor();
        processor.try_rpc_ctl().map(|ctl| ctl.is_connected()).unwrap_or(false) && processor.is_connected() && processor.is_running()
    }

    // Returns all mature UTXO entries that are currently managed by the UtxoContext and are available for spending.
    // This function is for informational purposes only.
    // pub fn mature(&self) -> Result<IUtxoEntryReferenceArray> {
    //     let context = self.context();
    //     let array = Array::new();
    //     for entry in context.mature.iter() {
    //         array.push(&JsValue::from(entry.clone()));
    //     }
    //     Ok(array.unchecked_into())
    // }

    ///
    /// Returns a range of mature UTXO entries that are currently
    /// managed by the UtxoContext and are available for spending.
    ///
    /// NOTE: This function is provided for informational purposes only.
    /// **You should not manage UTXO entries manually if they are owned by UtxoContext.**
    ///
    /// The resulting range may be less than requested if UTXO entries
    /// have been spent asynchronously by UtxoContext or by other means
    /// (i.e. UtxoContext has received notification from the network that
    /// UtxoEntries have been spent externally).
    ///
    /// Indices refer to spendable entries in ascending amount order. The end is exclusive.
    /// If required PALW lock information is unavailable, the range is empty.
    ///
    #[wasm_bindgen(js_name = "getMatureRange")]
    pub fn mature_range(&self, from: usize, to: usize) -> Result<UtxoEntryReferenceArrayT> {
        if from > to {
            return Err(Error::custom("'from' must be less than or equal to 'to'"));
        }
        let array = Array::new();
        for entry in self.inner().spendable_range(from, to) {
            array.push(&JsValue::from(entry));
        }
        Ok(array.unchecked_into())
    }

    /// Save a trusted local actionCheckpoint, orderedActionCheckpoint,
    /// refundActionCheckpoint or stepsActionCheckpoint from position-receipt.
    /// Keep the returned handle with the independent txid for reopening.
    #[wasm_bindgen(js_name = rememberMoe3ActionReceipt)]
    pub async fn remember_moe3_action_receipt(&self, transaction: String, checkpoint: String) -> Result<String> {
        self.inner().remember_moe3_action_receipt(&transaction, &checkpoint).await
    }

    /// Use the original local checkpoint or saved handle and independent txid.
    /// Only a matched stepsActionCheckpoint can restore provisional orderSteps.
    #[wasm_bindgen(js_name = observeMoe3ActionReceipt)]
    pub async fn observe_moe3_action_receipt(&self, transaction: String, checkpoint: String) -> Result<String> {
        self.inner().observe_moe3_action_receipt(&transaction, &checkpoint).await
    }

    /// Exact decimal strings. A missing settlement is unknown. Bond is TXID:INDEX.
    #[wasm_bindgen(js_name = observeMoe3Position)]
    pub async fn observe_moe3_position(&self,genesis:String,model:String,owner:String,spender:Option<String>,bond:Option<String>) -> Result<String> {
        self.inner().observe_moe3_position(&genesis,&model,&owner,spender.as_deref(),bond.as_deref()).await
    }

    /// Store a trusted local cancellationCheckpoint or an accepted order or
    /// payment checkpoint. Retain the returned handle with the independent IDs.
    #[wasm_bindgen(js_name = rememberMoe3OrderUpdate)]
    pub async fn remember_moe3_order_update(
        &self, contract: String, order: String, replaced: Option<String>, checkpoint: String,
    ) -> Result<String> {
        self.inner().remember_moe3_order_update(&contract, &order, replaced.as_deref(), &checkpoint).await
    }

    /// Supply the local cancellationCheckpoint from position-receipt, a subsequent
    /// order checkpoint or a saved handle. For a replacement use both IDs.
    /// A matched signedCancellationRefund links an obligation, not a second credit.
    /// Preserve the previous handle on null, cancellation or error.
    /// No amount is imported as a balance.
    #[wasm_bindgen(js_name = observeMoe3OrderUpdate)]
    pub async fn observe_moe3_order_update(&self,contract:String,order:String,replaced:Option<String>,checkpoint:Option<String>) -> Result<String> {
        self.inner().observe_moe3_order_update(&contract,&order,replaced.as_deref(),checkpoint.as_deref()).await
    }

    /// Save the complete trusted local palw delivery-receipt JSON, never peer data.
    /// This is a historical copy, not a provider lookup or a P2 payment.
    #[wasm_bindgen(js_name = rememberExternalDelivery)]
    pub async fn remember_external_delivery(
        &self, genesis: String, policy: String, source: String, request: String, record: String,
    ) -> Result<String> {
        self.inner().remember_external_delivery(&genesis, &policy, &source, &request, &record).await
    }

    /// Reopen the exact saved copy offline. Current fulfillment remains unknown.
    #[wasm_bindgen(js_name = readExternalDelivery)]
    pub async fn read_external_delivery(
        &self, genesis: String, policy: String, source: String, request: String, handle: String,
    ) -> Result<String> {
        self.inner().read_external_delivery(&genesis, &policy, &source, &request, &handle).await
    }

    /// Review a saved handle against a local delivery-receipt JSON lookup.
    /// Even a missing reservation cannot clear an earlier stop or permit a resend.
    #[wasm_bindgen(js_name = reviewExternalDelivery)]
    pub async fn review_external_delivery(
        &self, genesis: String, policy: String, source: String, request: String, saved: String, lookup: String,
    ) -> Result<String> {
        self.inner().review_external_delivery(&genesis, &policy, &source, &request, &saved, &lookup).await
    }

    /// Isolated protected reservation only. Never a provider receipt.
    #[wasm_bindgen(js_name = observeIsolatedDeliveryReservation)]
    pub async fn observe_isolated_delivery_reservation(
        &self, genesis:String, policy:String, source:String, request:String, handle:String, output_index:u32,
    )->Result<String>{
        self.inner().observe_isolated_delivery_reservation(&genesis,&policy,&source,&request,&handle,output_index).await
    }

    /// Inspect a local isolated P2 receiver report at the current reservation.
    /// No provider query, dispatch or current fulfillment assertion.
    #[wasm_bindgen(js_name = compareIsolatedReceiverExport)]
    pub async fn compare_isolated_receiver_export(
        &self, genesis:String, policy:String, source:String, request:String, handle:String, output_index:u32, report:String,
    )->Result<String>{
        self.inner().compare_isolated_receiver_export(&genesis,&policy,&source,&request,&handle,output_index,&report).await
    }

    /// Compare offline copies without inferring provider progress or resending.
    #[wasm_bindgen(js_name = compareExternalDelivery)]
    pub async fn compare_external_delivery(
        &self, genesis: String, policy: String, source: String, request: String, left: String, right: String,
    ) -> Result<String> {
        self.inner().compare_external_delivery(&genesis, &policy, &source, &request, &left, &right).await
    }

    /// Save a trusted local four-reader protectedPaymentCheckpoint.
    /// Keep the returned handle with the independent request id for reopening.
    #[wasm_bindgen(js_name = rememberMarketPayoutReceipt)]
    pub async fn remember_market_payout_receipt(&self, request: String, checkpoint: String) -> Result<String> {
        self.inner().remember_market_payout_receipt(&request, &checkpoint).await
    }

    /// Re-read a protected P2 payment with its original checkpoint or saved handle.
    #[wasm_bindgen(js_name = observeMarketPayoutReceipt)]
    pub async fn observe_market_payout_receipt(&self,request:String,checkpoint:String) -> Result<String> {
        self.inner().observe_market_payout_receipt(&request,&checkpoint).await
    }

    /// Pin market-capacity-contract locally. Round is a decimal u64 string.
    #[wasm_bindgen(js_name = observeMoe3MarketCapacity)]
    pub async fn observe_moe3_market_capacity(&self,contract:String,claim:Option<String>,round:Option<String>) -> Result<String> {
        self.inner().observe_moe3_market_capacity(&contract,claim.as_deref(),round.as_deref()).await
    }

    /// Optional node-approved display only. Clear previous metadata on
    /// refresh, disconnect, error, or a null display.
    #[wasm_bindgen(js_name = observeModelDisplay)]
    pub async fn observe_model_display(&self, genesis: String, model: String) -> Result<String> {
        self.inner().observe_model_display(&genesis, &model).await
    }

    /// Observe one owner using trusted profile JSON exported by the native
    /// wallet. A response is never spend authority or a recovery instruction.
    #[wasm_bindgen(js_name = observePqAccount)]
    pub async fn observe_pq_account(&self, trusted_contract: String, owner: String) -> Result<String> {
        self.inner().observe_pq_account(&trusted_contract, &owner).await
    }

    /// Observe and persist this selected account with its verified asset details.
    /// Keep accountCheckpoint from the returned JSON with the owner and contract.
    #[wasm_bindgen(js_name = rememberPqAccount)]
    pub async fn remember_pq_account(&self, trusted_contract: String, owner: String) -> Result<String> {
        self.inner().remember_pq_account(&trusted_contract, &owner).await
    }

    /// Save a selected acceptance as well as the current account tip. When
    /// distinct, migrationAssetDetail names the earlier block. Keep accountCheckpoint.
    #[wasm_bindgen(js_name = rememberPqAccountAt)]
    pub async fn remember_pq_account_at(&self, trusted_contract: String, owner: String, block: String) -> Result<String> {
        self.inner().remember_pq_account_at(&trusted_contract, &owner, &block).await
    }

    /// Historical copy only. An offline read never establishes current membership.
    #[wasm_bindgen(js_name = readSavedPqAccount)]
    pub async fn read_saved_pq_account(&self, trusted_contract: String, owner: String, handle: String) -> Result<String> {
        self.inner().read_saved_pq_account(&trusted_contract, &owner, &handle).await
    }

    /// Compare the saved account with the current branch and recheck its original detail.
    #[wasm_bindgen(js_name = recheckPqAccount)]
    pub async fn recheck_pq_account(&self, trusted_contract: String, owner: String, handle: String) -> Result<String> {
        self.inner().recheck_pq_account(&trusted_contract, &owner, &handle).await
    }

    /// Compare saved migration receipts with another selected accepting block.
    /// accountHistory.positionMigrationHistory describes individual observations
    /// only. Replace the previous comparison on refresh. Never sum the rows.
    #[wasm_bindgen(js_name = recheckPqAccountAt)]
    pub async fn recheck_pq_account_at(&self, trusted_contract: String, owner: String, handle: String, block: String) -> Result<String> {
        self.inner().recheck_pq_account_at(&trusted_contract, &owner, &handle, &block).await
    }

    /// Compare current authority with one selected block's legacy POSITION receipts.
    #[wasm_bindgen(js_name = observePqAccountAt)]
    pub async fn observe_pq_account_at(&self, trusted_contract: String, owner: String, block: String) -> Result<String> {
        self.inner().observe_pq_account_at(&trusted_contract, &owner, &block).await
    }

    /// Find journal IDs whose inputs are still present after this account's rescan.
    #[wasm_bindgen(js_name = pendingPaymentIds)]
    pub async fn pending_payment_ids(&self) -> Result<Vec<String>> {
        self.inner().pending_payment_ids().await
    }

    /// Recover a signed local SafeJSON backup with its independently saved
    /// SHA-256 (lowercase hex). Does not send. Reconcile via paymentStatus.
    #[wasm_bindgen(js_name = recoverSignedPayment)]
    pub async fn recover_signed_payment(&self, transaction_id: String, json: String, backup_sha256: String) -> Result<String> {
        if transaction_id.len() != 128 {
            return Err(Error::custom("invalid payment transaction ID"));
        }
        let id = transaction_id.parse().map_err(|_| Error::custom("invalid payment transaction ID"))?;
        self.inner().recover_signed_payment(id, &json, &backup_sha256).await
    }

    /// Explicit first submission of a reviewed, never-dispatched native payment.
    /// The digest is signedBorshSha256 from paymentStatus. No signing or fee bump.
    #[wasm_bindgen(js_name = resumeSignedPayment)]
    pub async fn resume_signed_payment(&self, transaction_id: String, digest: String, max_fee_sompi: BigInt) -> Result<String> {
        if transaction_id.len() != 128 || digest.len() != 64 {
            return Err(Error::custom("invalid signed payment review"));
        }
        let id = transaction_id.parse().map_err(|_| Error::custom("invalid payment transaction ID"))?;
        let limit = u64::try_from(max_fee_sompi).map_err(|_| Error::custom("invalid maximum payment fee"))?;
        Ok(self.inner().resume_signed_payment(id, &digest, limit).await?.to_string())
    }

    /// JSON recovery observation for one exact locally submitted transaction.
    /// observedPublication contains the selected block and decimal clocks
    /// for complete history. A missing virtualGeneration is unknown.
    /// transportAttempt describes the saved handoff, including its header
    /// commitment. Missing endpoint evidence and old records return null.
    /// selectedLocation and revokedLocation identify the source block and
    /// zero-based body and accepted-list indices, including coinbase.
    /// acceptingDaa is the block clock. observedDaa is the wallet scan clock.
    /// Older records and incomplete history leave missing locations null.
    /// A matching pending original permanently closes first dispatch.
    /// The response excludes signed bytes and never authorizes another spend.
    #[wasm_bindgen(js_name = paymentStatus)]
    pub async fn payment_status(&self, transaction_id: String) -> Result<String> {
        if transaction_id.len() != 128 || !self.inner().network_matches_processor() {
            return Err(Error::StaleUtxoObservation);
        }
        let id = transaction_id.parse().map_err(|_| Error::custom("invalid payment transaction ID"))?;
        self.processor().payment_status(id).await
    }

    #[wasm_bindgen(js_name = observePalwServiceIncome)]
    pub async fn observe_palw_service_income(
        &self,
        contract: String,
        claim: String,
        recipient: String,
        successor: Option<String>,
    ) -> Result<String> {
        self.inner().observe_palw_service_income(&contract, &claim, &recipient, successor.as_deref()).await
    }

    /// Number of spendable entries available through getMatureRange.
    #[wasm_bindgen(getter, js_name = "matureLength")]
    pub fn mature_length(&self) -> usize {
        self.inner().mature_utxo_size()
    }

    /// Returns pending UTXO entries that are currently managed by the UtxoContext.
    #[wasm_bindgen(js_name = "getPending")]
    pub fn pending(&self) -> Result<UtxoEntryReferenceArrayT> {
        let context = self.context();
        let array = Array::new();
        for (_, entry) in context.pending.iter() {
            array.push(&JsValue::from(entry.clone()));
        }
        Ok(array.unchecked_into())
    }

    /// Current {@link Balance} of the UtxoContext.
    #[wasm_bindgen(getter, js_name = "balance")]
    pub fn balance(&self) -> Option<Balance> {
        self.inner().balance().map(Balance::from)
    }

    /// Current {@link BalanceStrings} of the UtxoContext.
    #[wasm_bindgen(getter, js_name = "balanceStrings")]
    pub fn balance_strings(&self) -> Result<Option<BalanceStrings>> {
        let network_id = self.inner.processor().network_id().ok();
        if let (Some(network_id), Some(balance)) = (network_id, self.inner().balance()) {
            let balance_strings = balance.to_balance_strings(&network_id.into(), None);
            Ok(Some(BalanceStrings::from(balance_strings)))
        } else {
            Ok(None)
        }
    }
}

impl From<native::UtxoContext> for UtxoContext {
    fn from(inner: native::UtxoContext) -> Self {
        Self { inner }
    }
}

impl From<UtxoContext> for native::UtxoContext {
    fn from(utxo_context: UtxoContext) -> Self {
        utxo_context.inner
    }
}

impl TryCastFromJs for UtxoContext {
    type Error = Error;
    fn try_cast_from<'a, R>(value: &'a R) -> Result<Cast<'a, Self>, Self::Error>
    where
        R: AsRef<JsValue> + 'a,
    {
        Ok(Self::try_ref_from_js_value_as_cast(value)?)
    }
}

pub struct UtxoContextCreateArgs {
    processor: UtxoProcessor,
    binding: UtxoContextBinding,
}

impl TryFrom<IUtxoContextArgs> for UtxoContextCreateArgs {
    type Error = Error;
    fn try_from(value: IUtxoContextArgs) -> std::result::Result<Self, Self::Error> {
        if let Some(object) = Object::try_from(&value) {
            let processor = object.cast_into::<UtxoProcessor>("processor")?;

            let binding = if let Some(id) = object.try_cast_into::<Hash>("id")? {
                UtxoContextBinding::Id(UtxoContextId::new(id))
            } else {
                UtxoContextBinding::default()
            };

            Ok(UtxoContextCreateArgs { binding, processor })
        } else {
            Err(Error::custom("UtxoProcessor: supplied value must be an object"))
        }
    }
}
