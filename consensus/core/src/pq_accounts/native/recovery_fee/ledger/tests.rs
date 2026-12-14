use super::super::{Terms, isolated_v1::Witness};
use super::*;
use crate::{
    config::params::{DEVNET_PARAMS, PqEnforcementMode},
    constants::TX_VERSION,
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_kernel_route_v1::palw_kernel_route_policy_v1,
    pq_accounts::{LaunchRules, encode, key},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionInput, TransactionOutput},
};
use fips205::{
    slh_dsa_shake_256s::KG,
    traits::{KeyGen, SerDes, Signer},
};
use misaka_pq_auth::account::{AccountPolicy, isolated_recovery as owner, recovery_fee::DOMAIN};
use rand::{SeedableRng, rngs::StdRng};

fn profile() -> (Params, Window) {
    let mut params = DEVNET_PARAMS;
    params.pq_enforcement = PqEnforcementMode::Consensus;
    params.pq_activation_daa_score = 0;
    params.evm_pq_launch = Some(LaunchRules {
        activation_daa: 10,
        slh_verify_gas: 1.try_into().unwrap(),
        contracts: &[],
        legacy_reserved: &[],
        recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
        recovery_generation: 1,
    });
    let window = Window {
        genesis: params.genesis.hash,
        params_id: params.consensus_params_id(),
        parent: Hash64::from_u64_word(3),
        opens_daa: 50,
        closes_daa: 80,
    };
    (params, window)
}
#[test]
fn isolated_recovery_checks_both_clocks_and_exact_chain() {
    let (mut p, w) = profile();
    assert!(w.allows(&p, w.parent, 50, 80));
    for (c, a) in [(49, 50), (50, 49), (51, 50), (80, 81)] {
        assert!(!w.allows(&p, w.parent, c, a))
    }
    assert!(!w.allows(&p, Hash64::from_u64_word(4), 50, 50));
    assert!(!w.allows(&DEVNET_PARAMS, w.parent, 50, 50));
    p.evm_pq_launch.as_mut().unwrap().recovery_generation += 1;
    assert!(!w.allows(&p, w.parent, 50, 50));
    p.net.network_type = NetworkType::Testnet;
    assert!(!Window { params_id: p.consensus_params_id(), ..w }.allows(&p, w.parent, 50, 50));
}

