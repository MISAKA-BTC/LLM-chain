use super::*;
use fips205::{
    slh_dsa_shake_256s::KG,
    traits::{KeyGen, SerDes, Signer},
};
use kaspa_consensus_core::{
    Hash64,
    mass::MassCalculator,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    pq_accounts::{
        internal_address,
        native::recovery_fee::{
            Terms,
            isolated_v1::Witness,
            ledger::{Operation, Snapshot},
        },
    },
    tx::{TransactionOutpoint, UtxoEntry},
    utxo::utxo_collection::UtxoCollection,
};
use kaspa_consensus_core::{
    config::params::{DEVNET_PARAMS, PqEnforcementMode},
    constants::TX_VERSION,
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_kernel_route_v1::palw_kernel_route_policy_v1,
    pq_accounts::LaunchRules,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionInput, TransactionOutput},
};
use misaka_pq_auth::account::{AccountPolicy, isolated_recovery as owner, recovery_fee::DOMAIN};
use misaka_pq_auth::{
    account::{isolated_recovery::Context as Recovery, recovery_fee::Context as Fee},
    freeze::FreezeContext,
};
use rand::{SeedableRng, rngs::StdRng};
use std::collections::HashSet;

fn profile() -> (Params, Window) {
    let mut params = DEVNET_PARAMS;
    params.pq_enforcement = PqEnforcementMode::Consensus;
    params.pq_activation_daa_score = 0;
    params.evm_pq_launch = Some(LaunchRules {
        falcon: None,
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
fn isolated_recovery_signed_owner_fee_replay_and_undo() {
    let (params, window) = profile();
    let (mut validator, _) = super::tests::fixture();
    validator.native_pq_from_daa = Some(10);
    validator.mass_calculator = MassCalculator::new_with_consensus_params(&params);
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
    // Independently encode the canonical pre-existing registry rows.
    let row = [b"PQ/account/v1/".as_slice(), &internal_address(network, id)].concat();
    registry.aux.insert((212, row), borsh::to_vec(&(id, account.generation, account.key_commitment, true)).unwrap());
    registry
        .aux
        .insert((212, b"PQ/emergency-freeze/mldsa87/v1".to_vec()), borsh::to_vec(&(1u64, freeze.parent, 35u64, decision)).unwrap());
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
        OwnerView::new(
            &params,
            window,
            Snapshot {
                selected_parent: window.parent,
                utxos: &funds,
                registry: &registry,
                fee,
                recovery,
                spendable: &funds,
                operations: &empty,
                txids: &empty,
            },
        )
    };
    assert!(open(recovery).is_err());
    // A pre-existing consent ID and governance checkpoint are snapshot inputs.
    // Independent consent signatures are covered by the account tests.
    recovery.pre_enrolled = Some(recovery.consent_id().unwrap());
    assert!(open(Recovery { freeze_decision: h(9), ..recovery }).is_err());
    assert!(
        OwnerView::new(
            &params,
            window,
            Snapshot {
                selected_parent: h(99),
                utxos: &funds,
                registry: &registry,
                fee,
                recovery,
                spendable: &funds,
                operations: &empty,
                txids: &empty
            }
        )
        .is_err()
    );
    let view = open(recovery).unwrap();
    let mut rng = StdRng::from_seed([8; 32]);
    let digest = recovery.digest(60, 75, &keys, &new).unwrap();
    let auth = sk.try_sign_with_rng(&mut rng, digest.as_byte_slice(), owner::AUTHORIZE, false).unwrap();
    let possession = new_sk.try_sign_with_rng(&mut rng, digest.as_byte_slice(), owner::POSSESSION, false).unwrap();
    let payload = owner::encode(id, 9, 75, &keys, &new, &auth, &possession).unwrap();
    let mut raw = Transaction::new(
        TX_VERSION,
        vec![TransactionInput::new(point, vec![], 35, 1)],
        vec![TransactionOutput::new(99_900_000, script)],
        50,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        payload,
    );
    let calculator = MassCalculator::new_with_consensus_params(&params);
    let unsigned = PopulatedTransaction::new(&raw, vec![entry.clone()]);
    raw.set_mass(calculator.calc_contextual_masses(&unsigned).unwrap().storage_mass);
    let terms = Terms { operation: Operation::AuthRecover, nonce: 3, expires_daa: 70, fee_limit: 150_000 };
    let msg = terms.digest(&view, &unsigned, 60).unwrap();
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
    let mut ledger = OwnerLedger::new(view);
    let accept = |ledger: &mut OwnerLedger<'_>, c, a| validator.accept_isolated_owner_recovery_v1(&params, ledger, &tx, c, 0, a);
    assert!(validator.validate_tx_in_isolation(&raw).is_err());
    assert!(accept(&mut ledger, 51, 71).is_err());
    assert!(accept(&mut ledger, 49, 60).is_err());
    assert_eq!(accept(&mut ledger, 50, 60), Err(TxRuleError::NotFinalized(0)));
    assert_eq!(accept(&mut ledger, 51, 59), Err(TxRuleError::SequenceLockConditionsAreNotMet));
    let mut occupied = funds.clone();
    occupied.insert(TransactionOutpoint::new(raw.id(), 0), tx.utxo(0).unwrap().clone());
    let collision = OwnerView::new(
        &params,
        window,
        Snapshot {
            selected_parent: window.parent,
            utxos: &occupied,
            registry: &registry,
            fee,
            recovery,
            spendable: &funds,
            operations: &empty,
            txids: &empty,
        },
    )
    .unwrap();
    let mut conflict = OwnerLedger::new(collision);
    assert!(accept(&mut conflict, 51, 60).is_err());
    assert!(conflict.effect().is_none());
    assert!(ledger.effect().is_none());
    accept(&mut ledger, 51, 60).unwrap();
    let effect = ledger.effect().unwrap().clone();
    assert_eq!((effect.fee, effect.next_fee_nonce, effect.transition.next_nonce), (100_000, 4, 10));
    assert!(effect.transition.matches_new_slh(&new));
    assert_eq!(effect.utxos.remove, funds);
    assert_eq!(effect.utxos.add[&TransactionOutpoint::new(raw.id(), 0)].amount, 99_900_000);
    assert!(accept(&mut ledger, 51, 60).is_err());
    assert!(!ledger.undo(&Effect { fee: 0, ..effect.clone() }));
    assert!(ledger.undo(&effect));
    assert!(ledger.effect().is_none());
    accept(&mut ledger, 51, 60).unwrap();
    assert_eq!(ledger.effect(), Some(&effect));
}

#[test]
fn isolated_recovery_paid_split_freeze_then_successor() {
    use kaspa_consensus_core::{
        hashing::sighash::Mldsa87SigHashReusedValuesUnsync,
        pq_accounts::native::{
            self,
            recovery_fee::{
                transport::{ActivationView, Block, Current, FreezeEffect, FreezeView, Parent, payload},
                transport_capacity::{Budget, Reservations, Resources},
            },
        },
    };
    use misaka_pq_auth::governance_draft::{Authority as Purpose, EmergencyPlan, FrozenDecision, Seat, transport::package};
    let h = Hash64::from_u64_word;
    let (mut params, mut window) = profile();
    let pairs = [10u8, 11, 12, 13].map(|i| KG::keygen_from_seed(&[i; 32], &[i + 10; 32], &[i + 20; 32]));
    let public = Box::leak(Box::new(pairs.each_ref().map(|(pk, _)| pk.clone().into_bytes())));
    params.evm_pq_launch.as_mut().unwrap().recovery_roster = public;
    window.params_id = params.consensus_params_id();
    let seats: Vec<_> =
        public.iter().enumerate().map(|(i, key)| Seat { id: h(100 + i as u64), operator: h(200 + i as u64), keys: key }).collect();
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(window.genesis));
    let plan = EmergencyPlan {
        restrictions: h(11),
        frozen_policy: h(12),
        successor_policy: h(13),
        successor_descriptor: h(14),
        minimum_notice: 2,
    };
    let base = FrozenDecision {
        network,
        genesis: window.genesis,
        parent: window.parent,
        prerequisite_state: h(2),
        prior_policy: h(4),
        generation: 1,
        roster_generation: 1,
        roster: &seats,
        proposal: h(5),
        opens_daa: 50,
        expires_daa: 55,
        activation_daa: 60,
        minimum_notice: 2,
        authority: Purpose::Halted,
    };
    let pin = plan.commitment(&base).unwrap();
    let freeze = FrozenDecision { authority: Purpose::FreezeMlDsa87 { plan: pin }, ..base };
    let stop = freeze.transcript().unwrap().0;
    let activate = FrozenDecision {
        parent: h(6),
        prerequisite_state: h(7),
        prior_policy: plan.frozen_policy,
        generation: 2,
        proposal: h(8),
        opens_daa: 61,
        expires_daa: 70,
        activation_daa: 75,
        authority: Purpose::ActivateRecovery {
            plan: pin,
            freeze_decision: stop,
            successor_policy: plan.successor_policy,
            successor_descriptor: plan.successor_descriptor,
        },
        ..base
    };
    const WIDTH: usize = 59_726;
    let mut rng = StdRng::from_seed([57; 32]);
    let mut sign = |d: &FrozenDecision<'_>| {
        let (id, domain, _) = d.transcript().unwrap();
        let signatures: Vec<_> =
            pairs[..3].iter().map(|(_, k)| k.try_sign_with_rng(&mut rng, id.as_byte_slice(), domain, false).unwrap()).collect();
        let votes: Vec<_> = signatures.iter().enumerate().map(|(i, s)| (i as u8, s.as_slice())).collect();
        package(d, &votes, WIDTH).unwrap()
    };
    let (binding, frames) = sign(&freeze);
    let (next_binding, next_frames) = sign(&activate);
    assert_eq!((frames.len(), next_frames.len()), (2, 2));
    let ml = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([66; 32]);
    let (pk, sk) = KG::keygen_from_seed(&[40; 32], &[41; 32], &[42; 32]);
    let keys = [ml.verification_key.as_slice(), &pk.into_bytes()].concat();
    let id = kaspa_hashes::blake2b_512_address_payload(ml.verification_key.as_slice());
    let (account, _) = AccountPolicy::prepare(network, id, None, &keys, false).unwrap();
    let mut registry = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(network, h(2)), None, Default::default());
    let row = [b"PQ/account/v1/".as_slice(), &internal_address(network, id)].concat();
    registry.aux.insert((212, row), borsh::to_vec(&(id, account.generation, account.key_commitment, false)).unwrap());
    let script = p2pkh_mldsa87_spk(&id.as_bytes());
    let point = TransactionOutpoint::new(h(91), 0);
    let entry = UtxoEntry::new(100_000_000, script.clone(), 22, false);
    let funds = UtxoCollection::from([(point, entry.clone())]);
    let protected = Resources([100; 6]);
    let budget = Budget {
        total: Resources([500_000; 6]),
        storage_mass: 500_000,
        reserved: Reservations { used: protected, tb1: protected, court: protected, gc2: protected, storage_mass: 400 },
        opens_daa: 50,
        expires_daa: 75,
        ml_verify_work: 1,
        slh_verify_work: 100,
    };
    let empty = HashSet::new();
    let parent = Parent {
        current: Current::Normal,
        window,
        selected_parent: window.parent,
        prerequisite_state: freeze.prerequisite_state,
        policy: freeze.prior_policy,
        generation: 1,
        enrolled_plan: pin,
        registry: &registry,
        utxos: &funds,
        spendable: &funds,
        decisions: &empty,
        txids: &empty,
        budget: &budget,
    };
    let block = Block { parent, decision: freeze, binding, frames: &frames, max_frame_bytes: WIDTH };
    let view = FreezeView { block, plan };
    let (mut validator, _) = super::tests::fixture();
    validator.native_pq_from_daa = Some(10);
    validator.mass_calculator = MassCalculator::new_with_consensus_params(&params);
    let make = |p, amount, body| {
        Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(p, vec![], u64::MAX, 1)],
            vec![TransactionOutput::new(amount, script.clone())],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            body,
        )
    };
    let mut raw = make(point, 99_800_000, payload(binding));
    let unsigned = PopulatedTransaction::new(&raw, vec![entry.clone()]);
    raw.set_mass(validator.mass_calculator.calc_contextual_masses(&unsigned).unwrap().storage_mass);
    let digest = account.operation_message(native::digest(network, &unsigned, 0, &Mldsa87SigHashReusedValuesUnsync::new()));
    let sig = libcrux_ml_dsa::ml_dsa_87::sign(&ml.signing_key, digest.as_byte_slice(), native::DOMAIN, [62; 32]).unwrap();
    raw.inputs[0].signature_script = [native::MAGIC.as_slice(), &keys, sig.as_slice()].concat();
    raw.finalize();
    let tx = PopulatedTransaction::new(&raw, vec![entry]);
    let mut partial = FreezeLedger::new(FreezeView { block: Block { frames: &frames[..1], ..block }, plan });
    assert!(validator.accept_isolated_freeze_v1(&params, &mut partial, &tx, 51, 0, 51).is_err());
    assert!(partial.effect().is_none());
    assert!(partial.accepted_votes().is_none());
    let mut broken = frames.clone();
    *broken.last_mut().unwrap().last_mut().unwrap() ^= 1;
    let tampered = FreezeView { block: Block { frames: &broken, ..block }, plan };
    assert!(validator.validate_isolated_freeze_v1(&params, &tampered, &tx, 51, 0, 51, None).is_err());
    assert_eq!(validator.validate_isolated_freeze_v1(&params, &view, &tx, 51, 0, 51, None).unwrap(), 200_000);
    let mut ledger = FreezeLedger::new(view);
    validator.accept_isolated_freeze_v1(&params, &mut ledger, &tx, 51, 0, 51).unwrap();
    let prior = ledger.effect().unwrap().clone();
    assert_eq!(prior.cost.fee, 200_000);
    let accepted = HashSet::from([stop]);
    let seen = HashSet::from([raw.id()]);
    let next_parent = Parent {
        current: Current::Frozen(&prior),
        window: Window { parent: activate.parent, ..window },
        selected_parent: activate.parent,
        prerequisite_state: activate.prerequisite_state,
        policy: activate.prior_policy,
        generation: 2,
        utxos: &prior.utxos.add,
        spendable: &prior.utxos.add,
        decisions: &accepted,
        txids: &seen,
        ..parent
    };
    let next = Block { parent: next_parent, decision: activate, binding: next_binding, frames: &next_frames, max_frame_bytes: WIDTH };
    let fee = Fee {
        network,
        genesis: window.genesis,
        plan: pin,
        crypto_generation: 2,
        account,
        pre_enrolled: account,
        allowed: Operation::CryptoRecoveryActivate,
        next_nonce: 7,
        max_fee: 300_000,
        max_inputs: 1,
        max_outputs: 1,
    };
    let missing = Block { parent: Parent { decisions: &empty, ..next_parent }, ..next };
    assert!(ActivationView::new(&params, missing, fee, &view, &prior).is_err());
    let swapped = FreezeEffect { accepted: 52, ..prior.clone() };
    assert!(ActivationView::new(&params, next, fee, &view, &swapped).is_err());
    let already = FreezeView { block: Block { parent: Parent { current: Current::Frozen(&prior), ..parent }, ..block }, plan };
    assert!(validator.validate_isolated_freeze_v1(&params, &already, &tx, 51, 0, 51, None).is_err());
    let active = ActivationView::new(&params, next, fee, &view, &prior).unwrap();
    let out = TransactionOutpoint::new(raw.id(), 0);
    let change = prior.utxos.add[&out].clone();
    let mut paid = make(out, 99_600_000, payload(next_binding));
    let unsigned = PopulatedTransaction::new(&paid, vec![change.clone()]);
    paid.set_mass(validator.mass_calculator.calc_contextual_masses(&unsigned).unwrap().storage_mass);
    let terms = Terms { operation: Operation::CryptoRecoveryActivate, nonce: 7, fee_limit: 250_000, expires_daa: 70 };
    let digest = terms.digest(&active, &unsigned, 62).unwrap();
    let signature = sk.try_sign_with_rng(&mut rng, digest.as_byte_slice(), DOMAIN, false).unwrap();
    paid.inputs[0].signature_script = Witness { terms, keys: &keys, signature: &signature }.encode().unwrap();
    paid.finalize();
    let tx = PopulatedTransaction::new(&paid, vec![change]);
    let crowded = Budget { reserved: Reservations { court: Resources([15_000; 6]), ..budget.reserved }, ..budget };
    let over = Block { parent: Parent { budget: &crowded, ..next_parent }, ..next };
    let mut full = ActivationLedger::new(ActivationView::new(&params, over, fee, &view, &prior).unwrap());
    assert!(validator.accept_isolated_activation_v1(&params, &mut full, &tx, 62, 0, 62).is_err());
    assert!(full.effect().is_none());
    let mut pending = ActivationLedger::new(active);
    let accept = |l: &mut ActivationLedger<'_>| validator.accept_isolated_activation_v1(&params, l, &tx, 62, 0, 62);
    accept(&mut pending).unwrap();
    let effect = pending.effect().unwrap().clone();
    assert_eq!((effect.next_fee_nonce, effect.cost.fee, effect.activation, effect.generation), (8, 200_000, 75, 3));
    assert_eq!(effect.utxos.remove, prior.utxos.add);
    assert_eq!(effect.cost.slh_verifications, 14);
    let scheduled = Block { parent: Parent { current: Current::Scheduled(&effect), ..next_parent }, ..next };
    assert!(ActivationView::new(&params, scheduled, fee, &view, &prior).is_err());
    assert!(accept(&mut pending).is_err());
    assert!(pending.undo(&effect));
    assert!(pending.accepted_votes().is_none());
    accept(&mut pending).unwrap();
    assert_eq!(pending.effect(), Some(&effect));
    // The accepting keys are selected-state fixtures. Reopen the real stores
    // and resolve ordinal zero to transaction one in the containing block.
    use crate::model::stores::{
        acceptance_data::DbAcceptanceDataStore,
        block_transactions::DbBlockTransactionsStore,
        headers::DbHeadersStore,
        palw_state_v2::DbPalwStateV2Store,
        selected_chain::{DbSelectedChainStore, SelectedChainStore},
    };
    use crate::processes::palw_positive_journal_v2::{PositiveJournalAcceptedReadLimitsV2, PositiveJournalAcceptedReaderV2};
    use kaspa_consensus_core::ChainPath;
    use kaspa_consensus_core::{
        acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData},
        block::Block as NativeBlock,
        header::Header,
        merkle::calc_hash_merkle_root,
        subnets::SUBNETWORK_ID_COINBASE,
    };
    use kaspa_database::prelude::{CachePolicy, ConnBuilder};
    use misaka_palw_positive_contract::rows::{AcceptedOrigin, NativeHash64};
    use parking_lot::RwLock;
    use rocksdb::WriteBatch;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let open = || ConnBuilder::default().with_files_limit(10).with_db_path(dir.path().to_owned()).build().unwrap();
    let carrier = |tx: &Transaction, parent: Hash64, daa| {
        let coinbase = Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_COINBASE, 0, vec![1]);
        let txs = vec![coinbase, tx.clone()];
        let mut header = Header::from_precomputed_hash(h(0), vec![parent]);
        header.daa_score = daa;
        header.hash_merkle_root = calc_hash_merkle_root(txs.iter());
        header.finalize();
        NativeBlock::new(header, txs)
    };
    let first = carrier(&raw, freeze.parent, 51);
    let second = carrier(&paid, activate.parent, 62);
    let accepting_header = |container: &NativeBlock| {
        let mut header = Header::from_precomputed_hash(h(0), vec![container.hash()]);
        header.daa_score = container.header.daa_score;
        header.blue_score = header.daa_score + 1;
        header.finalize();
        header
    };
    let first_accept = accepting_header(&first);
    let second_accept = accepting_header(&second);
    let origin = |accepting: &Header, body: &NativeBlock| AcceptedOrigin {
        accepting_block: NativeHash64(accepting.hash.as_bytes()),
        carrier_block: NativeHash64(body.hash().as_bytes()),
        carrier_transaction: NativeHash64(body.transactions[1].id().as_bytes()),
        accepted_tx_ordinal: 0,
        event_ordinal: 0,
        accepted_daa: accepting.daa_score,
        accepted_blue_score: accepting.blue_score,
    };
    let frozen_origin = origin(&first_accept, &first);
    let successor_origin = origin(&second_accept, &second);
    let mut forged = first.transactions.to_vec();
    forged[1].inputs[0].signature_script[0] ^= 1;
    assert_eq!(forged[1].id(), raw.id());
    let forged = NativeBlock::from_arcs(first.header.clone(), forged);
    const LIMIT: u64 = 500_000;
    {
        let db = open();
        let store = DbPalwStateV2Store::new(db.clone(), CachePolicy::Count(8));
        let bodies = DbBlockTransactionsStore::new(db.clone(), CachePolicy::Count(8));
        let headers = DbHeadersStore::new(db.clone(), CachePolicy::Count(8), CachePolicy::Count(8));
        let archive = DbAcceptanceDataStore::new(db.clone(), CachePolicy::Count(8));
        let mut batch = WriteBatch::default();
        let initial = batch.size_in_bytes();
        for (body, index, limit) in [(&first, 1, 100), (&forged, 1, LIMIT), (&first, 0, LIMIT), (&second, 1, LIMIT)] {
            assert!(
                store
                    .stage_isolated_recovery_votes(&mut batch, &body.transactions, index, ledger.accepted_votes().unwrap(), limit)
                    .is_err()
            );
            assert_eq!(initial, batch.size_in_bytes());
        }
        let ticket =
            store.stage_isolated_recovery_votes(&mut batch, &first.transactions, 1, ledger.accepted_votes().unwrap(), LIMIT).unwrap();
        drop(batch);
        drop(ticket);
        let mut selected = DbSelectedChainStore::new(db.clone(), CachePolicy::Count(8));
        for (accepting, container, votes) in
            [(&first_accept, &first, ledger.accepted_votes().unwrap()), (&second_accept, &second, pending.accepted_votes().unwrap())]
        {
            let mut batch = WriteBatch::default();
            headers.insert_batch(&mut batch, container.hash(), container.header.clone(), 0).unwrap();
            bodies.insert_batch(&mut batch, container.hash(), container.transactions.clone()).unwrap();
            let entry = AcceptedTxEntry { transaction_id: container.transactions[1].id(), index_within_block: 1 };
            let group = MergesetBlockAcceptanceData { block_hash: container.hash(), accepted_transactions: vec![entry] };
            archive.insert_batch(&mut batch, accepting.hash, vec![group].into()).unwrap();
            headers.insert_batch(&mut batch, accepting.hash, accepting.clone().into(), 0).unwrap();
            if accepting.hash == first_accept.hash {
                selected.init_with_pruning_point(&mut batch, accepting.hash).unwrap();
            } else {
                selected.apply_changes(&mut batch, &ChainPath { removed: vec![], added: vec![accepting.hash] }).unwrap();
            }
            let before_votes = batch.size_in_bytes();
            let ticket = store.stage_isolated_recovery_votes(&mut batch, &container.transactions, 1, votes, LIMIT).unwrap();
            assert!(batch.size_in_bytes() > before_votes, "an abandoned batch must not publish votes");
            db.write(batch).unwrap();
            drop(ticket);
        }
    }
    let db = open();
    let store = DbPalwStateV2Store::new(db.clone(), CachePolicy::Count(8));
    let bodies = DbBlockTransactionsStore::new(db.clone(), CachePolicy::Count(8));
    let headers = DbHeadersStore::new(db.clone(), CachePolicy::Count(8), CachePolicy::Count(8));
    let archive = DbAcceptanceDataStore::new(db.clone(), CachePolicy::Count(8));
    let selected = RwLock::new(DbSelectedChainStore::new(db.clone(), CachePolicy::Count(8)));
    let limits = PositiveJournalAcceptedReadLimitsV2 {
        max_mergeset: 2,
        max_accepted: 8,
        max_carrier_txs: 8,
        max_canonical_bytes: LIMIT,
        max_merkle_workspace_bytes: LIMIT,
    };
    let restore = |origin, width, limits| {
        let guard = selected.read();
        let reader = PositiveJournalAcceptedReaderV2::new(&headers, &archive, &bodies, &guard, &params, limits).unwrap();
        store.with_isolated_recovery(&reader, origin, width, |tx, votes| (tx.clone(), votes))
    };
    for wrong in [
        AcceptedOrigin { accepted_tx_ordinal: 1, ..frozen_origin },
        AcceptedOrigin { event_ordinal: 1, ..frozen_origin },
        AcceptedOrigin { carrier_block: successor_origin.carrier_block, ..frozen_origin },
        AcceptedOrigin { accepted_daa: 52, ..frozen_origin },
        AcceptedOrigin { carrier_transaction: successor_origin.carrier_transaction, ..frozen_origin },
    ] {
        assert!(restore(wrong, WIDTH, limits).is_err());
    }
    assert!(restore(frozen_origin, WIDTH - 1, limits).is_err());
    assert!(restore(frozen_origin, WIDTH, PositiveJournalAcceptedReadLimitsV2 { max_carrier_txs: 1, ..limits }).is_err());
    let (first_fee, a) = restore(frozen_origin, WIDTH, limits).unwrap().unwrap();
    let (second_fee, b) = restore(successor_origin, WIDTH, limits).unwrap().unwrap();
    let change_branch = |removed, added| {
        let mut batch = WriteBatch::default();
        let mut write = selected.write();
        write.apply_changes(&mut batch, &ChainPath { removed: vec![removed], added: vec![added] }).unwrap();
        db.write(batch).unwrap();
    };
    change_branch(second_accept.hash, h(154));
    assert!(restore(successor_origin, WIDTH, limits).is_err());
    assert!(restore(frozen_origin, WIDTH, limits).unwrap().is_some());
    change_branch(h(154), second_accept.hash);
    let (restored_fee, restored_votes) = restore(successor_origin, WIDTH, limits).unwrap().unwrap();
    assert_eq!(kaspa_consensus_core::hashing::tx::hash(&restored_fee), kaspa_consensus_core::hashing::tx::hash(&second_fee));
    assert_eq!(restored_votes.frames(), b.frames());
    let restored = FreezeView { block: Block { frames: a.frames(), binding: a.binding(), ..block }, plan };
    let mut replay = FreezeLedger::new(restored);
    let first_tx = PopulatedTransaction::new(&first_fee, vec![funds[&point].clone()]);
    validator.accept_isolated_freeze_v1(&params, &mut replay, &first_tx, 51, 0, 51).unwrap();
    let replayed = replay.effect().unwrap();
    assert_eq!(replayed, &prior);
    let restored_parent =
        Parent { current: Current::Frozen(replayed), utxos: &replayed.utxos.add, spendable: &replayed.utxos.add, ..next_parent };
    let second_block = Block { parent: restored_parent, frames: b.frames(), binding: b.binding(), ..next };
    let mut replay = ActivationLedger::new(ActivationView::new(&params, second_block, fee, &restored, replayed).unwrap());
    let second_tx = PopulatedTransaction::new(&restored_fee, vec![replayed.utxos.add[&out].clone()]);
    validator.accept_isolated_activation_v1(&params, &mut replay, &second_tx, 62, 0, 62).unwrap();
    assert_eq!(replay.effect(), Some(&effect));
    let mut duplicate = WriteBatch::default();
    duplicate.put(b"unrelated", b"preserve");
    let initial = duplicate.size_in_bytes();
    assert!(
        store.stage_isolated_recovery_votes(&mut duplicate, &second.transactions, 1, replay.accepted_votes().unwrap(), 1).is_err()
    );
    assert_eq!(initial, duplicate.size_in_bytes());
    let ticket =
        store.stage_isolated_recovery_votes(&mut duplicate, &second.transactions, 1, replay.accepted_votes().unwrap(), LIMIT).unwrap();
    assert_eq!(initial, duplicate.size_in_bytes());
    drop(duplicate);
    drop(ticket);
    assert!(replay.undo(&effect));
    assert!(replay.accepted_votes().is_none());
    assert!(ActivationView::new(&params, missing, fee, &restored, replayed).is_err());
    eprintln!("split recovery freeze={:?} activation={:?}", prior.cost, effect.cost);
}
