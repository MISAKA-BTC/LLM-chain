//! Fee pricing and signing shared by resident PALW services and private holders.
use super::*;
mod court;
pub use court::{CourtCoin, PreparedCourtPayment};
use kaspa_consensus_core::{config::Config, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};

/// Spend the holder's named fee input and return its change to the same key.
pub fn fund_holder_carrier(
    config: &Config,
    payer_key: &ml_dsa_87::MLDSA87KeyPair,
    point: TransactionOutpoint,
    entry: &UtxoEntry,
    packet: Vec<u8>,
    cap: u64,
) -> Result<Transaction, String> {
    fund_holder_carrier_at_least(config, payer_key, point, entry, packet, cap, 0)
}

/// Price a separately approved native admission minimum and the ordinary relay fee
/// against the same named payer cap.
pub fn fund_holder_carrier_at_least(
    config: &Config, payer_key: &ml_dsa_87::MLDSA87KeyPair, point:TransactionOutpoint,
    entry:&UtxoEntry, packet:Vec<u8>, cap:u64, minimum:u64,
)->Result<Transaction,String>{
    let payer = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
        &kaspa_hashes::blake2b_512_address_payload(payer_key.verification_key.as_ref()).as_bytes(),
    );
    if entry.script_public_key != payer {
        return Err("TB1 Ready funding does not belong to configured payer".into());
    }
    let quote = quote_holder_carrier(config, point, entry, &packet, cap, minimum)?;
    let minimum = quote.fee_sompi;
    let tx = signed_carrier(config, payer_key, packet, SUBNETWORK_ID_PALW_LIFECYCLE.clone(), 0, &[], point, entry, None, None, minimum)?;
    let fee = entry.amount.checked_sub(tx.outputs[0].value).ok_or("invalid Ready change")?;
    if fee > cap {
        return Err("TB1 Ready relay fee exceeds authorized cap".into());
    }
    Ok(tx)
}

/// An unsigned native envelope quote. No key material or signature journal is used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CarrierFeeQuote {
    pub fee_sompi: u64,
    pub change_sompi: u64,
    pub compute_mass: u64,
    pub transient_mass: u64,
    pub storage_mass: u64,
}

#[derive(Debug)]
enum PricingError {
    InsufficientInput { amount: u64, fee: u64, locked: u64 },
    AboveCap { fee: u64, cap: u64 },
    Invalid(String),
}

impl From<&str> for PricingError {
    fn from(message: &str) -> Self { Self::Invalid(message.to_owned()) }
}

impl From<PricingError> for String {
    fn from(error: PricingError) -> Self {
        match error {
            PricingError::InsufficientInput { amount, fee, locked } => format!(
                "funding UTXO holds {amount} sompi; this carrier needs {fee} fee + {locked} locked — fund the address again"
            ),
            PricingError::AboveCap { fee, cap } => format!(
                "carrier requires {fee} sompi, above authorized cap {cap}; no signature was made"
            ),
            PricingError::Invalid(message) => message,
        }
    }
}

fn price_holder_carrier(
    config: &Config, point: TransactionOutpoint, entry: &UtxoEntry, packet: Vec<u8>, cap: u64, minimum: u64,
) -> Result<(MutableTransaction<Transaction>, CarrierFeeQuote), PricingError> {
    let minimum = minimum.max(kaspa_consensus_core::palw_tb1::split_filing::minimum_fee(&packet).unwrap_or(0));
    let priced = unsigned_carrier(config, packet, SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
        0, &[], point, entry, None, None, minimum)?;
    if priced.1.fee_sompi > cap {
        return Err(PricingError::AboveCap { fee: priced.1.fee_sompi, cap });
    }
    Ok(priced)
}

pub fn quote_holder_carrier(
    config: &Config, point: TransactionOutpoint, entry: &UtxoEntry, packet: &[u8], cap: u64, minimum: u64,
) -> Result<CarrierFeeQuote, String> {
    let (_, quote) = price_holder_carrier(config, point, entry, packet.to_vec(), cap, minimum)?;
    Ok(quote)
}

/// Price the fixed-width common Consistent envelope before a cut exists.
/// Only costs leave this function. The sizing buffer cannot be signed or
/// forwarded and the real packet must be priced again at payment.
pub fn quote_consistency_fee(
    config: &Config, public_key: &ml_dsa_87::MLDSA87VerificationKey,
    point: TransactionOutpoint, entry: &UtxoEntry, cap: u64,
) -> Result<(CarrierFeeQuote, u64), String> {
    use kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::fees::consistency::PACKET_BYTES;
    if kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key)
        != Some(blake2b_512_address_payload(public_key.as_slice())) {
        return Err("Consistent fee input belongs to another payer".into());
    }
    let (shape, quote) = price_holder_carrier(config, point, entry, vec![0; PACKET_BYTES], cap, 0)?;
    let width = borsh::to_vec(&shape.tx).map_err(|e| e.to_string())?.len() as u64;
    Ok((quote, width))
}

/// Price a candidate without signing. Only a fee above the cap or an input
/// unable to pay the fee and leave positive change permits trying another coin.
pub fn try_quote_holder_carrier(
    config: &Config, point: TransactionOutpoint, entry: &UtxoEntry, packet: &[u8], cap: u64,
) -> Result<Option<CarrierFeeQuote>, String> {
    match price_holder_carrier(config, point, entry, packet.to_vec(), cap, 0) {
        Ok((_, quote)) => Ok(Some(quote)),
        Err(PricingError::InsufficientInput { .. } | PricingError::AboveCap { .. }) => Ok(None),
        Err(PricingError::Invalid(message)) => Err(message),
    }
}

