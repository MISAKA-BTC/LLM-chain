use super::*;

fn sample() -> (Params, ValidatorKey, Address, ScriptPublicKey) {
    let params = kaspa_consensus_core::config::params::TESTNET_PARAMS.clone();
    let key = ValidatorKey::from_seed([7; 32]);
    let address = key.funding_address(params.prefix());
    let script = pay_to_address_script(&address);
    (params, key, address, script)
}

fn coin(id: u64, amount: u64, script: &ScriptPublicKey) -> Funding {
    Funding {
        outpoint: TransactionOutpoint::new(Hash64::from_u64_word(id), 0),
        entry: UtxoEntry::new(amount, script.clone(), 1, false),
        mature: true,
        amount,
        bonded: false,
        reserved: false,
    }
}

#[test]
fn unsigned_sizes_match_the_native_signed_send_fee() {
    let (params, key, _, script) = sample();
    for count in [1usize, 2, 3] {
        let per = u64::MAX / (2 * count as u64);
        let funding: Vec<_> = (0..count)
            .map(|i| (TransactionOutpoint::new(Hash64::from_u64_word(i as u64), 0), UtxoEntry::new(per, script.clone(), 0, false)))
            .collect();
        let signed = key
            .build_funded_send_tx(
                script.clone(),
                1,
                &funding,
                kaspa_pq_validator_core::PALW_TX_FEE_FLOOR_SOMPI,
                params.storage_mass_parameter,
            )
            .unwrap();
        let actual = mass_calc(&params).calc_non_contextual_masses(&signed);
        assert_eq!(estimate_send_fee(&params, &script, count).unwrap(), relay_fee_for_compute_mass(actual.compute_mass));
        assert!(signed.inputs.iter().all(|input| input.signature_script.len() == signature_size_only().unwrap().len()));
        assert_eq!(checked_masses(&params, &signed).unwrap(), actual);
        let merged = key.build_funded_consolidate_tx(&funding,
            kaspa_pq_validator_core::PALW_TX_FEE_FLOOR_SOMPI, params.storage_mass_parameter).unwrap();
        let mass = mass_calc(&params).calc_non_contextual_masses(&merged);
        assert_eq!(estimate_payment_fee(&params, &script, count, true).unwrap(), relay_fee_for_compute_mass(mass.compute_mass));
    }
}

#[test]
fn selection_excludes_bonds_reservations_immature_and_non_coinbase_when_requested() {
    let (params, _, from, script) = sample();
    let mut bonded = coin(1, 9_000_000, &script);
    bonded.bonded = true;
    let mut reserved = coin(2, 8_000_000, &script);
    reserved.reserved = true;
    let mut immature = coin(3, 7_000_000, &script);
    immature.mature = false;
    let ordinary = coin(4, 6_000_000, &script);
    let mut settled = coin(5, 5_000_000, &script);
    settled.entry.is_coinbase = true;
    let (selected, _, _) = select(&params, &from, vec![bonded, reserved, immature, ordinary, settled], 1_000_000, true).unwrap();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].0.transaction_id, Hash64::from_u64_word(5));
}

#[test]
fn selected_input_duplicates_and_overflow_are_rejected() {
    let (params, _, from, script) = sample();
    assert!(select(&params, &from, vec![coin(1, 500_000, &script), coin(1, 500_000, &script)], 600_000, false).is_err());
    assert!(select(&params, &from, vec![coin(1, u64::MAX, &script)], u64::MAX, false).is_err());
    assert!(select(&params, &from, vec![coin(1, 1_000_000, &script)], 0, false).is_err());
    let mut altered = coin(2, 1_000_000, &script);
    altered.entry.amount = 2_000_000;
    assert!(select(&params, &from, vec![altered], 1, false).is_err());
}

#[test]
fn pathological_mass_coefficients_fail_before_native_unchecked_arithmetic() {
    let (mut params, _, _, script) = sample();
    params.mass_per_tx_byte = u64::MAX;
    assert!(estimate_send_fee(&params, &script, 1).is_err());
    params.mass_per_tx_byte = 0;
    params.mass_per_script_pub_key_byte = u64::MAX;
    assert!(estimate_send_fee(&params, &script, 1).is_err());
    params.mass_per_script_pub_key_byte = 0;
    params.mass_per_sig_op = u64::MAX;
    assert!(estimate_send_fee(&params, &script, 2).is_err());
}

