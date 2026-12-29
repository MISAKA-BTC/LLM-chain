//!
//! Tools for interfacing wallet accounts with PSKBs.
//! (Partial Signed Kaspa Transaction Bundles).
//!

use super::PaymentSession;
pub use crate::error::Error;
use crate::imports::*;
use crate::tx::PaymentOutput;
use crate::tx::PaymentOutputs;
use futures::stream;
use kaspa_bip32::{DerivationPath, KeyFingerprint, PrivateKey};
use kaspa_consensus_client::UtxoEntry as ClientUTXO;
use kaspa_consensus_core::hashing::sighash::{SigHashReusedValuesUnsync, calc_schnorr_signature_hash};
use kaspa_consensus_core::tx::VerifiableTransaction;
use kaspa_consensus_core::tx::{TransactionInput, UtxoEntry};
use kaspa_txscript::extract_script_pub_key_address;
use kaspa_txscript::opcodes::codes::OpData65;
use kaspa_txscript::script_builder::ScriptBuilder;
use kaspa_wallet_core::tx::{Generator, GeneratorSettings, PaymentDestination, PendingTransaction};
pub use kaspa_wallet_pskt::bundle::Bundle;
use kaspa_wallet_pskt::bundle::{script_sig_to_address, unlock_utxo_outputs_as_batch_transaction_pskb};
use kaspa_wallet_pskt::prelude::KeySource;
use kaspa_wallet_pskt::prelude::lock_script_sig_templating_bytes;
use kaspa_wallet_pskt::prelude::{Finalizer, Inner, SignInputOk, Signature, Signer};
pub use kaspa_wallet_pskt::pskt::{Creator, PSKT};
use secp256k1::schnorr;
use secp256k1::{Message, PublicKey};

struct PSKBSignerInner {
    keydata: PrvKeyData,
    account: Arc<dyn Account>,
    payment_secret: Option<Secret>,
    keys: Mutex<AHashMap<Address, [u8; 32]>>,
}

impl Drop for PSKBSignerInner {
    fn drop(&mut self) {
        // A lock conflict midway through a bundle must also clear derived keys.
        for key in self.keys.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner()).values_mut() {
            key.zeroize();
        }
    }
}

impl PaymentSession {
    pub(super) fn for_bundle(context: &UtxoContext, network: NetworkId) -> Result<Option<Self>> {
        if !crate::utxo::palw_locks::requires_palw_locks(network) {
            return Ok(None);
        }
        let session = Self::new(context)?;
        if session.network != network {
            return Err(Error::UtxoContextNetworkMismatch);
        }
        Ok(Some(session))
    }

    pub(super) async fn check_bundle(&self, bundle: &Bundle) -> Result<()> {
        // Keep borrowed PSKT iterators out of the Send future across the lock refresh.
        let points = bundle.iter().flat_map(|row| row.inputs.iter().map(|input| input.previous_outpoint)).collect::<Vec<_>>();
        self.check_inputs(points).await
    }
}

pub struct PSKBSigner {
    inner: Arc<PSKBSignerInner>,
    session: Option<PaymentSession>,
}

impl PSKBSigner {
    pub fn new(account: Arc<dyn Account>, keydata: PrvKeyData, payment_secret: Option<Secret>) -> Self {
        // Keep the low-level signer usable for explicitly offline bundles.
        let inner = Arc::new(PSKBSignerInner { keydata, account, payment_secret, keys: Mutex::new(AHashMap::new()) });
        Self { inner, session: None }
    }

    pub(super) fn with_session(mut self, session: Option<PaymentSession>) -> Self {
        self.session = session;
        self
    }

    pub fn ingest(&self, addresses: &[Address]) -> Result<()> {
        let mut keys = self.inner.keys.lock()?;

        // Skip addresses that are already present in the key map.
        let addresses = addresses.iter().filter(|a| !keys.contains_key(a)).collect::<Vec<_>>();
        if !addresses.is_empty() {
            // let account = self.inner.account.clone().as_derivation_capable().expect("expecting derivation capable account");
            // let (receive, change) = account.derivation().addresses_indexes(&addresses)?;
            // let private_keys = account.create_private_keys(&self.inner.keydata, &self.inner.payment_secret, &receive, &change)?;
            let private_keys = self.inner.account.clone().create_address_private_keys(
                &self.inner.keydata,
                &self.inner.payment_secret,
                addresses.as_slice(),
            )?;
            for (address, private_key) in private_keys {
                keys.insert(address.clone(), private_key.to_bytes());
            }
        }
        Ok(())
    }

