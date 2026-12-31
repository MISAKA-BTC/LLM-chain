use super::*;
use libcrux_ml_dsa::ml_dsa_87 as dsa;
fn h(n: u8) -> Hash64 {
    Hash64::from_bytes([n; 64])
}
fn body(key: [u8; 2592]) -> MinimalOperatorRegistrationV1 {
    MinimalOperatorRegistrationV1 {
        version: 2,
        network: h(1),
        profile: h(2),
        review_policy: h(3),
        source_parent: h(4),
        previous: Hash64::default(),
        generation: 1,
        effective_from_daa: 10,
        operator_pubkey: key,
        operator_id: palw_operator_id_v2(&key),
        bond: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(5), 0)),
        worker_key: [9; 2592],
        control_group: h(6),
        abilities: vec![MinimalOperatorAbilityV1 { model: h(7), execution_rule: h(8), ability_commitment: h(9) }],
        role_mask: 3,
        liability_sompi: [20, 30],
        fee_cap_sompi: [2, 3],
        active: true,
    }
}
#[test]
fn both_native_authorities_sign_the_exact_full_body_in_separate_domains() {
    let operator = dsa::generate_key_pair([151; 32]);
    let bond = dsa::generate_key_pair([152; 32]);
    let b = body(*operator.verification_key.as_ref());
    let message = b.message().unwrap();
    let a = dsa::sign(&operator.signing_key, &message, OPERATOR_DOMAIN, [153; 32]).unwrap();
    let z = dsa::sign(&bond.signing_key, &message, BOND_DOMAIN, [154; 32]).unwrap();
    let payload = b.encode(a.as_ref().try_into().unwrap(), z.as_ref().try_into().unwrap()).unwrap();
    let bond_key = bond.verification_key.as_ref().try_into().unwrap();
    assert_eq!(verify(&payload, bond_key).unwrap(), b);
    assert!(verify(&payload, &b.operator_pubkey).is_err());
    let swapped = b.encode(z.as_ref().try_into().unwrap(), a.as_ref().try_into().unwrap()).unwrap();
    assert!(verify(&swapped, bond_key).is_err());
    for i in 0..7 {
        let mut changed = b.clone();
        match i {
            0 => changed.control_group = h(15),
            1 => changed.worker_key = [16; 2592],
            2 => changed.liability_sompi[0] += 1,
            3 => changed.fee_cap_sompi[1] += 1,
            4 => changed.abilities[0].execution_rule = h(17),
            5 => changed.source_parent = h(18),
            _ => changed.active = false,
        }
        let p = changed.encode(a.as_ref().try_into().unwrap(), z.as_ref().try_into().unwrap()).unwrap();
        assert!(verify(&p, bond_key).is_err(), "old consent must not authorize changed operator terms");
    }
}
#[test]
fn bounded_wire_rejects_duplicate_models_role_omission_and_generation_ambiguity() {
    let mut b = body([19; 2592]);
    b.abilities = (1..=PALW_MAX_CAPABLE_CLASSES)
        .map(|n| MinimalOperatorAbilityV1 { model: h(n as u8), execution_rule: h(31), ability_commitment: h(32) })
        .collect();
    let full = b.encode(&[0; MLDSA87_SIGNATURE_LEN], &[0; MLDSA87_SIGNATURE_LEN]).unwrap();
    assert_eq!(full.len(), MAX_PAYLOAD_BYTES);
    assert_eq!(decode(&full).unwrap(), b);
    let mut trailing = full.clone();
    trailing.push(0);
    assert!(decode(&trailing).is_err());
    b.abilities.push(*b.abilities.last().unwrap());
    assert!(b.validate().is_err());
    b.abilities.pop();
    b.abilities.swap(0, 1);
    assert!(b.validate().is_err());
    b.abilities.swap(0, 1);
    b.role_mask = 1;
    assert!(b.validate().is_err());
    b.role_mask = 3;
    b.generation = 2;
    assert!(b.validate().is_err());
    b.previous = h(33);
    assert!(b.validate().is_ok());
    b.operator_id = h(34);
    assert!(b.validate().is_err());
}
#[test]
fn domains_do_not_allow_bond_owner_to_impersonate_the_operator() {
    let operator = dsa::generate_key_pair([155; 32]);
    let bond = dsa::generate_key_pair([156; 32]);
    let b = body(*operator.verification_key.as_ref());
    let message = b.message().unwrap();
    let wrong = dsa::sign(&bond.signing_key, &message, OPERATOR_DOMAIN, [157; 32]).unwrap();
    let right = dsa::sign(&bond.signing_key, &message, BOND_DOMAIN, [158; 32]).unwrap();
    let payload = b.encode(wrong.as_ref().try_into().unwrap(), right.as_ref().try_into().unwrap()).unwrap();
    assert!(verify(&payload, bond.verification_key.as_ref().try_into().unwrap()).is_err());
}