fn receipt() -> Quote {
    let (_, _, from, script) = sample();
    let entry = coin(1, 1_000_000, &script);
    Quote {
        version: 1,
        purpose: "ordinary-wallet-unsigned-send".into(),
        genesis: Hash64::from_u64_word(1),
        consensus_params_id: "params".into(),
        consensus_schedule_id: "schedule".into(),
        checkpoint: Hash64::from_u64_word(2),
        virtual_daa_score: 10,
        from: from.to_string(),
        to: from.to_string(),
        amount_sompi: 10_000,
        exact_outpoint: None,
        maximum_fee_sompi: 300_000,
        coinbase_only: false,
        inputs: vec![QuotedInput { outpoint: entry.outpoint, utxo_entry: entry.entry.into() }],
        fee_sompi: 250_000,
        change_sompi: 740_000,
        compute_mass: 20_000,
        transient_mass: 20_000,
        storage_mass: 1,
        max_block_mass: 500_000,
    }
}

#[test]
fn stale_identity_inputs_amount_or_caps_cannot_authorize_signing() {
    let expected = receipt();
    expected.require_same(&expected).unwrap();
    let changes: &[fn(&mut Quote)] = &[
        |q| q.checkpoint = Hash64::from_u64_word(3),
        |q| q.genesis = Hash64::from_u64_word(3),
        |q| q.consensus_params_id.push('x'),
        |q| q.consensus_schedule_id.push('x'),
        |q| q.inputs[0].utxo_entry.amount += 1,
        |q| q.inputs[0].outpoint.index += 1,
        |q| q.amount_sompi += 1,
        |q| q.exact_outpoint = Some(q.inputs[0].outpoint),
        |q| q.maximum_fee_sompi += 1,
        |q| q.coinbase_only = true,
        |q| q.version += 1,
    ];
    for change in changes {
        let mut actual = expected.clone();
        change(&mut actual);
        assert!(expected.require_same(&actual).is_err());
    }
    let mut over = expected.clone();
    over.maximum_fee_sompi = over.fee_sompi - 1;
    assert!(over.require_same(&over).is_err());
    over = expected.clone();
    over.storage_mass = over.max_block_mass + 1;
    assert!(over.require_same(&over).is_err());
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("send-quote.json");
    expected.save(&path).unwrap();
    assert_eq!(Quote::load(&path).unwrap(), expected);
    assert!(expected.save(&path).is_err(), "reviewed quotes must not be overwritten");
}

#[test]
fn paged_wallet_reads_reject_empty_continuations_and_cursor_cycles() {
    use super::super::wallet_page_next;
    let mut cursors = HashSet::new();
    assert_eq!(wallet_page_next("", "first", 2, &mut cursors).unwrap(), Some("first".into()));
    assert_eq!(wallet_page_next("first", "second", 2, &mut cursors).unwrap(), Some("second".into()));
    assert!(wallet_page_next("second", "first", 2, &mut cursors).is_err());
    assert!(wallet_page_next("second", "third", 0, &mut cursors).is_err());
    assert!(wallet_page_next("second", "second", 2, &mut cursors).is_err());
    assert_eq!(wallet_page_next("second", "", 0, &mut cursors).unwrap(), None);
}

#[test]
fn exact_sweep_uses_only_requested_coin_and_signed_one_output_fee() {
    let (params, key, from, script) = sample();
    let to = ValidatorKey::from_seed([8; 32]).funding_address(params.prefix());
    let source = coin(1, 416_625_000, &script);
    let point = source.outpoint;
    let coins = vec![coin(2, 900_000_000, &script), source];
    let (inputs, fee, total, amount) = exact_input(&params, &from, &to, coins, point, None, false).unwrap();
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0].0, point);
    assert_eq!(amount + fee, total);
    let signed = key.build_funded_send_tx(pay_to_address_script(&to), amount, &inputs, fee, params.storage_mass_parameter).unwrap();
    assert_eq!(signed.outputs, vec![TransactionOutput::new(amount, pay_to_address_script(&to))]);
    assert_eq!(relay_fee_for_compute_mass(checked_masses(&params, &signed).unwrap().compute_mass), fee);
}

#[test]
fn exact_payment_never_replaces_missing_small_pending_or_protected_input() {
    let (params, _, from, script) = sample();
    let point = coin(1, 1, &script).outpoint;
    let other = || coin(2, 900_000_000, &script);
    let target = || coin(1, 5_000_000, &script);
    let check = |coins, amount, coinbase| exact_input(&params, &from, &from, coins, point, amount, coinbase).is_err();
    assert!(check(vec![other()], None, false));
    assert!(check(vec![target(), other()], Some(6_000_000), false));
    assert!(check(vec![target(), target(), other()], None, false));
    assert!(check(vec![target(), other()], None, true));
    let mut reserved = target();
    reserved.reserved = true;
    assert!(check(vec![reserved, other()], None, false));
    let mut immature = target();
    immature.mature = false;
    assert!(check(vec![immature, other()], None, false));
    let mut bonded = target();
    bonded.bonded = true;
    assert!(check(vec![bonded, other()], None, false));
    assert!(check(vec![coin(1, 1, &script), other()], None, false));
}