    fn public_key(&self, for_address: &Address) -> Result<PublicKey> {
        let keys = self.inner.keys.lock()?;
        match keys.get(for_address) {
            Some(private_key) => {
                let kp = secp256k1::Keypair::from_seckey_slice(secp256k1::SECP256K1, private_key)?;
                Ok(kp.public_key())
            }
            None => Err(Error::from("PSKBSigner address coverage error")),
        }
    }

    fn sign_schnorr(&self, for_address: &Address, message: Message) -> Result<schnorr::Signature> {
        let keys = self.inner.keys.lock()?;
        match keys.get(for_address) {
            Some(private_key) => {
                let schnorr_key = secp256k1::Keypair::from_seckey_slice(secp256k1::SECP256K1, private_key)?;
                Ok(schnorr_key.sign_schnorr(message))
            }
            None => Err(Error::from("PSKBSigner address coverage error")),
        }
    }
}

pub struct PSKTGenerator {
    generator: Generator,
    signer: Arc<PSKBSigner>,
    prefix: Prefix,
}

impl PSKTGenerator {
    pub fn new(generator: Generator, signer: Arc<PSKBSigner>, prefix: Prefix) -> Self {
        Self { generator, signer, prefix }
    }

    pub fn stream(&self) -> impl Stream<Item = Result<PSKT<Signer>, Error>> {
        PSKTStream::new(self.generator.clone(), self.signer.clone(), self.prefix)
    }
}

struct PSKTStream {
    generator_stream: Pin<Box<dyn Stream<Item = Result<PendingTransaction, Error>> + Send>>,
    signer: Arc<PSKBSigner>,
    prefix: Prefix,
}

impl PSKTStream {
    fn new(generator: Generator, signer: Arc<PSKBSigner>, prefix: Prefix) -> Self {
        let generator_stream = generator.stream().map_err(Error::from);
        Self { generator_stream: Box::pin(generator_stream), signer, prefix }
    }
}

impl Stream for PSKTStream {
    type Item = Result<PSKT<Signer>, Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.as_ref();

        let _prefix = this.prefix;
        let _signer = this.signer.clone();