/// An exact unsigned carrier. Preparing this value never uses a signing key.
/// A durable caller records its intent before calling sign, and validates
/// recovered bytes against this envelope instead of signing a second time.
pub struct PreparedFeeCarrier {
    unsigned: MutableTransaction<Transaction>,
    public_key: ml_dsa_87::MLDSA87VerificationKey,
}

impl PreparedFeeCarrier {
    pub fn unsigned_transaction(&self) -> &Transaction { &self.unsigned.tx }

    pub fn sign(&self, key: &ml_dsa_87::MLDSA87KeyPair) -> Result<Transaction, String> {
        if key.verification_key.as_slice() != self.public_key.as_slice() {
            return Err("prepared carrier signer changed".into());
        }
        self.sign_inputs(|_| key)
    }

    fn sign_inputs<'a>(&self, key_at: impl Fn(usize) -> &'a ml_dsa_87::MLDSA87KeyPair) -> Result<Transaction, String> {
        let reused = Mldsa87SigHashReusedValuesUnsync::new();
        let mut tx = self.unsigned.tx.clone();
        for (i, input) in tx.inputs.iter_mut().enumerate() {
            let key = key_at(i);
            let digest = calc_mldsa87_signature_hash(&self.unsigned.as_verifiable(), i, SIG_HASH_ALL, &reused);
            let mut signature = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key, digest.as_byte_slice(), MLDSA87_TX_CONTEXT, [0; 32])
                .map_err(|e| format!("prepared carrier signing: {e:?}"))?.as_ref().to_vec();
            signature.push(SIG_HASH_ALL.to_u8());
            input.signature_script = carrier_signature_script(&signature, key.verification_key.as_slice())?;
        }
        tx.finalize();
        Ok(tx)
    }

    /// Check both the exact authorized unsigned envelope and every stored
    /// ML-DSA-87 signature. Corrupt bytes never authorize another signature.
    pub fn verify_signed(&self, signed: &Transaction) -> Result<(), String> {
        self.verify_inputs(signed, |_| &self.public_key)
    }

    fn verify_inputs<'a>(&self, signed: &Transaction, key_at: impl Fn(usize) -> &'a ml_dsa_87::MLDSA87VerificationKey) -> Result<(), String> {
        let mut unsigned = signed.clone();
        for input in &mut unsigned.inputs { input.signature_script.clear(); }
        unsigned.finalize();
        if borsh::to_vec(&unsigned).map_err(|e| e.to_string())?
            != borsh::to_vec(&self.unsigned.tx).map_err(|e| e.to_string())? {
            return Err("saved carrier differs from its authorized unsigned envelope".into());
        }
        const SIG: usize = kaspa_txscript::MLDSA87_SIG_LEN;
        const KEY: usize = kaspa_consensus_core::mldsa87_primitives::MLDSA87_PUBKEY_LEN;
        let reused = Mldsa87SigHashReusedValuesUnsync::new();
        for (index, input) in signed.inputs.iter().enumerate() {
            let public_key = key_at(index);
            let bytes = &input.signature_script;
            let sig_push = [0x4d, ((SIG + 1) & 255) as u8, ((SIG + 1) >> 8) as u8];
            let key_push = [0x4d, (KEY & 255) as u8, (KEY >> 8) as u8];
            if bytes.len() != 3 + SIG + 1 + 3 + KEY
                || bytes[..3] != sig_push || bytes[3 + SIG] != SIG_HASH_ALL.to_u8()
                || bytes[4 + SIG..7 + SIG] != key_push
                || &bytes[7 + SIG..] != public_key.as_slice() {
                return Err("saved carrier has a noncanonical signature script".into());
            }
            let signature = ml_dsa_87::MLDSA87Signature::new(bytes[3..3 + SIG].try_into()
                .map_err(|_| "saved carrier signature length differs")?);
            let digest = calc_mldsa87_signature_hash(&self.unsigned.as_verifiable(), index, SIG_HASH_ALL, &reused);
            kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(public_key, digest.as_byte_slice(), MLDSA87_TX_CONTEXT, &signature)
                .map_err(|_| "saved carrier signature verification failed")?;
        }
        Ok(())
    }
}

fn carrier_signature_script(signature: &[u8], public_key: &[u8]) -> Result<Vec<u8>, String> {
    kaspa_txscript::script_builder::ScriptBuilder::new().add_data(signature)
        .and_then(|b| b.add_data(public_key)).map(|b| b.drain()).map_err(|e| e.to_string())
}

/// Unsigned preparation for the ordinary, explicitly named holder fee input.
pub fn prepare_holder_carrier(
    config: &Config, public_key: &ml_dsa_87::MLDSA87VerificationKey,
    point: TransactionOutpoint, entry: &UtxoEntry, packet: Vec<u8>, cap: u64,
) -> Result<PreparedFeeCarrier, String> {
    prepare_holder_carrier_with_quote(config, public_key, point, entry, packet, cap).map(|(prepared, _)| prepared)
}

