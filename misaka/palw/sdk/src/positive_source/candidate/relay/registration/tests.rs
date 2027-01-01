use super::*;
use kaspa_consensus_core::config::params::SIMNET_PARAMS;

fn point(n: u64) -> TransactionOutpoint {
    TransactionOutpoint::new(Hash64::from_u64_word(n), 1)
}

fn fixture<'a>(params: &'a Params, key: &'a [u8; PUBKEY_BYTES]) -> (Registration<'a>, UtxoEntry) {
    // Exercise pricing and the outer spend in isolation. Production passes
    // the literal body only after both existing op14 signatures verify.
    let registration = Registration {
        params,
        now: 90,
        excluded: [1, 2, 3, 4, 5].map(point),
        key,
        payload: &[1, 0, 176, 2, 0, 1, 0, 14],
        metadata: 1_000_000,
        cap: 1_000_000,
    };
    let coin = UtxoEntry::new(8_000_000, p2pkh_mldsa87_spk(&blake2b_512_address_payload(key).as_bytes()), 60, false);
    (registration, coin)
}

#[test]
fn case_registration_excludes_case_bond_and_both_spend_inputs_and_keeps_change() {
    let params = SIMNET_PARAMS;
    let (request, mut coin) = fixture(&params, &[7; PUBKEY_BYTES]);
    for forbidden in request.excluded {
        assert!(request.quote(forbidden, &coin).is_none());
    }
    let carrier = request.quote(point(6), &coin).unwrap();
    let tx = carrier.transaction();
    assert_eq!(tx.inputs.len(), 1);
    assert_eq!(tx.inputs[0].previous_outpoint, point(6));
    assert!(tx.inputs[0].signature_script.is_empty());
    assert_eq!(tx.outputs, vec![TransactionOutput::new(7_000_000, coin.script_public_key.clone())]);
    assert_eq!(tx.payload, request.payload);
    assert_eq!(tx.subnetwork_id, SUBNETWORK_ID_PALW_LIFECYCLE);
    assert_eq!(carrier.fees.relay_charge(), request.metadata);
    assert_eq!(carrier.fees.credited_tip(), 0);
    assert_eq!(carrier.gross_fee(), request.metadata);
    assert!(tx.id_is_current());
    coin.script_public_key = p2pkh_mldsa87_spk(&[8; 64]);
    assert!(request.quote(point(6), &coin).is_none());
}

#[test]
fn case_registration_charges_metadata_once_and_checks_the_signed_mass_and_exact_cap() {
    let params = SIMNET_PARAMS;
    let (mut request, mut coin) = fixture(&params, &[7; PUBKEY_BYTES]);
    request.cap -= 1;
    assert!(request.quote(point(6), &coin).is_none());
    request.cap += 1;
    let mut shape = request.quote(point(6), &coin).unwrap().transaction().clone();
    shape.inputs[0].signature_script.resize(UNLOCK, 0);
    let mass = MassCalculator::new_with_consensus_params(&params).calc_non_contextual_masses(&shape);
    let minimum = minimum_relay_fee_for_mass(mass.compute_mass, RATE);
    request.metadata = 1;
    request.cap = minimum;
    let carrier = request.quote(point(6), &coin).unwrap();
    assert_eq!(carrier.gross_fee(), minimum);
    assert_eq!(carrier.fees.credited_tip(), minimum - 1);
    assert_eq!(
        carrier.tx.mass(),
        MassCalculator::new_with_consensus_params(&params)
            .calc_contextual_masses(&PopulatedTransaction::new(carrier.transaction(), vec![coin.clone()]))
            .unwrap()
            .storage_mass
    );
    request.cap -= 1;
    assert!(request.quote(point(6), &coin).is_none());
    request.cap = 1_000_000;
    request.metadata = 1_000_000;
    coin.amount = request.metadata + 1;
    assert!(request.quote(point(6), &coin).is_none());
    coin.amount -= 1;
    let exact = request.quote(point(6), &coin).unwrap();
    assert!(exact.transaction().outputs.is_empty());
    assert_eq!(exact.gross_fee(), coin.amount);
}