        match self.get_mut().generator_stream.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(pending_tx))) => {
                let pskt = convert_pending_tx_to_pskt(pending_tx);
                Poll::Ready(Some(pskt))
            }
            Poll::Ready(Some(Err(e))) => Poll::Ready(Some(Err(e))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

fn convert_pending_tx_to_pskt(pending_tx: PendingTransaction) -> Result<PSKT<Signer>, Error> {
    let signable_tx = pending_tx.signable_transaction();
    let verifiable_tx = signable_tx.as_verifiable();
    let populated_inputs: Vec<(&TransactionInput, &UtxoEntry)> = verifiable_tx.populated_inputs().collect();
    let pskt_inner = Inner::try_from((pending_tx.transaction(), populated_inputs.to_owned()))?;
    Ok(PSKT::<Signer>::from(pskt_inner))
}

pub async fn bundle_from_pskt_generator(generator: PSKTGenerator) -> Result<Bundle, Error> {
    let mut bundle: Bundle = Bundle::new();
    let mut stream = generator.stream();

    while let Some(pskt_result) = stream.next().await {
        match pskt_result {
            Ok(pskt) => bundle.add_pskt(pskt),
            Err(e) => return Err(e),
        }
    }

    Ok(bundle)
}
// The PSKT converter uses a compact entries vector. Reject incomplete rows
// before it could associate a later UTXO with a different input position.
fn payment_totals(row: &Inner) -> Result<(u64, u64), Error> {
    let bad = || Error::PendingTransactionFromPSKTError("incomplete or inconsistent PSKT payment".into());
    if row.inputs.is_empty() || row.outputs.is_empty() {
        return Err(bad());
    }
    let mut seen = std::collections::HashSet::new();
    let mut inputs = 0u64;
    for input in &row.inputs {
        let entry = input.utxo_entry.as_ref().ok_or_else(bad)?;
        if !seen.insert(input.previous_outpoint) {
            return Err(bad());
        }
        inputs = inputs.checked_add(entry.amount).ok_or_else(bad)?;
    }
    let outputs = row.outputs.iter().try_fold(0u64, |sum, output| sum.checked_add(output.amount)).ok_or_else(bad)?;
    if outputs > inputs {
        return Err(bad());
    }
    Ok((inputs, outputs))
}

pub(super) fn check_broadcast_bundle(bundle: &Bundle) -> Result<(), Error> {
    let mut seen = std::collections::HashSet::new();
    for row in bundle.iter() {
        payment_totals(row)?;
        for input in &row.inputs {
            if !seen.insert(input.previous_outpoint) {
                return Err(Error::PendingTransactionFromPSKTError("duplicate spend across PSKT payments".into()));
            }
        }
    }
    if seen.is_empty() {
        return Err(Error::PendingTransactionFromPSKTError("empty payment bundle".into()));
    }
    Ok(())
}

pub async fn pskb_signer_for_address(
    bundle: &Bundle,
    signer: Arc<PSKBSigner>,
    network_id: NetworkId,
    sign_for_address: Option<&Address>,
    derivation_path: Option<DerivationPath>,
    key_fingerprint: Option<KeyFingerprint>,
) -> Result<Bundle, Error> {
    let mut signed_bundle = Bundle::new();
    if let Some(session) = &signer.session {
        if session.network != network_id {
            return Err(Error::UtxoContextNetworkMismatch);
        }
        session.check_bundle(bundle).await?;
    }

    // Validate every row before touching the signer. Preserve positional
    // alignment even if an unsupported script occurs before a valid input.
    let mut addresses_per_pskt = Vec::<Vec<Address>>::new();
    for row in bundle.iter() {
        payment_totals(row)?;
        if let Some(address) = sign_for_address {
            addresses_per_pskt.push(vec![address.clone()]);
        } else {
            let mut addresses = Vec::with_capacity(row.inputs.len());
            for input in &row.inputs {
                let entry = input.utxo_entry.as_ref().ok_or_else(|| Error::PendingTransactionFromPSKTError("missing UTXO".into()))?;
                addresses.push(extract_script_pub_key_address(&entry.script_public_key, network_id.into())?);
            }
            addresses_per_pskt.push(addresses);
        }
    }

    // Prepare the signer with all unique addresses
    let all_addresses: Vec<Address> = addresses_per_pskt.iter().flat_map(|addresses| addresses.iter().cloned()).collect();
    signer.ingest(all_addresses.as_slice())?;

    // in case of keypair account, we don't have a derivation path,
    // so we need to skip the key source
    let mut key_source = None;
    if let Some(key_fingerprint) = key_fingerprint
        && let Some(derivation_path) = derivation_path
    {
        key_source = Some(KeySource { key_fingerprint, derivation_path: derivation_path.clone() });
    }

    // Process each PSKT in the bundle
    for (pskt_idx, pskt_inner) in bundle.iter().cloned().enumerate() {
        // Preparation can take time and earlier signatures are not a lease.
        if let Some(session) = &signer.session {
            let points = pskt_inner.inputs.iter().map(|input| input.previous_outpoint).collect::<Vec<_>>();
            session.check_inputs(points).await?;
        }
        let pskt: PSKT<Signer> = PSKT::from(pskt_inner);
        let current_addresses = &addresses_per_pskt[pskt_idx];

        // Create new reused values for each PSKT
        let reused_values = SigHashReusedValuesUnsync::new();

        let sign = |signer_pskt: PSKT<Signer>| -> Result<PSKT<Signer>, Error> {
            signer_pskt
                .pass_signature_sync(|tx, sighash| -> Result<Vec<SignInputOk>, String> {
                    tx.tx
                        .inputs
                        .iter()
                        .enumerate()
                        .map(|(input_idx, _input)| {
                            let hash = calc_schnorr_signature_hash(&tx.as_verifiable(), input_idx, sighash[input_idx], &reused_values);
                            let msg = secp256k1::Message::from_digest_slice(hash.as_bytes().as_slice()).map_err(|e| e.to_string())?;

                            // Get the appropriate address for this input
                            let address = if let Some(sign_addr) = sign_for_address {
                                sign_addr
                            } else {
                                current_addresses.get(input_idx).ok_or_else(|| format!("No address found for input {}", input_idx))?
                            };

                            let pub_key = signer.public_key(address).map_err(|e| format!("Failed to get public key: {}", e))?;

                            let signature = signer.sign_schnorr(address, msg).map_err(|e| format!("Failed to sign: {}", e))?;

                            Ok(SignInputOk { signature: Signature::Schnorr(signature), pub_key, key_source: key_source.clone() })
                        })
                        .collect()
                })
                .map_err(Error::from)
        };

        let signed_pskt = sign(pskt)?;
        signed_bundle.add_pskt(signed_pskt);
    }

    if let Some(session) = &signer.session {
        // Withhold the entire result if an earlier input is now reserved.
        session.check_bundle(&signed_bundle).await?;
    }
    Ok(signed_bundle)
}

fn finalize_scripts(pskt: PSKT<Finalizer>, include_signatures: bool) -> Result<PSKT<Finalizer>, Error> {
    payment_totals(&pskt)?;
    pskt.finalize_sync(|inner: &Inner| -> Result<Vec<Vec<u8>>, String> {
        let mut scripts = Vec::with_capacity(inner.inputs.len());
        for input in &inner.inputs {
            let mut bytes = Vec::new();
            if include_signatures {
                for (_, signature) in input.partial_sigs.clone() {
                    bytes.push(OpData65);
                    bytes.extend(signature.into_bytes());
                    bytes.push(input.sighash_type.to_u8());
                }
            }
            if let Some(redeem) = &input.redeem_script {
                let mut builder = ScriptBuilder::new();
                builder.add_data(redeem.as_slice()).map_err(|e| e.to_string())?;
                bytes.extend_from_slice(builder.drain().as_slice());
            }
            scripts.push(bytes);
        }
        Ok(scripts)
    }).map_err(|e| Error::from(e.to_string()))
}

pub fn finalize_pskt_one_or_more_sig_and_redeem_script(pskt: PSKT<Finalizer>) -> Result<PSKT<Finalizer>, Error> {
    finalize_scripts(pskt, true)
}

pub fn finalize_pskt_no_sig_and_redeem_script(pskt: PSKT<Finalizer>) -> Result<PSKT<Finalizer>, Error> {
    finalize_scripts(pskt, false)
}

pub fn bundle_to_finalizer_stream(bundle: &Bundle) -> impl Stream<Item = Result<PSKT<Finalizer>, Error>> + Send {
    stream::iter(bundle.iter().cloned().collect::<Vec<_>>()).map(move |pskt_inner| {
        let pskt: PSKT<Creator> = PSKT::from(pskt_inner);
        let pskt_finalizer = pskt.constructor().updater().signer().finalizer();
        finalize_pskt_one_or_more_sig_and_redeem_script(pskt_finalizer)
    })
}

pub fn pskt_to_pending_transaction(
    finalized_pskt: PSKT<Finalizer>,
    network_id: NetworkId,
    change_address: Address,
    source_utxo_context: Option<UtxoContext>,
) -> Result<PendingTransaction, Error> {
    let inner_pskt = finalized_pskt.deref();
    let (aggregate_input_value, aggregate_output_value) = payment_totals(inner_pskt)?;
    let mut utxo_entries_ref = Vec::with_capacity(inner_pskt.inputs.len());
    for input in &inner_pskt.inputs {
        let ue = input.utxo_entry.as_ref().ok_or_else(|| Error::PendingTransactionFromPSKTError("missing UTXO".into()))?;
        utxo_entries_ref.push(UtxoEntryReference {
            utxo: Arc::new(ClientUTXO {
                address: Some(extract_script_pub_key_address(&ue.script_public_key, network_id.into())?),
                amount: ue.amount,
                outpoint: input.previous_outpoint.into(),
                script_public_key: ue.script_public_key.clone(),
                block_daa_score: ue.block_daa_score,
                is_coinbase: ue.is_coinbase,
            }),
        });
    }
    let signed_tx = match finalized_pskt.extractor() {
        Ok(extractor) => match extractor.extract_tx(&network_id.into()) {
            Ok(tx) => tx.tx,
            Err(e) => return Err(Error::PendingTransactionFromPSKTError(e.to_string())),
        },
        Err(e) => return Err(Error::PendingTransactionFromPSKTError(e.to_string())),
    };
    let output: &Vec<kaspa_consensus_core::tx::TransactionOutput> = &signed_tx.outputs;
    if output.is_empty() {
        return Err(Error::Custom("0 outputs pskt is not supported".to_string()));
        // todo support 0 outputs
    }
    let recipient = extract_script_pub_key_address(&output[0].script_public_key, network_id.into())?;
    let fee_u: u64 = 0;

    let utxo_iterator: Box<dyn Iterator<Item = UtxoEntryReference> + Send + Sync + 'static> =
        Box::new(utxo_entries_ref.clone().into_iter());

    let final_transaction_destination = PaymentDestination::PaymentOutputs(PaymentOutputs::from((recipient, output[0].value)));

    let settings = GeneratorSettings {
        network_id,
        multiplexer: None,
        sig_op_count: 1,
        minimum_signatures: 1,
        change_address: change_address.clone(),
        utxo_iterator,
        priority_utxo_entries: None,
        source_utxo_context,
        destination_utxo_context: None,
        fee_rate: None,
        final_transaction_priority_fee: fee_u.into(),
        final_transaction_destination,
        final_transaction_payload: None,
    };

    // Create the Generator
    let generator = Generator::try_new(settings, None, None)?;

    let mass = signed_tx.mass();
    let fees = aggregate_input_value - aggregate_output_value;

    let (change_output_index, change_output_value) = output
        .iter()
        .enumerate()
        .find_map(|(idx, output)| {
            if let Ok(address) = extract_script_pub_key_address(&output.script_public_key, change_address.prefix) {
                if address == change_address { Some((Some(idx), output.value)) } else { None }
            } else {
                None
            }
        })
        .unwrap_or((None, 0));

    let addresses = utxo_entries_ref.iter().filter_map(|a| a.address()).collect();
    let pending_tx = PendingTransaction::try_new(
        &generator,
        signed_tx,
        utxo_entries_ref,
        addresses,
        Some(aggregate_output_value),
        change_output_index,
        change_output_value,
        aggregate_input_value,
        aggregate_output_value,
        1,
        mass,
        fees,
        kaspa_wallet_core::tx::DataKind::Final,
    )?;

    Ok(pending_tx)
}

// Allow creation of atomic commit reveal operation with two
// different parameters sets.
pub enum CommitRevealBatchKind {
    Manual { hop_payment: PaymentDestination, destination_payment: PaymentDestination },
    Parameterized { address: Address, commit_amount_sompi: u64 },
}

struct BundleCommitRevealConfig {
    pub address_commit: Address,
    pub addresses_reveal: Vec<Address>,
    pub commit_destination: PaymentDestination,
    pub redeem_script: Vec<u8>,
    pub payment_outputs: PaymentOutputs,
}

fn reveal_amount(amount: u64, fee: u64) -> Result<u64, Error> {
    amount.checked_sub(fee).filter(|n| *n > 0).ok_or(Error::CommitRevealInvalidPaymentDestination)
}

// An intermediate consolidation can precede the payment, and its first
// output is not the commit. Match the exact address script and value.
fn commit_output(
    outputs: &[kaspa_consensus_core::tx::TransactionOutput],
    script: &kaspa_consensus_core::tx::ScriptPublicKey,
    amount: u64,
) -> Result<u32, Error> {
    let mut matches = outputs.iter().enumerate()
        .filter(|(_, output)| output.value == amount && &output.script_public_key == script);
    let (index, _) = matches.next().ok_or(Error::CommitTransactionIdExtractionError)?;
    if matches.next().is_some() {
        return Err(Error::CommitTransactionIdExtractionError);
    }
    u32::try_from(index).map_err(|_| Error::CommitTransactionIdExtractionError)
}

// Create the signed commit and reveal in dependency order.
pub async fn commit_reveal_batch_bundle(
    batch_config: CommitRevealBatchKind,
    reveal_fee_sompi: u64,
    script_sig: Vec<u8>,
    payload: Option<Vec<u8>>,
    fee_rate: Option<f64>,
    account: Arc<dyn Account>,
    wallet_secret: Secret,
    payment_secret: Option<Secret>,
    abortable: &Abortable,
) -> Result<Bundle, Error> {
    let network_id = account.wallet().clone().network_id()?;

    // Configure atomic batch of commit reveal transactions
    let conf: BundleCommitRevealConfig = match batch_config {
        CommitRevealBatchKind::Manual { hop_payment, destination_payment } => {
            let addr_commit = match hop_payment.clone() {
                PaymentDestination::Change => Err(Error::CommitRevealInvalidPaymentDestination),
                PaymentDestination::PaymentOutputs(payment_outputs) => {
                    payment_outputs.outputs.first().map(|out| out.address.clone()).ok_or(Error::CommitRevealEmptyPaymentOutputs)
                }
            }?;

            let (addresses, payment_outputs) = match destination_payment {
                PaymentDestination::Change => Err(Error::CommitRevealInvalidPaymentDestination),
                PaymentDestination::PaymentOutputs(payment_outputs) => {
                    Ok((payment_outputs.outputs.iter().map(|out| out.address.clone()).collect(), payment_outputs))
                }
            }?;

            BundleCommitRevealConfig {
                address_commit: addr_commit,
                addresses_reveal: addresses,
                commit_destination: hop_payment,
                redeem_script: script_sig,
                payment_outputs,
            }
        }
        CommitRevealBatchKind::Parameterized { address, commit_amount_sompi } => {
            let redeem_script = lock_script_sig_templating_bytes(script_sig.to_vec(), Some(&address.payload))
                .map_err(|_| Error::RevealRedeemScriptTemplateError)?;

            let lock_address = script_sig_to_address(&redeem_script, network_id.into())?;

            let amt_reveal = reveal_amount(commit_amount_sompi, reveal_fee_sompi)?;

            BundleCommitRevealConfig {
                address_commit: lock_address.clone(),
                addresses_reveal: vec![address.clone()],
                commit_destination: PaymentDestination::from(PaymentOutput::new(lock_address, commit_amount_sompi)),
                redeem_script,
                payment_outputs: PaymentOutputs { outputs: vec![PaymentOutput::new(address.clone(), amt_reveal)] },
            }
        }
    };

    // The reveal spends one specific output. Other recipients of the
    // commit transaction do not contribute to this input.
    let PaymentDestination::PaymentOutputs(hop) = &conf.commit_destination else {
        return Err(Error::CommitRevealInvalidPaymentDestination);
    };
    let commit_amount = hop.outputs.first().ok_or(Error::CommitRevealEmptyPaymentOutputs)?.amount;
    let reveal_total = conf.payment_outputs.iter().try_fold(0u64, |sum, out| sum.checked_add(out.amount));
    if reveal_total != Some(reveal_amount(commit_amount, reveal_fee_sompi)?)
        || hop.iter().try_fold(0u64, |sum, out| sum.checked_add(out.amount)).is_none()
    {
        return Err(Error::CommitRevealInvalidPaymentDestination);
    }

    // Generate commit transaction
    let session = PaymentSession::for_bundle(account.utxo_context(), network_id)?;
    if let Some(session) = &session {
        session.refresh().await?;
    }
    let settings = GeneratorSettings::try_new_with_account(
        account.clone().as_dyn_arc(),
        conf.commit_destination.clone(),
        fee_rate.or(Some(1.0)),
        0u64.into(),
        payload,
    )
    .map_err(|e| Error::PSKTGenerationError(e.to_string()))?;

    let signer = Arc::new(PSKBSigner::new(
        account.clone().as_dyn_arc(),
        account.prv_key_data(wallet_secret.clone()).await?,
        payment_secret.clone(),
    ));

    let generator = Generator::try_new(settings, None, Some(abortable)).map_err(|e| Error::PSKTGenerationError(e.to_string()))?;

    let pskt_generator = PSKTGenerator::new(generator, signer, account.wallet().address_prefix()?);

    let bundle_commit = bundle_from_pskt_generator(pskt_generator).await.map_err(|e| Error::PSKTGenerationError(e.to_string()))?;

    // Generate reveal transaction
    let bundle_unlock = unlock_utxo_outputs_as_batch_transaction_pskb(
        commit_amount,
        &conf.address_commit,
        &conf.redeem_script,
        conf.payment_outputs.outputs.into_iter().map(|i| (i.address.clone(), i.amount)).collect(),
    )
    .map_err(|e| Error::PSKTGenerationError(e.to_string()))?;

    // Sign and finalize commit transaction
    if let Some(session) = &session {
        session.ensure_current()?;
    }
    let (mut merge_bundle, commit_outpoint) = {
        let signed_pskb = account
            .clone()
            .pskb_sign(&bundle_commit, wallet_secret.clone(), payment_secret.clone(), None)
            .await
            .map_err(|_| Error::CommitTransactionSigningError)?;

        let merge_bundle = Bundle::deserialize(&signed_pskb.serialize()?).map_err(|_| Error::CommitRevealBundleMergeError)?;

        let commit = signed_pskb.iter().last().ok_or(Error::CommitTransactionIdExtractionError)?;
        let pskt: PSKT<Signer> = PSKT::<Signer>::from(commit.clone());
        let finalizer = pskt.finalizer();

        let pskt_finalizer = finalize_pskt_one_or_more_sig_and_redeem_script(finalizer).map_err(|_| Error::PSKTFinalizationError)?;

        let payment = pskt_to_pending_transaction(
            pskt_finalizer.clone(),
            network_id,
            account.change_address()?,
            account.utxo_context().clone().into(),
        )
        .map_err(|_| Error::CommitTransactionIdExtractionError)?;
        let script = kaspa_txscript::pay_to_address_script(&conf.address_commit);
        let index = commit_output(&payment.transaction().outputs, &script, commit_amount)?;
        (merge_bundle, kaspa_consensus_core::tx::TransactionOutpoint::new(payment.id(), index))
    };

    let mut unorphaned_bundle_unlock = bundle_unlock;
    let [reveal] = unorphaned_bundle_unlock.0.as_mut_slice() else {
        return Err(Error::CommitRevealBundleMergeError);
    };
    let [funding] = reveal.inputs.as_mut_slice() else {
        return Err(Error::CommitRevealBundleMergeError);
    };
    funding.previous_outpoint = commit_outpoint;

    // Try signing with each reveal address
    for reveal_address in &conf.addresses_reveal {
        if let Some(session) = &session {
            session.check_bundle(&merge_bundle).await?;
            session.check_bundle(&unorphaned_bundle_unlock).await?;
        }
        if let Ok(signed_pskb) = account
            .clone()
            .pskb_sign(&unorphaned_bundle_unlock, wallet_secret.clone(), payment_secret.clone(), Some(reveal_address))
            .await
        {
            merge_bundle.merge(signed_pskb);
            if let Some(session) = &session {
                session.check_bundle(&merge_bundle).await?;
            }
            return Ok(merge_bundle);
        }
    }

    Err(Error::NoQualifiedRevealSignerFound)
}

#[cfg(test)]
mod payment_tests {
    use super::*;
    use kaspa_consensus_core::tx::{ScriptPublicKey, TransactionOutpoint, TransactionOutput};
    use kaspa_wallet_pskt::prelude::{Input, Output};

    fn row(n: u32) -> Inner {
        let input = Input {
            previous_outpoint: TransactionOutpoint::new(TransactionId::from_u64_word(24), n),
            utxo_entry: Some(UtxoEntry::new(7, ScriptPublicKey::default(), 3, false)),
            ..Default::default()
        };
        Inner { inputs: vec![input], outputs: vec![Output { amount: 6, ..Default::default() }], ..Default::default() }
    }

    #[test]
    fn invalid_later_pskt_withholds_the_whole_broadcast() {
        let mut bundle = Bundle::new();
        assert!(check_broadcast_bundle(&bundle).is_err());
        bundle.add_inner(row(0));
        bundle.add_inner(row(1));
        check_broadcast_bundle(&bundle).unwrap();
        bundle.add_inner(row(0));
        assert!(check_broadcast_bundle(&bundle).is_err());
        bundle.0[2] = row(2);
        bundle.0[2].inputs[0].utxo_entry = None;
        assert!(check_broadcast_bundle(&bundle).is_err());
    }

    #[test]
    fn checked_payment_values_reject_missing_and_overflowing_amounts() {
        let mut tx = row(0);
        assert_eq!(payment_totals(&tx).unwrap(), (7, 6));
        tx.outputs[0].amount = 8;
        assert!(payment_totals(&tx).is_err());
        tx.outputs.push(Output { amount: u64::MAX, ..Default::default() });
        assert!(payment_totals(&tx).is_err());
        tx.outputs.pop();
        tx.inputs.push(row(1).inputs.pop().unwrap());
        tx.inputs[0].utxo_entry.as_mut().unwrap().amount = u64::MAX;
        assert!(payment_totals(&tx).is_err());
    }

    #[test]
    fn reveal_requires_one_matching_commit_output_and_a_funded_fee() {
        let script = ScriptPublicKey::default();
        let output = |amount| TransactionOutput::new(amount, script.clone());
        assert_eq!(commit_output(&[output(3), output(7)], &script, 7).unwrap(), 1);
        assert!(commit_output(&[output(7), output(7)], &script, 7).is_err());
        assert!(commit_output(&[output(3)], &script, 7).is_err());
        assert!(reveal_amount(7, 8).is_err());
        assert!(reveal_amount(7, 7).is_err());
        assert_eq!(reveal_amount(7, 2).unwrap(), 5);
    }
}