/// Keep the signed-shape quote with the unsigned transaction used for the
/// journal. A group can check the combined Mass without pricing each member again.
pub fn prepare_holder_carrier_with_quote(
    config: &Config, public_key: &ml_dsa_87::MLDSA87VerificationKey,
    point: TransactionOutpoint, entry: &UtxoEntry, packet: Vec<u8>, cap: u64,
) -> Result<(PreparedFeeCarrier, CarrierFeeQuote), String> {
    let payer = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
        &blake2b_512_address_payload(public_key.as_slice()).as_bytes());
    if entry.script_public_key != payer {
        return Err("holder funding does not belong to configured payer".into());
    }
    let (unsigned, quote) = price_holder_carrier(config, point, entry, packet, cap, 0)?;
    Ok((PreparedFeeCarrier { unsigned, public_key: ml_dsa_87::MLDSA87VerificationKey::new(
        public_key.as_slice().try_into().map_err(|_| "invalid holder public key")?) }, quote))
}

/// Prepare only the exact v2 Job's native locked Original fee source.
pub fn prepare_native_original_carrier(config:&Config,key:&ml_dsa_87::MLDSA87VerificationKey,
    authority:&kaspa_consensus_core::palw_state_v2::fast_jobs::funding::FastJobOriginalFunding,
    entry:&UtxoEntry,payload:Vec<u8>,cap:u64,
)->Result<PreparedFeeCarrier,String>{
    let prepared=prepare_holder_carrier(config,key,authority.input(),entry,payload,cap.min(authority.maximum_fee()))?;
    let mut shape=prepared.unsigned_transaction().clone();
    shape.inputs[0].signature_script=carrier_signature_script(&vec![0;kaspa_txscript::MLDSA87_SIG_LEN+1],key.as_slice())?;
    shape.finalize();
    let populated=MutableTransaction::with_entries(shape,vec![entry.clone()]);
    authority.verify_transaction(&config.params,&populated.as_verifiable()).map_err(|e|e.to_string())?;
    Ok(prepared)
}

/// Price the exact native minimal service payout shape without signing or spending.
/// A zero-fee native quote is useful only for this read-only mass calculation.
pub fn quote_minimal_review_fee_carrier(
    config:&Config, quote:&kaspa_consensus_core::palw_minimal_review_v1::fees::MinimalReviewFeeQuoteV1,
    entry:&UtxoEntry, cap:u64,
)->Result<CarrierFeeQuote,String>{
    let payer=kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
        &blake2b_512_address_payload(&quote.payer_key).as_bytes());
    if entry.script_public_key!=payer || entry.amount!=quote.input_amount || quote.service_sompi==0 {
        return Err("minimal service source differs from native payer and amount".into());
    }
    let recipient=kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&quote.recipient.as_bytes());
    let extra=[TransactionOutput::new(quote.service_sompi,recipient)];
    let (_,mass)=unsigned_carrier(config,quote.payload().map_err(|e|e.to_string())?,SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
        0,&extra,quote.input,entry,None,None,0)?;
    if mass.fee_sompi>cap{return Err("minimal service carriage exceeds local authorized fee cap".into());}
    Ok(mass)
}

/// Prepare only the unchanged native fee quote, including the dedicated locked
/// input, earned service recipient and exact remaining payer change.
pub fn prepare_minimal_review_fee_carrier(
    config:&Config, key:&ml_dsa_87::MLDSA87VerificationKey,
    quote:&kaspa_consensus_core::palw_minimal_review_v1::fees::MinimalReviewFeeQuoteV1,
    entry:&UtxoEntry,cap:u64,
)->Result<PreparedFeeCarrier,String>{
    let mass=quote_minimal_review_fee_carrier(config,quote,entry,cap)?;
    if key.as_slice()!=quote.payer_key || quote.transaction_fee_sompi<mass.fee_sompi || quote.transaction_fee_sompi>cap {
        return Err("minimal payout changes payer or native exact transaction fee".into());
    }
    let recipient=kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&quote.recipient.as_bytes());
    let extra=[TransactionOutput::new(quote.service_sompi,recipient)];
    let (unsigned,priced)=unsigned_carrier(config,quote.payload().map_err(|e|e.to_string())?,SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
        0,&extra,quote.input,entry,None,Some(quote.transaction_fee_sompi),0)?;
    if priced.change_sompi!=quote.change_sompi{return Err("minimal payout change differs from its native quote".into());}
    // Check the full signed shape against the admitted carriage envelope without a key operation.
    let mut shape=unsigned.tx.clone();
    shape.inputs[0].signature_script=carrier_signature_script(&vec![0;kaspa_txscript::MLDSA87_SIG_LEN+1],key.as_slice())?;
    shape.finalize();
    let populated=MutableTransaction::with_entries(shape,vec![entry.clone()]);
    quote.verify_transaction(&config.params,&populated.as_verifiable()).map_err(|e|e.to_string())?;
    Ok(PreparedFeeCarrier{unsigned,public_key:ml_dsa_87::MLDSA87VerificationKey::new(*key.as_ref())})
}

