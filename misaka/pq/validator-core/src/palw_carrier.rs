//! Fee pricing and signing shared by resident PALW services and private holders.
use super::*;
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

pub fn quote_holder_carrier(
    config: &Config, point: TransactionOutpoint, entry: &UtxoEntry, packet: &[u8], cap: u64, minimum: u64,
) -> Result<CarrierFeeQuote, String> {
    let minimum = minimum.max(kaspa_consensus_core::palw_tb1::split_filing::minimum_fee(packet).unwrap_or(0));
    let (_, quote) = unsigned_carrier(config, packet.to_vec(), SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
        0, &[], point, entry, None, None, minimum)?;
    if quote.fee_sompi > cap {
        return Err(format!("carrier requires {} sompi, above authorized cap {cap}; no signature was made", quote.fee_sompi));
    }
    Ok(quote)
}

/// Price and sign only a pre-authorized GC2 source subset. The caller selects
/// eligible coins from the original reservation and verifies the final signed
/// native envelope before exposing the transaction.
pub fn fund_gc2_sponsor_group(config:&Config,key:&ml_dsa_87::MLDSA87KeyPair,packet:&[u8],
    coins:&[(TransactionOutpoint,UtxoEntry)],cap:u64)->Result<Option<Transaction>,String> {
    let params=&config.params;
    if coins.is_empty() || coins.len()>64 || cap==0{return Err("invalid GC2 finite sponsor request".into());}
    let script=kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&blake2b_512_address_payload(key.verification_key.as_ref()).as_bytes());
    if coins.iter().enumerate().any(|(i,(p,e))|e.script_public_key!=script || coins[..i].iter().any(|(prior,_)|prior==p)){
        return Err("GC2 sponsor group repeats a source or changes the original owner".into());
    }
    let total=coins.iter().try_fold(0u64,|n,(_,e)|n.checked_add(e.amount)).ok_or("GC2 sponsor value overflows")?;
    let make_script=|signature:&[u8]|kaspa_txscript::script_builder::ScriptBuilder::new().add_data(signature)
        .and_then(|b|b.add_data(key.verification_key.as_slice())).map(|b|b.drain()).map_err(|e|e.to_string());
    let dummy=make_script(&vec![0;kaspa_txscript::MLDSA87_SIG_LEN+1])?;
    let mut tx=Transaction::new(TX_VERSION,coins.iter().map(|(p,_)|TransactionInput::new(*p,dummy.clone(),MAX_TX_IN_SEQUENCE_NUM,1)).collect(),
        vec![TransactionOutput::new(total,script)],0,SUBNETWORK_ID_PALW_LIFECYCLE.clone(),0,packet.to_vec());
    let calculator=MassCalculator::new(params.mass_per_tx_byte,params.mass_per_script_pub_key_byte,params.mass_per_sig_op,params.storage_mass_parameter);
    let fee=relay_fee_for_compute_mass(calculator.calc_non_contextual_masses(&tx).compute_mass);
    if total<=fee || fee>cap{return Ok(None);}
    tx.outputs[0].value=total-fee;
    for i in &mut tx.inputs{i.signature_script.clear();}
    tx.finalize();
    let mtx=MutableTransaction::with_entries(tx,coins.iter().map(|(_,e)|e.clone()).collect());
    let storage=calculator.calc_contextual_masses(&mtx.as_verifiable()).ok_or("GC2 sponsor final storage mass unavailable")?.storage_mass;
    mtx.tx.set_mass(storage);
    let reused=Mldsa87SigHashReusedValuesUnsync::new();let mut scripts=Vec::with_capacity(coins.len());
    for i in 0..coins.len(){
        let digest=calc_mldsa87_signature_hash(&mtx.as_verifiable(),i,SIG_HASH_ALL,&reused);
        let mut sig=ml_dsa_87::sign(&key.signing_key,digest.as_byte_slice(),MLDSA87_TX_CONTEXT,[0;32])
            .map_err(|e|format!("GC2 sponsor signing: {e:?}"))?.as_ref().to_vec();
        sig.push(SIG_HASH_ALL.to_u8());scripts.push(make_script(&sig)?);
    }
    let mut tx=mtx.tx;
    for (i,signature) in tx.inputs.iter_mut().zip(scripts){i.signature_script=signature;}
    tx.finalize();
    Ok(Some(tx))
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
    let mut sig_data = libcrux_ml_dsa::ml_dsa_87::sign(&kp.signing_key, sighash.as_bytes().as_slice(), MLDSA87_TX_CONTEXT, [0u8; 32])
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
) -> Result<(MutableTransaction<Transaction>, CarrierFeeQuote), String> {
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
    let build = |fee: u64, signature_script: Vec<u8>| -> Result<Transaction, String> {
        // The collateral is spent as well as the fee, and saying so by name is the difference
        // between "fund the address again" and an operator wondering why a bond they have the
        // money for will not register.
        let needed = fee.checked_add(locked).ok_or("carrier funding overflows")?;
        if funding.amount <= needed {
            return Err(format!(
                "funding UTXO holds {} sompi; this carrier needs {fee} fee + {locked} locked — fund the address again",
                funding.amount
            ));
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
            .map_err(|e| format!("sig script shape: {e}"))?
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
            let (unsigned, _) = unsigned_carrier(&config, payload.clone(), SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
                0, &[], point, &entry, None, None, 0).unwrap();
            assert!(unsigned.tx.inputs[0].signature_script.is_empty());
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