#[test]
fn isolated_recovery_signed_owner_fee_replay_and_undo() {
    let (params, window) = profile();
    let h = Hash64::from_u64_word;
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(window.genesis));
    let launch = params.evm_pq_launch.unwrap();
    let freeze = FreezeContext { network, parent: h(26), generation: 1, recovery_keys: launch.recovery_roster };
    let decision = freeze.message(35).unwrap();
    let ml = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([1; 32]);
    let (pk, sk) = KG::keygen_from_seed(&[2; 32], &[3; 32], &[4; 32]);
    let (new_pk, new_sk) = KG::keygen_from_seed(&[5; 32], &[6; 32], &[7; 32]);
    let keys = [ml.verification_key.as_slice(), &pk.into_bytes()].concat();
    let new = new_pk.into_bytes();
    let id = kaspa_hashes::blake2b_512_address_payload(ml.verification_key.as_slice());
    let (account, _) = AccountPolicy::prepare(network, id, None, &keys, true).unwrap();
    let mut registry = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(network, h(2)), None, Default::default());
    registry.aux.insert((TABLE, key(internal_address(network, id))), encode(account).unwrap());
    let record = FreezeRecord { roster_generation: 1, signed_parent: freeze.parent, boundary: 35, decision };
    registry.aux.insert((TABLE, FREEZE.to_vec()), borsh::to_vec(&record).unwrap());
    let mut recovery = Recovery {
        network,
        genesis: window.genesis,
        plan: h(6),
        freeze_decision: decision,
        activation_decision: h(7),
        successor_policy: h(8),
        crypto_generation: 2,
        activation_daa: 45,
        account,
        pre_enrolled: None,
        next_nonce: 9,
    };
    let fee = Fee {
        network,
        genesis: window.genesis,
        plan: h(6),
        crypto_generation: 2,
        account,
        pre_enrolled: account,
        allowed: Operation::AuthRecover,
        next_nonce: 3,
        max_fee: 200_000,
        max_inputs: 2,
        max_outputs: 1,
    };
    let point = TransactionOutpoint::new(h(90), 0);
    let script = p2pkh_mldsa87_spk(&id.as_bytes());
    let entry = UtxoEntry::new(100_000_000, script.clone(), 25, false);
    let funds = UtxoCollection::from([(point, entry.clone())]);
    let empty = HashSet::new();
    let open = |recovery| {
        OwnerLedger::new(
            &params,
            window,
            Snapshot { registry: &registry, fee, recovery, spendable: &funds, operations: &empty, txids: &empty },
        )
    };
    assert!(open(recovery).is_err());
    // A pre-existing consent ID and governance checkpoint are snapshot inputs.
    // Independent consent signatures are covered by the account tests.
    recovery.pre_enrolled = Some(recovery.consent_id().unwrap());
    assert!(open(Recovery { freeze_decision: h(9), ..recovery }).is_err());
    let mut ledger = open(recovery).unwrap();
    let mut rng = StdRng::from_seed([8; 32]);
    let digest = recovery.digest(60, 75, &keys, &new).unwrap();
    let auth = sk.try_sign_with_rng(&mut rng, digest.as_byte_slice(), owner::AUTHORIZE, false).unwrap();
    let possession = new_sk.try_sign_with_rng(&mut rng, digest.as_byte_slice(), owner::POSSESSION, false).unwrap();
    let payload = owner::encode(id, 9, 75, &keys, &new, &auth, &possession).unwrap();
    let mut raw = Transaction::new(
        TX_VERSION,
        vec![TransactionInput::new(point, vec![], u64::MAX, 1)],
        vec![TransactionOutput::new(99_900_000, script)],
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        payload,
    );
    let calculator = MassCalculator::new_with_consensus_params(&params);
    let unsigned = PopulatedTransaction::new(&raw, vec![entry.clone()]);
    raw.set_mass(calculator.calc_contextual_masses(&unsigned).unwrap().storage_mass);
    let terms = Terms { operation: Operation::AuthRecover, nonce: 3, expires_daa: 70, fee_limit: 150_000 };
    let msg = terms.digest(&ledger, &unsigned, 60).unwrap();
    let signature = sk.try_sign_with_rng(&mut rng, msg.as_byte_slice(), DOMAIN, false).unwrap();
    raw.inputs[0].signature_script = Witness { terms, keys: &keys, signature: &signature }.encode().unwrap();
    raw.finalize();
    let tx = PopulatedTransaction::new(&raw, vec![entry]);
    eprintln!(
        "isolated RECOVERY_FEE owner bytes={} witness={} mass={:?} storage={}",
        raw.payload.len(),
        raw.inputs[0].signature_script.len(),
        calculator.calc_non_contextual_masses(&raw),
        raw.mass()
    );
    assert!(acceptance::verify(&params, &ledger, &tx, 71).is_err());
    let checked = acceptance::verify(&params, &ledger, &tx, 60).unwrap();
    assert!(ledger.apply(&params, &tx, 49, 60, checked).is_err());
    assert!(ledger.effect().is_none());
    let apply = |l: &mut OwnerLedger<'_>| {
        let checked = acceptance::verify(&params, l, &tx, 60).unwrap();
        l.apply(&params, &tx, 50, 60, checked).unwrap();
        l.effect().unwrap().clone()
    };
    let effect = apply(&mut ledger);
    assert_eq!((effect.fee, effect.next_fee_nonce, effect.transition.next_nonce), (100_000, 4, 10));
    assert!(effect.transition.matches_new_slh(&new));
    assert_eq!(effect.utxos.remove, funds);
    assert_eq!(effect.utxos.add[&TransactionOutpoint::new(raw.id(), 0)].amount, 99_900_000);
    assert!(acceptance::verify(&params, &ledger, &tx, 60).is_err());
    assert!(ledger.undo(&Effect { fee: 0, ..effect.clone() }).is_err());
    ledger.undo(&effect).unwrap();
    assert!(ledger.effect().is_none());
    assert_eq!(apply(&mut ledger), effect);
}