/// Price a pre-authorized GC2 source subset without signing. Insufficient
/// funding returns None before the caller creates any permanent signing intent.
pub fn prepare_gc2_sponsor_group(
    config: &Config, public_key: &ml_dsa_87::MLDSA87VerificationKey, packet: &[u8],
    coins: &[(TransactionOutpoint, UtxoEntry)], cap: u64,
) -> Result<Option<PreparedFeeCarrier>, String> {
    let params = &config.params;
    if coins.is_empty() || coins.len() > 64 || cap == 0 {
        return Err("invalid GC2 finite sponsor request".into());
    }
    let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
        &blake2b_512_address_payload(public_key.as_slice()).as_bytes());
    if coins.iter().enumerate().any(|(i, (point, entry))|
        entry.script_public_key != script || coins[..i].iter().any(|(prior, _)| prior == point)) {
        return Err("GC2 sponsor group repeats a source or changes the original owner".into());
    }
    let total = coins.iter().try_fold(0u64, |n, (_, e)| n.checked_add(e.amount)).ok_or("GC2 sponsor value overflows")?;
    let dummy = carrier_signature_script(&vec![0; kaspa_txscript::MLDSA87_SIG_LEN + 1], public_key.as_slice())?;
    let mut tx = Transaction::new(TX_VERSION,
        coins.iter().map(|(point, _)| TransactionInput::new(*point, dummy.clone(), MAX_TX_IN_SEQUENCE_NUM, 1)).collect(),
        vec![TransactionOutput::new(total, script)], 0, SUBNETWORK_ID_PALW_LIFECYCLE.clone(), 0, packet.to_vec());
    let calculator = MassCalculator::new(params.mass_per_tx_byte, params.mass_per_script_pub_key_byte,
        params.mass_per_sig_op, params.storage_mass_parameter);
    let fee = relay_fee_for_compute_mass(calculator.calc_non_contextual_masses(&tx).compute_mass);
    if total <= fee || fee > cap { return Ok(None); }
    tx.outputs[0].value = total - fee;
    for input in &mut tx.inputs { input.signature_script.clear(); }
    tx.finalize();
    let unsigned = MutableTransaction::with_entries(tx, coins.iter().map(|(_, entry)| entry.clone()).collect());
    let storage = calculator.calc_contextual_masses(&unsigned.as_verifiable())
        .ok_or("GC2 sponsor final storage mass unavailable")?.storage_mass;
    unsigned.tx.set_mass(storage);
    Ok(Some(PreparedFeeCarrier { unsigned, public_key: ml_dsa_87::MLDSA87VerificationKey::new(
        public_key.as_slice().try_into().map_err(|_| "invalid GC2 sponsor public key")?) }))
}

/// Compatibility API for callers that already provide their own durable
/// signing boundary. Resident holders use unsigned preparation directly.
pub fn fund_gc2_sponsor_group(
    config: &Config, key: &ml_dsa_87::MLDSA87KeyPair, packet: &[u8],
    coins: &[(TransactionOutpoint, UtxoEntry)], cap: u64,
) -> Result<Option<Transaction>, String> {
    prepare_gc2_sponsor_group(config, &key.verification_key, packet, coins, cap)?
        .map(|prepared| prepared.sign(key)).transpose()
}

/// **The fee a replacement pays** so the pool takes it over the carrier it replaces: the relay floor,
/// and above `replaced_feerate` (sompi a gram) by a sixteenth plus one sompi over `mass` — the pool
/// replaces only at a strictly higher feerate. A sixteenth, not more: a proof that replaces a proof
/// of its own that did not land either compounds it, and fifteen replacements are then 2.5× the
/// floor, not 28×.
pub fn palw_replacement_fee_v1(relay_floor: u64, replaced_feerate: f64, mass: u64) -> u64 {
    let over = (replaced_feerate.max(0.0) * (1.0 + 1.0 / 16.0) * mass as f64).ceil();
    let over = if over.is_finite() && over < u64::MAX as f64 { over as u64 } else { u64::MAX };
    relay_floor.max(over.saturating_add(1))
}

/// Price the single-input lifecycle carrier before the wallet authorizes a fee.
pub fn prepare_lifecycle_fee_only(config: &Config, key: &ml_dsa_87::MLDSA87VerificationKey,
    payload: Vec<u8>, rent: u64, point: TransactionOutpoint, entry: &UtxoEntry,
) -> Result<PreparedFeeCarrier, String> {
    let (unsigned, _) = unsigned_carrier(config, payload, kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
        rent, &[], point, entry, None, None, 0)?;
    Ok(PreparedFeeCarrier { unsigned, public_key: ml_dsa_87::MLDSA87VerificationKey::new(*key.as_ref()) })
}

/// Verify a retained, single-payer native transaction against all ordered
/// funding entries and the independently reconstructed unsigned envelope.
pub fn verify_retained_funded_transaction(
    unsigned: Transaction, entries: Vec<UtxoEntry>, signed: &Transaction,
) -> Result<(), String> {
    use kaspa_consensus_core::mldsa87_primitives::{MLDSA87_PUBKEY_LEN, p2pkh_mldsa87_spk};
    if entries.is_empty() || unsigned.inputs.len() != entries.len() || signed.inputs.len() != entries.len() {
        return Err("retained funding input count differs".into());
    }
    let key = signed.inputs[0].signature_script.last_chunk::<MLDSA87_PUBKEY_LEN>()
        .ok_or("retained funding public key missing")?;
    let script = p2pkh_mldsa87_spk(&kaspa_hashes::blake2b_512_address_payload(key).as_bytes());
    if entries.iter().any(|entry| entry.script_public_key != script) {
        return Err("retained funding payer differs".into());
    }
    PreparedFeeCarrier { unsigned: MutableTransaction::with_entries(unsigned, entries),
        public_key: ml_dsa_87::MLDSA87VerificationKey::new(*key) }.verify_signed(signed)
}