#[test]
fn case_registration_verifies_only_the_exact_all_unlock_and_storage_commitment() {
    let params = SIMNET_PARAMS;
    let keys = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([29; 32]);
    let (request, coin) = fixture(&params, keys.verification_key.as_ref());
    let carrier = request.quote(point(6), &coin).unwrap();
    let sig = libcrux_ml_dsa::ml_dsa_87::sign(&keys.signing_key, carrier.signing_hash().as_byte_slice(), MLDSA87_TX_CONTEXT, [28; 32])
        .unwrap();
    let mut bytes = sig.as_ref().to_vec();
    bytes.push(SIG_HASH_ALL.to_u8());
    let mut signed = carrier.transaction().clone();
    signed.inputs[0].signature_script = ScriptBuilder::new().add_data(&bytes).unwrap().add_data(request.key).unwrap().drain();
    signed.finalize();
    carrier.verify_signed(&signed).unwrap();
    assert!(carrier.verify_signed(carrier.transaction()).is_err());
    let mut changed = signed.clone();
    changed.inputs[0].signature_script[3] ^= 1;
    assert!(carrier.verify_signed(&changed).is_err());
    let mut changed = signed.clone();
    changed.inputs[0].signature_script[3 + SIGNATURE_BYTES] = 0x82;
    assert!(carrier.verify_signed(&changed).is_err());
    let mut changed = signed.clone();
    changed.inputs[0].sig_op_count = 0;
    changed.finalize();
    assert!(carrier.verify_signed(&changed).is_err());
    let mut changed = signed.clone();
    changed.outputs[0].value -= 1;
    changed.finalize();
    assert!(carrier.verify_signed(&changed).is_err());
    let mut changed = signed.clone();
    changed.payload[7] ^= 1;
    changed.finalize();
    assert!(carrier.verify_signed(&changed).is_err());
    signed.set_mass(signed.mass() + 1);
    assert!(carrier.verify_signed(&signed).is_err());
}

#[test]
fn case_paid_registration_reopens_the_actual_fee_coin_without_repricing() {
    let params = SIMNET_PARAMS;
    let keys = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([30; 32]);
    let (request, mut coin) = fixture(&params, keys.verification_key.as_ref());
    for amount in [coin.amount, request.metadata] {
        coin.amount = amount;
        let carrier = request.quote(point(6), &coin).unwrap();
        let sig =
            libcrux_ml_dsa::ml_dsa_87::sign(&keys.signing_key, carrier.signing_hash().as_byte_slice(), MLDSA87_TX_CONTEXT, [27; 32])
                .unwrap();
        let mut bytes = sig.as_ref().to_vec();
        bytes.push(SIG_HASH_ALL.to_u8());
        let mut tx = carrier.transaction().clone();
        tx.inputs[0].signature_script = ScriptBuilder::new().add_data(&bytes).unwrap().add_data(request.key).unwrap().drain();
        tx.finalize();
        let replay = |signed: &Transaction, coin: &UtxoEntry| {
            case::spent_fee(&params, request.now, signed, std::slice::from_ref(coin), request.metadata, request.excluded)
        };
        assert_eq!(replay(&tx, &coin).unwrap(), carrier.fees);
        assert!(case::spent_fee(&params, request.now, &tx, &[], request.metadata, request.excluded).is_err());
        assert!(
            case::spent_fee(&params, request.now, &tx, std::slice::from_ref(&coin), request.metadata + 1, request.excluded).is_err()
        );
        assert!(case::spent_fee(&params, request.now, &tx, std::slice::from_ref(&coin), request.metadata, [point(6); 5]).is_err());
        let mut mismatch = coin.clone();
        mismatch.block_daa_score = request.now + 1;
        assert!(replay(&tx, &mismatch).is_err());
        let mut mismatch = coin.clone();
        mismatch.amount += 1;
        assert!(replay(&tx, &mismatch).is_err());
        mismatch = coin.clone();
        mismatch.script_public_key = p2pkh_mldsa87_spk(&[11; 64]);
        assert!(replay(&tx, &mismatch).is_err());
        let changed = tx.clone();
        changed.set_mass(tx.mass() + 1);
        assert!(replay(&changed, &coin).is_err());
        let mut changed = tx.clone();
        changed.inputs[0].signature_script[3] ^= 1;
        assert!(replay(&changed, &coin).is_err());
        if !tx.outputs.is_empty() {
            tx.outputs[0].script_public_key = mismatch.script_public_key;
            tx.finalize();
            assert!(replay(&tx, &coin).is_err());
        }
    }
}