/// Authenticate a previously reserved one-input carrier without producing a signature.
pub fn verify_retained_fee_carrier(unsigned: Transaction, entry: UtxoEntry,
    key: &ml_dsa_87::MLDSA87VerificationKey, signed: &Transaction) -> Result<(), String> {
    PreparedFeeCarrier { unsigned: MutableTransaction::with_entries(unsigned, vec![entry]),
        public_key: ml_dsa_87::MLDSA87VerificationKey::new(*key.as_ref()) }.verify_signed(signed)
}

#[allow(clippy::too_many_arguments)]
pub fn finish_signed_carrier_v1(
    config: &Config,
    kp: &libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair,
    payload: Vec<u8>,
    subnetwork: kaspa_consensus_core::subnets::SubnetworkId,
    rent: u64,
    extra_outputs: &[TransactionOutput],
    funding_outpoint: TransactionOutpoint,
    funding: &UtxoEntry,
    replaces_feerate: Option<f64>,
) -> Result<Transaction, String> {
    signed_carrier(config, kp, payload, subnetwork, rent, extra_outputs, funding_outpoint, funding, replaces_feerate, None, 0)
}

/// Prepare the exact fee authorized by a native supplier reply contract.
/// A caller must durably reserve this immutable envelope before signing it.
pub fn prepare_supplier_response(config: &Config, key: &ml_dsa_87::MLDSA87VerificationKey,
    point: TransactionOutpoint, entry: &UtxoEntry, packet: Vec<u8>, fee: u64, local_cap: u64,
) -> Result<PreparedFeeCarrier, String> {
    let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
        &kaspa_hashes::blake2b_512_address_payload(key.as_ref()).as_bytes());
    if fee == 0 || fee > local_cap || entry.is_coinbase || entry.script_public_key != script {
        return Err("supplier input or price outside local fee authority".into());
    }
    let (unsigned, _) = unsigned_carrier(config, packet, SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
        0, &[], point, entry, None, Some(fee), 0)?;
    Ok(PreparedFeeCarrier { unsigned, public_key: ml_dsa_87::MLDSA87VerificationKey::new(*key.as_ref()) })
}

/// Pay the fee authorized for a specific material reply or its reference.
pub fn fund_supplier_response(config: &Config, kp: &ml_dsa_87::MLDSA87KeyPair, point: TransactionOutpoint,
    entry: &UtxoEntry, packet: Vec<u8>, fee: u64, local_cap: u64) -> Result<Transaction, String> {
    let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
        &kaspa_hashes::blake2b_512_address_payload(kp.verification_key.as_ref()).as_bytes());
    if fee == 0 || fee > local_cap || entry.is_coinbase || entry.script_public_key != script {
        return Err("supplier input or price outside local fee authority".into());
    }
    signed_carrier(config, kp, packet, SUBNETWORK_ID_PALW_LIFECYCLE.clone(), 0, &[], point, entry, None, Some(fee), 0)
}

#[allow(clippy::too_many_arguments)]
fn signed_carrier(config: &Config, kp: &ml_dsa_87::MLDSA87KeyPair, payload: Vec<u8>,
    subnetwork: kaspa_consensus_core::subnets::SubnetworkId, rent: u64, extra_outputs: &[TransactionOutput],
    funding_outpoint: TransactionOutpoint, funding: &UtxoEntry, replaces_feerate: Option<f64>, exact_fee: Option<u64>, minimum: u64)
    -> Result<Transaction, String> {
    let (mtx, _) = unsigned_carrier(config, payload, subnetwork, rent, extra_outputs,
        funding_outpoint, funding, replaces_feerate, exact_fee, minimum)?;
    let reused = Mldsa87SigHashReusedValuesUnsync::new();
    let sighash = calc_mldsa87_signature_hash(&mtx.as_verifiable(), 0, SIG_HASH_ALL, &reused);
    let mut sig_data = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&kp.signing_key, sighash.as_bytes().as_slice(), MLDSA87_TX_CONTEXT, [0u8; 32])
        .map_err(|e| format!("ML-DSA-87 sign: {e:?}"))?
        .as_ref()
        .to_vec();
    sig_data.push(SIG_HASH_ALL.to_u8());
    let signature_script = kaspa_txscript::script_builder::ScriptBuilder::new()
        .add_data(&sig_data)
        .and_then(|b| b.add_data(kp.verification_key.as_ref()))
        .map(|b| b.drain())
        .map_err(|e| format!("sig script: {e}"))?;
    let mut tx = mtx.tx;
    tx.inputs[0].signature_script = signature_script;
    tx.finalize();
    Ok(tx)
}

#[allow(clippy::too_many_arguments)]
fn unsigned_carrier(
    config: &Config, payload: Vec<u8>, subnetwork: kaspa_consensus_core::subnets::SubnetworkId,
    rent: u64, extra_outputs: &[TransactionOutput], funding_outpoint: TransactionOutpoint,
    funding: &UtxoEntry, replaces_feerate: Option<f64>, exact_fee: Option<u64>, minimum: u64,
) -> Result<(MutableTransaction<Transaction>, CarrierFeeQuote), PricingError> {
    let params = &config.params;
    let mass_calculator = MassCalculator::new(
        params.mass_per_tx_byte,
        params.mass_per_script_pub_key_byte,
        params.mass_per_sig_op,
        params.storage_mass_parameter,
    );

    // Two passes: the fee depends on the mass, and the mass on the (fixed-size) signature. A
    // dummy signature of the real length prices the transaction, then the real one replaces it.
    let locked = extra_outputs.iter().try_fold(0u64, |sum, o| sum.checked_add(o.value)).ok_or("locked outputs overflow")?;
    let build = |fee: u64, signature_script: Vec<u8>| -> Result<Transaction, PricingError> {
        // The collateral is spent as well as the fee, and saying so by name is the difference
        // between "fund the address again" and an operator wondering why a bond they have the
        // money for will not register.
        let needed = fee.checked_add(locked).ok_or("carrier funding overflows")?;
        if funding.amount <= needed {
            return Err(PricingError::InsufficientInput { amount: funding.amount, fee, locked });
        }
        let mut input = TransactionInput::new(funding_outpoint, vec![], MAX_TX_IN_SEQUENCE_NUM, 1);
        input.signature_script = signature_script;
        let mut outputs = extra_outputs.to_vec();
        outputs.push(TransactionOutput::new(funding.amount - needed, funding.script_public_key.clone()));
        Ok(Transaction::new(TX_VERSION, vec![input], outputs, 0, subnetwork.clone(), 0, payload.clone()))
    };

    let dummy_sig_script = {
        let sig = vec![0u8; kaspa_txscript::MLDSA87_SIG_LEN + 1];
        kaspa_txscript::script_builder::ScriptBuilder::new()
            .add_data(&sig)
            .and_then(|b| b.add_data(&[0; kaspa_consensus_core::mldsa87_primitives::MLDSA87_PUBKEY_LEN]))
            .map(|b| b.drain())
            .map_err(|e| PricingError::Invalid(format!("sig script shape: {e}")))?
    };
    let priced = build(1, dummy_sig_script)?;
    let masses = mass_calculator.calc_non_contextual_masses(&priced);
    // Rent is burned; leave the full relay carriage fee for the miner as well.
    let fee = relay_fee_for_compute_mass(masses.compute_mass).checked_add(rent).ok_or("carrier fee overflows")?;
    // V01's panel side: a carrier on the input of our own stuck tip carrier replaces it, so it
    // pays above it (`PalwCarrierReplacementV1::floor_for`: that input only, while the tick's
    // opening stands).
    let fee = match replaces_feerate {
        // The pool compares feerates over the widest mass it knows — storage mass included.
        Some(rate) => {
            let storage = mass_calculator
                .calc_contextual_masses(&MutableTransaction::with_entries(priced.clone(), vec![funding.clone()]).as_verifiable())
                .map(|c| c.storage_mass)
                .unwrap_or(0);
            palw_replacement_fee_v1(fee, rate, masses.max().max(storage))
        }
        None => fee,
    };

    let unsigned = build(exact_fee.unwrap_or(fee.max(minimum)), vec![])?;
    let mtx = MutableTransaction::with_entries(unsigned, vec![funding.clone()]);
    // Storage mass depends on the real change after fees and rent.
    let storage_mass =
        mass_calculator.calc_contextual_masses(&mtx.as_verifiable()).ok_or("carrier storage mass cannot be computed")?.storage_mass;
    mtx.tx.set_mass(storage_mass);
    let fee_sompi = funding.amount.checked_sub(locked).and_then(|v| v.checked_sub(mtx.tx.outputs.last()?.value))
        .ok_or("invalid unsigned carrier change")?;
    let quote = CarrierFeeQuote { fee_sompi, change_sompi: mtx.tx.outputs.last().ok_or("missing carrier change")?.value,
        compute_mass: masses.compute_mass, transient_mass: masses.transient_mass, storage_mass };
    Ok((mtx, quote))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consistency_quote_matches_actual_signed_phase_and_rejects_wrong_owner() {
        use kaspa_consensus_core::palw_tb1::vss_public::{COMMON_PUBLIC_CONTEXT, VssBroadcast, common_broadcast_message};
        let config = Config::new(kaspa_consensus_core::config::params::palw_t12_shipped_params());
        let key = ml_dsa_87::generate_key_pair([42; 32]);
        let holder = ml_dsa_87::generate_key_pair([51; 32]);
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &blake2b_512_address_payload(key.verification_key.as_slice()).as_bytes());
        let point = TransactionOutpoint::new(Hash64::from_u64_word(12), 1);
        let entry = UtxoEntry::new(2_000_000, script, 1, false);
        let quote = |pk, cap| quote_consistency_fee(&config, pk, point, &entry, cap);
        let (expected, width) = quote(&key.verification_key, u64::MAX).unwrap();
        assert!(quote(&holder.verification_key, u64::MAX).is_err());
        assert!(quote(&key.verification_key, expected.fee_sompi - 1).is_err());
        for cut in [1, 2] {
            let mut packet = common_broadcast_message(&[7;64], 1, 3, Hash64::from_u64_word(cut), VssBroadcast::Consistent);
            let sig = ml_dsa_87::sign(&holder.signing_key, &packet, COMMON_PUBLIC_CONTEXT, [0;32]).unwrap();
            packet.extend_from_slice(sig.as_slice());
            let (prepared, actual) = prepare_holder_carrier_with_quote(&config, &key.verification_key, point, &entry, packet, expected.fee_sompi).unwrap();
            assert_eq!(actual, expected);
            assert_eq!(borsh::to_vec(prepared.unsigned_transaction()).unwrap().len() as u64, width);
            assert_eq!(borsh::to_vec(&prepared.sign(&key).unwrap()).unwrap().len() as u64, width + 3 + 4628 + 3 + 2592);
        }
    }

    #[test]
    fn gc2_sponsor_prices_actual_two_input_subset_and_rejects_insufficient_cap() {
        let config=Config::new(kaspa_consensus_core::config::params::palw_t12_shipped_params());
        let key=ml_dsa_87::generate_key_pair([42;32]);
        let script=kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&blake2b_512_address_payload(key.verification_key.as_ref()).as_bytes());
        let coin=|i| (TransactionOutpoint::new(Hash64::from_u64_word(9),i),UtxoEntry::new(2_000_000,script.clone(),1,false));
        let coins=[coin(1),coin(4)];
        let tx=fund_gc2_sponsor_group(&config,&key,b"GC2TEST",&coins,1_000_000).unwrap().unwrap();
        assert_eq!(tx.inputs.len(),2);assert_ne!(tx.inputs[0].signature_script,tx.inputs[1].signature_script);
        let actual=4_000_000-tx.outputs[0].value;assert!(actual>0 && actual<=1_000_000);
        assert!(fund_gc2_sponsor_group(&config,&key,b"GC2TEST",&coins,actual-1).unwrap().is_none());
        assert!(fund_gc2_sponsor_group(&config,&key,b"GC2TEST",&[coin(1),coin(1)],1_000_000).is_err());
    }

    #[test]
    fn funded_role_limits_cover_the_real_payer_script_and_reject_dust_before_signing() {
        use kaspa_consensus_core::palw_tb1::{
            common_keys,
            common_role::{funded, intent, handover::{generation::Rules, restart::RestartWindows}},
        };
        let mut params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        // Synthetic descriptor for the fee boundary only. No preset or public activation.
        params.palw_tb1_generation = Some(Rules {
            genesis: params.genesis.hash, prior_params: Default::default(), prior_schedule: Default::default(),
            activation_daa: 500, candidate_intent: true, bounded_role_controls: true, protected_key_intake: false,
            shared_job_capacity: false, receipt_calendar: true,
            edge_commitments: None, follow_plan: None, max_shift: 0,
            restart: Some(RestartWindows { normal_until_offset: 4, from_offset: 8, until_offset: 100 }),
            blue_after_result: [[110,130,150,170,190,210],[60,80,100,120,140,230],[240,260,280,300,320,340]],
            daa_after_start: [[100,110],[112,120],[160,185]],
        });
        let config = Config::new(params);
        let key = ml_dsa_87::generate_key_pair([42; 32]);
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &blake2b_512_address_payload(key.verification_key.as_ref()).as_bytes());
        let point = TransactionOutpoint::new(Hash64::from_u64_word(12), 1);
        let mut entry = UtxoEntry::new(100_000_000, script, 1, false);
        for (tag, len) in [(intent::JOIN, intent::JOIN_LEN), (intent::WITHDRAW, intent::WITHDRAW_LEN),
            (common_keys::TAG, common_keys::PAYLOAD_LEN), (common_keys::SCHEDULE_TAG, common_keys::SCHEDULE_PAYLOAD_LEN)] {
            let mut packet = vec![0; len];
            packet[..8].copy_from_slice(tag);
            let (prepared, quote) = prepare_holder_carrier_with_quote(
                &config, &key.verification_key, point, &entry, packet.clone(), u64::MAX).unwrap();
            assert!(funded::quote_fits(&config.params, &packet, quote.compute_mass, quote.transient_mass, quote.storage_mass));
            funded::check_payment(&config.params, 500, prepared.unsigned_transaction(), &entry, false).unwrap();
            let signed = prepared.sign(&key).unwrap();
            funded::check_payment(&config.params, 500, &signed, &entry, true).unwrap();
            let prior = entry.amount;
            entry.amount = quote.fee_sompi + 1;
            let tiny = prepare_holder_carrier(&config, &key.verification_key, point, &entry, packet, u64::MAX).unwrap();
            assert!(funded::check_payment(&config.params, 500, tiny.unsigned_transaction(), &entry, false).is_err());
            entry.amount = prior;
        }
    }

    #[test]
    fn unsigned_key06_quote_matches_actual_params_change_and_signed_envelope() {
        let key = ml_dsa_87::generate_key_pair([42; 32]);
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &blake2b_512_address_payload(key.verification_key.as_ref()).as_bytes());
        let point = TransactionOutpoint::new(Hash64::from_u64_word(12), 1);
        let entry = UtxoEntry::new(10_000_000, script, 1, false);
        let payload = vec![0; kaspa_consensus_core::palw_tb1::common_keys::SCHEDULE_PAYLOAD_LEN];
        for byte_mass in [1, 2] {
            let mut params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
            params.mass_per_tx_byte = byte_mass;
            let config = Config::new(params);
            let quote = quote_holder_carrier(&config, point, &entry, &payload, u64::MAX, 0).unwrap();
            if byte_mass == 1 { assert_eq!(quote.fee_sompi, 657_962); }
            assert!(quote_holder_carrier(&config, point, &entry, &payload, quote.fee_sompi - 1, 0).is_err());
            let candidate = |amount, cap| {
                let mut coin = entry.clone();
                coin.amount = amount;
                try_quote_holder_carrier(&config, point, &coin, &payload, cap).unwrap()
            };
            let fee = quote.fee_sompi;
            assert_eq!(candidate(fee - 1, fee), None);
            assert_eq!(candidate(fee, fee), None);
            assert_eq!(candidate(fee + 1, fee).unwrap().change_sompi, 1);
            assert_eq!(candidate(entry.amount, fee - 1), None);
            assert_eq!(candidate(entry.amount, fee), Some(quote.clone()));
            let (unsigned, _) = unsigned_carrier(&config, payload.clone(), SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
                0, &[], point, &entry, None, None, 0).unwrap();
            assert!(unsigned.tx.inputs[0].signature_script.is_empty());
            let prepare = |cap| prepare_holder_carrier_with_quote(&config, &key.verification_key, point, &entry, payload.clone(), cap);
            assert!(prepare(quote.fee_sompi - 1).is_err());
            let (prepared, prepared_quote) = prepare(quote.fee_sompi).unwrap();
            assert_eq!(prepared_quote, quote);
            assert_eq!(prepared.unsigned_transaction(), &unsigned.tx);
            let signed = fund_holder_carrier(&config, &key, point, &entry, payload.clone(), quote.fee_sompi).unwrap();
            assert_eq!(signed.outputs[0].value, quote.change_sompi);
            assert_eq!(entry.amount - signed.outputs[0].value, quote.fee_sompi);
            assert_eq!(signed.mass(), quote.storage_mass);
            let calculator = MassCalculator::new(config.params.mass_per_tx_byte, config.params.mass_per_script_pub_key_byte,
                config.params.mass_per_sig_op, config.params.storage_mass_parameter);
            let masses = calculator.calc_non_contextual_masses(&signed);
            assert_eq!(masses.compute_mass, quote.compute_mass);
            assert_eq!(masses.transient_mass, quote.transient_mass);
        }
    }

    #[test]
    fn common_tb1_control_fees_match_the_operator_budget() {
        let config = Config::new(kaspa_consensus_core::config::params::palw_t12_shipped_params());
        let payer = ml_dsa_87::generate_key_pair([42; 32]);
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &blake2b_512_address_payload(payer.verification_key.as_ref()).as_bytes(),
        );
        let entry = UtxoEntry::new(10_000_000, script, 1, false);
        let point = TransactionOutpoint::new(Hash64::from_u64_word(12), 1);
        use kaspa_consensus_core::palw_tb1::{common_keys, common_rebootstrap};
        let recovery = common_rebootstrap::KEY_BOUND_TAG.len() + common_rebootstrap::KEY_BOUND_BODY_LEN + 10_520 + 1;
        let binding = common_keys::TAG.len() + common_keys::BODY_LEN + 2 * 4627 + common_keys::CHANNEL_DOMAINS.len() * common_keys::CHANNEL_ROW;
        for (payload_bytes, expected_fee) in [(recovery + 3 * 4628, 554_025), (recovery + 4 * 4628, 611_875), (binding, 652_062),
            (4_908, 288_862), (5_040, 290_512), (4_772, 287_162)] {
            let tx = fund_holder_carrier(&config, &payer, point, &entry, vec![0; payload_bytes], expected_fee).unwrap();
            assert_eq!(entry.amount - tx.outputs[0].value, expected_fee);
        }
    }

    #[test]
    fn funded_mad2_quorum_commits_mass_of_final_change_within_fee_cap() {
        let config = Config::new(kaspa_consensus_core::config::params::palw_t12_shipped_params());
        let key = ml_dsa_87::generate_key_pair([42; 32]);
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &blake2b_512_address_payload(key.verification_key.as_ref()).as_bytes(),
        );
        let entry = UtxoEntry::new(10_000_000, script, 1, false);
        let point = TransactionOutpoint::new(Hash64::from_u64_word(12), 1);
        let cap = 531_837;
        // The 4-seat roster and 3 ML-DSA-87 ballots occupy 24,346 payload bytes.
        let tx = fund_holder_carrier(&config, &key, point, &entry, vec![0; 24_346], cap).unwrap();
        assert_eq!(entry.amount - tx.outputs[0].value, cap);
        let calculator = MassCalculator::new(
            config.params.mass_per_tx_byte,
            config.params.mass_per_script_pub_key_byte,
            config.params.mass_per_sig_op,
            config.params.storage_mass_parameter,
        );
        let masses = calculator.calc_non_contextual_masses(&tx);
        assert_eq!(masses.compute_mass, 42_547);
        assert_eq!(masses.transient_mass, 127_348);
        let final_mass = calculator.calc_contextual_masses(&PopulatedTransaction::new(&tx, vec![entry.clone()])).unwrap().storage_mass;
        assert!(final_mass > 0);
        assert_eq!(tx.mass(), final_mass);
        assert!(fund_holder_carrier(&config, &key, point, &entry, vec![0; 24_346], cap - 1).is_err());
        let minimum=cap+100;
        let paid=fund_holder_carrier_at_least(&config,&key,point,&entry,vec![0;24_346],minimum,minimum).unwrap();
        assert_eq!(entry.amount-paid.outputs[0].value,minimum);
        assert!(fund_holder_carrier_at_least(&config,&key,point,&entry,vec![0;24_346],minimum-1,minimum).is_err());
    }
}
