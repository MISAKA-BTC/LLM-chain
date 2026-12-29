use super::*;
use crate::model::stores::{
    isolated_recovery_v2::{Journal, Origin, OriginalView, RegisteredHistory, SpendSwitch},
    utxo_set::UtxoSetStore,
};
use kaspa_database::prelude::{ConnBuilder, DB};
mod payments;

fn snapshot(db: &DB) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut rows = db.raw_iterator();
    rows.seek_to_first();
    let mut snapshot = Vec::new();
    while rows.valid() {
        snapshot.push((rows.key().unwrap().to_vec(), rows.value().unwrap().to_vec()));
        rows.next();
    }
    rows.status().unwrap();
    snapshot
}

const SWITCH_WRITER: &str = "MISAKA_TEST_PRIVATE_OWNER_EXIT_AFTER_SWITCH";
const LIMIT: u64 = 500_000;
fn origin(parent: Hash64, block: Hash64, ordinal: u32) -> Origin {
    Origin { parent, accepting: block, carrier: block, ordinal }
}
use fips205::slh_dsa_shake_256s::PrivateKey;
use kaspa_consensus_core::{constants::TX_VERSION, header::Header, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
use misaka_pq_auth::account::recovery_window::signed;
use std::{collections::BTreeSet, io};

struct View<'a> {
    history: &'a BTreeSet<Hash64>,
    anchor: (Hash64, Hash64, u64),
    parent: Hash64,
    active: (Hash64, u64),
    funds: &'a UtxoCollection,
    payer: AccountPolicy,
    registration: Option<owner::Registration>,
    successor: Option<owner::spend::Active>,
}

impl Selected for View<'_> {
    fn parent(&self) -> Hash64 {
        self.parent
    }
    fn policy_generation(&self) -> io::Result<(Hash64, u64)> {
        Ok(self.active)
    }
    fn contains(&self, block: Hash64) -> io::Result<bool> {
        Ok(self.history.contains(&block))
    }
    fn anchor_daa(&self, block: Hash64, state: Hash64) -> io::Result<Option<u64>> {
        Ok(((block, state) == (self.anchor.0, self.anchor.1)).then_some(self.anchor.2))
    }
    fn payer_account(&self, owner: Hash64) -> io::Result<Option<AccountPolicy>> {
        Ok((owner == self.payer.owner).then_some(self.payer))
    }
    fn owner_registration(&self, subject: Hash64, anchor: Hash64) -> std::io::Result<Option<owner::Registration>> {
        Ok(self.registration.filter(|_| subject == self.payer.owner && anchor == h(50)))
    }
    fn active_successor(&self, subject: Hash64) -> io::Result<Option<owner::spend::Active>> {
        Ok(self.successor.filter(|_| subject == self.payer.owner))
    }
    fn ordinary_funds(&self, point: &TransactionOutpoint, _: u64) -> io::Result<Option<UtxoEntry>> {
        Ok(self.funds.get(point).cloned())
    }
}

fn paid(
    params: &Params,
    policy: &Policy<'_>,
    keys: &[u8],
    signer: &PrivateKey,
    rng: &mut StdRng,
    point: TransactionOutpoint,
    entry: &UtxoEntry,
    payload: Vec<u8>,
    expires_daa: u64,
    daa: u64,
    owner_action: bool,
) -> Transaction {
    let mut witness =
        FeeWitness { nonce: policy.payer.next_nonce, expires_daa, fee_limit: 100_000, keys, signature: &[0; SIGNATURE_BYTES] };
    let encode = |w: &FeeWitness<'_>| if owner_action { w.encode_owner().unwrap() } else { w.encode().unwrap() };
    let mut tx = Transaction::new(
        TX_VERSION,
        vec![TransactionInput::new(point, encode(&witness), 0, 1)],
        vec![TransactionOutput::new(entry.amount - 100_000, entry.script_public_key.clone())],
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        payload,
    );
    let mass = MassCalculator::new_with_consensus_params(params)
        .calc_contextual_masses(&PopulatedTransaction::new(&tx, vec![entry.clone()]))
        .unwrap();
    tx.set_mass(mass.storage_mass);
    let (message, domain) = if owner_action {
        (witness.owner_digest(&policy.payer, &tx, entry, daa).unwrap(), owner::DOMAIN)
    } else {
        (witness.digest(&policy.payer, &tx, entry, daa).unwrap(), FEE_DOMAIN)
    };
    let signature = signer.try_sign_with_rng(rng, message.as_byte_slice(), domain, false).unwrap();
    witness.signature = &signature;
    tx.inputs[0].signature_script = encode(&witness);
    tx
}

#[test]
fn paid_owner_window_after_both_seven_seat_decisions() {
    let pairs = [1u8, 2, 3, 4, 5, 6, 7].map(|n| KG::keygen_from_seed(&[n; 32], &[n + 10; 32], &[n + 20; 32]));
    let enrolled_keys: &'static [[u8; 64]; 7] = Box::leak(Box::new(pairs.each_ref().map(|(key, _)| key.clone().into_bytes())));
    let roster = enrolled_keys
        .iter()
        .enumerate()
        .map(|(i, keys)| Seat { id: h(i as u64 + 1), operator: h(i as u64 + 20), keys })
        .collect::<Vec<_>>();
    let mut params = DEVNET_PARAMS;
    params.max_block_mass = 500_000;
    params.pq_enforcement = PqEnforcementMode::Consensus;
    params.pq_activation_daa_score = 0;
    params.evm_pq_launch = Some(LaunchRules {
        falcon: None,
        activation_daa: 10,
        slh_verify_gas: 1.try_into().unwrap(),
        contracts: &[],
        legacy_reserved: &[],
        recovery_roster: enrolled_keys,
        recovery_generation: 3,
    });
    let genesis = params.genesis.hash;
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(genesis));
    let (payer_public, payer_secret) = KG::keygen_from_seed(&[31; 32], &[32; 32], &[33; 32]);
    let ml = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([34; 32]);
    let keys = [ml.verification_key.as_slice(), &payer_public.into_bytes()].concat();
    let owner = kaspa_hashes::blake2b_512_address_payload(ml.verification_key.as_slice());
    let (payer, _) = AccountPolicy::prepare(network, owner, None, &keys, true).unwrap();
    let context = Context {
        network,
        genesis,
        plan: h(100),
        crypto_generation: 6,
        account: payer,
        pre_enrolled: payer,
        allowed: Operation::CryptoRecoveryActivate,
        next_nonce: 0,
        max_fee: 100_000,
        max_inputs: 1,
        max_outputs: 1,
    };
    let initial_plan = EmergencyPlan {
        restrictions: h(200),
        frozen_policy: h(201),
        successor_policy: h(202),
        successor_descriptor: h(203),
        minimum_notice: 3,
    };
    // Retain both decisions and the owner operations until the history window closes.
    let total = Resources([500_000, 500_000, 500_000, 500_000, 500_000, 2 << 20]);
    let policy = Policy { plan: &initial_plan, enrolled: h(100), payer: context, total, storage_mass: 500_000, slh_verify_work: 127 };
    let plan = EmergencyPlan { restrictions: policy.restrictions().unwrap(), ..initial_plan };
    let mut freeze = FrozenDecision {
        network,
        genesis,
        parent: h(50),
        prerequisite_state: h(51),
        prior_policy: h(52),
        generation: 6,
        roster_generation: 3,
        roster: &roster,
        proposal: h(53),
        opens_daa: 50,
        expires_daa: 60,
        activation_daa: 63,
        minimum_notice: 3,
        authority: Authority::FreezeMlDsa87 { plan: h(100) },
    };
    let enrolled = plan.commitment(&freeze).unwrap();
    freeze.authority = Authority::FreezeMlDsa87 { plan: enrolled };
    let mut policy = Policy { plan: &plan, enrolled, payer: Context { plan: enrolled, ..context }, ..policy };
    let zero = Resources([0; 6]);
    let mut reserved = Reservations { used: zero, tb1: zero, court: zero, gc2: zero, storage_mass: 0 };

    let mut history = BTreeSet::from([freeze.parent]);
    let mut parent = freeze.parent;
    let branch = |parent| Window { genesis, params_id: params.consensus_params_id(), parent, opens_daa: 50, closes_daa: 100 };
    let mut rng = StdRng::from_seed([38; 32]);
    let mut validator = TransactionValidator::new_for_tests(4, 4, 16_384, 256, 100, 10, 32, Default::default())
        .with_lifecycle_undecodable_tolerated_for_tests(false)
        .with_native_pq_activation(Some(10));
    validator.pq_enforcement = PqEnforcementMode::Consensus;
    validator.mass_calculator = MassCalculator::new_with_consensus_params(&params);
    let (cancellation_key, cancellation) = KG::keygen_from_seed(&[40; 32], &[41; 32], &[42; 32]);
    let (replacement, successor) = KG::keygen_from_seed(&[43; 32], &[44; 32], &[45; 32]);
    let new = replacement.into_bytes();
    let terms = signed::Terms {
        network,
        genesis,
        plan: enrolled,
        successor_policy: plan.successor_policy,
        account: payer,
        cancellation_key: cancellation_key.into_bytes(),
        wait: 3,
        max_lifetime: 12,
    };
    let consent = terms.consent_id().unwrap();
    let ml_sig = libcrux_ml_dsa::ml_dsa_87::sign(&ml.signing_key, consent.as_byte_slice(), signed::CONSENT, [46; 32]).unwrap();
    let sig = payer_secret.try_sign_with_rng(&mut rng, consent.as_byte_slice(), signed::CONSENT, false).unwrap();
    let both = [ml_sig.as_slice(), &sig].concat();
    let cancel_key = cancellation.try_sign_with_rng(&mut rng, consent.as_byte_slice(), signed::CANCEL_POSSESSION, false).unwrap();
    let registration = owner::Registration {
        initial_nonce: 7,
        consent,
        payment: owner::payment_id(&policy, consent).unwrap(),
        dependencies_healthy: true,
        recovery_healthy: true,
        cancellation_healthy: true,
        active: true,
        payer_healthy: true,
    };
    let mut funds = UtxoCollection::new();
    let mut point = TransactionOutpoint::new(h(80), 0);
    funds.insert(point, UtxoEntry::new(100_000_000, p2pkh_mldsa87_spk(&owner.as_bytes()), 1, false));
    // The child uses only a fresh sibling of the reference DB. It exits
    // after write returns, skipping destructors and any clean DB close.
    const CRASH_WRITER: &str = "MISAKA_TEST_PRIVATE_OWNER_EXIT_AFTER_REQUEST";
    let child = std::env::var_os(CRASH_WRITER).is_some();
    let switching = std::env::var_os(SWITCH_WRITER).is_some();
    assert!(!(child && switching));
    let dir = (!child && !switching).then(kaspa_database::utils::get_kaspa_tempdir);
    let base = dir.as_ref().map(|d| d.path().to_owned()).unwrap_or_else(|| std::env::current_dir().unwrap());
    let path = base.join(if child {
        "interrupted"
    } else if switching {
        "switch"
    } else {
        "reference"
    });
    std::fs::create_dir(&path).unwrap();
    let connect = || ConnBuilder::default().with_files_limit(10).with_db_path(path.clone()).build().unwrap();
    let grant =
        owner::Grant { anchor: freeze.parent, consent, payment: registration.payment, initial_nonce: registration.initial_nonce };
    {
        let db = connect();
        let mut journal = Journal::new(db.clone());
        assert!(journal.restore_enrollment(grant, terms).is_err());
        let mut broken = both.clone();
        broken[0] ^= 1;
        assert!(journal.register_owner(grant, terms, &keys, &broken, &cancel_key, LIMIT).is_err());
        let batch = journal.register_owner(grant, terms, &keys, &both, &cancel_key, LIMIT).unwrap();
        assert!(journal.restore_enrollment(grant, terms).is_err());
        eprintln!("owner enrollment batch_bytes={}", batch.size_in_bytes());
        db.write(batch).unwrap();
        assert!(journal.register_owner(grant, terms, &keys, &both, &cancel_key, LIMIT).is_err());
    }
    let db = connect();
    let mut journal = Journal::new(db.clone());
    assert!(journal.restore_enrollment(owner::Grant { anchor: h(999), ..grant }, terms).is_err());
    assert!(journal.restore_enrollment(owner::Grant { initial_nonce: 8, ..grant }, terms).is_err());
    assert!(journal.restore_enrollment(owner::Grant { payment: h(999), ..grant }, terms).is_err());
    let enrollment = journal.restore_enrollment(grant, terms).unwrap();
    assert_eq!(enrollment.id(), consent);
    journal.funds().write_many(&[(point, funds[&point].clone())]).unwrap();
    let funding = funds.clone();
    let mut originals = Vec::new();
    let mut current = State::new(0);
    let mut decision = freeze;
    for phase in [0u64, 1] {
        let start = 50 + 20 * phase;
        let ballot = Ballot::new(&decision, &plan, enrolled, start + 1).unwrap();
        for (index, seat) in [3u8, 0, 6, 1, 4, 255].into_iter().enumerate() {
            let daa = start + index as u64 + 1;
            let payload = if seat == 255 {
                transport_v2::apply_payload(ballot.id(), 0b1011011)
            } else {
                let sig =
                    pairs[seat as usize].1.try_sign_with_rng(&mut rng, ballot.id().as_byte_slice(), ballot.domain(), false).unwrap();
                vote_payload(ballot.id(), seat, &sig).unwrap()
            };
            let entry = funds[&point].clone();
            let raw = paid(&params, &policy, &keys, &payer_secret, &mut rng, point, &entry, payload, decision.expires_daa, daa, false);
            let tx = PopulatedTransaction::new(&raw, vec![entry]);
            let view = View {
                history: &history,
                anchor: (decision.parent, decision.prerequisite_state, start),
                parent,
                active: (decision.prior_policy, decision.generation),
                funds: &funds,
                payer,
                registration: Some(registration),
                successor: None,
            };
            let block_id = h(300 + daa);
            let block =
                Block { window: branch(parent), block: block_id, containing_daa: daa, accepting_daa: daa, reserved, selected: &view };
            let effect = validator
                .accept_isolated_recovery_v2(
                    &params,
                    &current,
                    &policy,
                    &block,
                    &FundingFixture::new(&block).at(&funds),
                    &decision,
                    &tx,
                    0,
                    None,
                )
                .unwrap();
            originals.push((origin(parent, block_id, 0), raw.clone(), history.clone(), decision, policy.payer, reserved, daa, start));
            reserved.used.0[5] += effect.required.0[5];
            let batch = journal.attach(origin(parent, block_id, 0), &raw, &current, &effect, LIMIT).unwrap();
            db.write(batch).unwrap();
            effect.apply(&mut current, &mut funds).unwrap();
            assert_eq!(journal.read().unwrap(), Some((block_id, current.clone())));
            policy.payer.next_nonce = current.nonce();
            point = TransactionOutpoint::new(raw.id(), 0);
            history.insert(block_id);
            parent = block_id;
        }
        policy.payer.crypto_generation += 1;
        if phase == 0 {
            parent = h(70);
            history.insert(parent);
            decision = FrozenDecision {
                parent,
                prerequisite_state: h(71),
                prior_policy: plan.frozen_policy,
                generation: 7,
                opens_daa: 70,
                expires_daa: 80,
                activation_daa: 83,
                authority: Authority::ActivateRecovery {
                    plan: enrolled,
                    freeze_decision: ballot.id(),
                    successor_policy: plan.successor_policy,
                    successor_descriptor: plan.successor_descriptor,
                },
                ..freeze
            };
        }
    }
    assert_eq!(current.freeze().unwrap().votes.len(), 5);
    assert_eq!(current.successor().unwrap().votes.len(), 5);
    assert_eq!(current.nonce(), 12);
    assert_eq!(funds[&point].amount, 98_800_000);

    drop(journal);
    drop(db);
    let before_funds = funds.clone();
    let view = View {
        history: &history,
        parent,
        active: (plan.successor_policy, 8),
        anchor: (h(70), h(71), 70),
        funds: &before_funds,
        payer,
        registration: Some(registration),
        successor: None,
    };
    let block = Block { window: branch(parent), block: h(400), containing_daa: 84, accepting_daa: 84, reserved, selected: &view };
    let open = |b: &Block<'_>| owner::Ledger::open(&params, &policy, b, current.clone(), &enrollment);
    let missing = View { registration: None, ..view };
    assert!(open(&Block { selected: &missing, ..block }).is_err());
    let wrong = View { registration: Some(owner::Registration { payment: h(42), ..registration }), ..view };
    assert!(open(&Block { selected: &wrong, ..block }).is_err());
    let mut ledger = open(&block).unwrap();
    let before = ledger.clone();
    let shifted = View { registration: Some(owner::Registration { initial_nonce: 8, ..registration }), ..view };
    let changed_nonce = Block { selected: &shifted, ..block };
    let expires = 96;
    let request = ledger.request(&params, &policy, &block, &enrollment, expires, &new).unwrap();
    assert!(ledger.request(&params, &policy, &changed_nonce, &enrollment, expires, &new).is_err());
    let id = request.id;
    let auth = payer_secret.try_sign_with_rng(&mut rng, id.as_byte_slice(), signed::REQUEST, false).unwrap();
    let possession = successor.try_sign_with_rng(&mut rng, id.as_byte_slice(), signed::REQUEST_POSSESSION, false).unwrap();
    let proof = signed::Proof { successor: &new, authorization: &auth, possession: &possession };
    let payload = owner::payload(owner, signed::Signed::Request { expires, proof }).unwrap();
    let raw = paid(&params, &policy, &keys, &payer_secret, &mut rng, point, &funds[&point], payload, expires, 84, true);
    assert!(owner::is_frame(&raw));
    assert!(!transport_v2::is_frame(&raw));
    assert!(!kaspa_consensus_core::pq_accounts::native::recovery_fee::is_isolated_v1_frame(&raw));
    assert_eq!(validator.validate_tx_in_isolation(&raw), Err(TxRuleError::TooBigSignatureScript(0, 16_384)));
    let accept = |ledger: &mut owner::Ledger,
                  funds: &mut UtxoCollection,
                  p: &Policy<'_>,
                  b: &Block<'_>,
                  raw: &Transaction,
                  entry: &UtxoEntry| {
        let tx = PopulatedTransaction::new(raw, vec![entry.clone()]);
        let selected = funds.clone();
        validator.accept_isolated_owner_window(
            &params,
            ledger,
            funds,
            p,
            b,
            &FundingFixture::new(b).at(&selected),
            2,
            &enrollment,
            &tx,
            0,
            None,
        )
    };
    let mut held = FundingFixture::new(&block);
    held.protect(point);
    let owner_tx = PopulatedTransaction::new(&raw, vec![before_funds[&point].clone()]);
    assert!(matches!(validator.accept_isolated_owner_window(&params,&mut ledger,&mut funds,&policy,&block,
        &held.at(&before_funds),2,&enrollment,&owner_tx,0,None),Err(TxRuleError::SpendsLockedPalwEscrow(id)) if id == point));
    assert_eq!((&ledger, &funds), (&before, &before_funds));
    let mut bad = raw.clone();
    *bad.inputs[0].signature_script.last_mut().unwrap() ^= 1;
    bad.finalize();
    assert_eq!(bad.payload, raw.payload);
    assert!(bad.id_is_current() && owner::is_frame(&bad));
    let mut truncated = raw.clone();
    truncated.payload.pop();
    truncated.finalize();
    assert!(!owner::is_frame(&truncated));
    let busy = Block { reserved: Reservations { court: Resources([0, 0, 499_999, 0, 0, 0]), ..reserved }, ..block };
    let mut wrong_body = raw.payload.clone();
    *wrong_body.last_mut().unwrap() ^= 1;
    let bad_owner = paid(&params, &policy, &keys, &payer_secret, &mut rng, point, &funds[&point], wrong_body, expires, 84, true);
    for (test_block, candidate) in [(&block, &bad), (&block, &truncated), (&busy, &raw), (&changed_nonce, &raw), (&block, &bad_owner)]
    {
        assert!(accept(&mut ledger, &mut funds, &policy, test_block, candidate, &before_funds[&point]).is_err());
        assert_eq!(ledger, before);
        assert_eq!(funds, before_funds);
    }
    // Force the last check in Effect::apply to fail after both signatures were verified.
    let mut collision = before_funds.clone();
    collision.insert(TransactionOutpoint::new(raw.id(), 0), before_funds[&point].clone());
    let saved = collision.clone();
    assert!(accept(&mut ledger, &mut collision, &policy, &block, &raw, &before_funds[&point]).is_err());
    assert_eq!((&ledger, &collision), (&before, &saved));
    let mut missing_funds = UtxoCollection::new();
    assert!(accept(&mut ledger, &mut missing_funds, &policy, &block, &raw, &before_funds[&point]).is_err());
    assert!(missing_funds.is_empty());
    assert_eq!(ledger, before);
    #[cfg(feature = "private-integration-config")]
    let estimate = {
        use kaspa_consensus_core::pq_accounts::wallet::isolated_owner::{PaymentOrigin, Phase, estimate_before_payment};
        let mut draft = raw.clone();
        draft.inputs[0].signature_script.clear();
        let origin = PaymentOrigin::Owner { ledger: &ledger, enrollment: &enrollment };
        let quote = |at: &Block<'_>| estimate_before_payment(&params, &policy, at, &draft, &keys, 100_000, origin);
        assert!(quote(&changed_nonce).is_err());
        assert!(quote(&busy).is_err());
        let estimate = quote(&block).unwrap();
        assert_eq!((estimate.phase, estimate.expires_daa), (Phase::Request, expires));
        let retained = PopulatedTransaction::new(&raw, vec![before_funds[&point].clone()]);
        assert_eq!(transport_v2::estimate_retained_payment(&params, &policy, &block, &retained, origin).unwrap(), estimate);
        assert_eq!((&ledger, &funds), (&before, &before_funds));
        estimate
    };
    let start = accept(&mut ledger, &mut funds, &policy, &block, &raw, &before_funds[&point]).unwrap();
    #[cfg(feature = "private-integration-config")]
    assert_eq!((estimate.fee, estimate.required), (start.fee(), start.required()));
    assert_eq!(start.required().0[2], 381);
    assert_eq!((start.fee(), ledger.fees(), ledger.payer_nonce(), ledger.owner().next_nonce()), (100_000, 100_000, 13, 8));
    let pending = ledger.clone();
    let pending_funds = funds.clone();
    assert!(accept(&mut ledger, &mut funds, &policy, &block, &raw, &before_funds[&point]).is_err());
    assert_eq!((&ledger, &funds), (&pending, &pending_funds));
    reserved.used.0[5] += start.required().0[5];
    let accepted = start.position();
    let parent_request = accepted.block;
    let first = origin(parent, parent_request, accepted.index);
    {
        let db = connect();
        let mut journal = Journal::new(db.clone());
        assert_eq!(journal.read().unwrap(), Some((parent, current.clone())));
        assert!(journal.attach_owner(first, &bad, &start, LIMIT).is_err());
        assert!(journal.attach_owner(Origin { ordinal: 3, ..first }, &raw, &start, LIMIT).is_err());
        assert!(journal.attach(first, &raw, &current, start.transport(), LIMIT).is_err());
        let abandoned = journal.attach_owner(first, &raw, &start, LIMIT).unwrap();
        let bytes = abandoned.size_in_bytes() as u64;
        drop(abandoned);
        assert!(journal.attach_owner(first, &raw, &start, bytes - 1).is_err());
        assert_eq!(journal.read().unwrap(), Some((parent, current.clone())));
        eprintln!("owner request batch_bytes={bytes}");
    }
    {
        let db = connect();
        let mut journal = Journal::new(db.clone());
        assert_eq!(journal.read().unwrap(), Some((parent, current.clone())));
        let batch = journal.attach_owner(first, &raw, &start, LIMIT).unwrap();
        db.write(batch).unwrap();
        if child {
            std::process::exit(73);
        }
        assert!(journal.read().is_err());
        assert!(journal.attach_owner(first, &raw, &start, LIMIT).is_err());
        assert!(journal.detach(first, &raw, start.transport(), LIMIT).is_err());
    }
    // Each child has its own fresh sibling DB. The second child independently
    // reconstructs both branches and exits immediately after the branch write.
    if !switching {
        let writer = |flag| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["paid_owner_window_after_both_seven_seat_decisions", "--test-threads=1", "--nocapture"])
                .current_dir(&base)
                .env(flag, "1")
                .output()
                .unwrap()
        };
        let request_exit = writer(CRASH_WRITER);
        assert_eq!(request_exit.status.code(), Some(73), "{request_exit:?}");
        eprintln!("request writer log {}", String::from_utf8_lossy(&request_exit.stderr));
        let switch_exit = writer(SWITCH_WRITER);
        assert_eq!(switch_exit.status.code(), Some(74), "{switch_exit:?}");
    }
    let interrupted = if switching { path.clone() } else { base.join("interrupted") };
    assert!(interrupted.join("CURRENT").is_file());
    let reconnect = || ConnBuilder::default().with_files_limit(10).with_db_path(interrupted.clone()).build().unwrap();
    let mut later_history = history.clone();
    later_history.insert(parent_request);
    let later = View { history: &later_history, parent: parent_request, funds: &pending_funds, ..view };
    let at =
        Block { window: branch(parent_request), block: h(401), containing_daa: 87, accepting_daa: 87, reserved, selected: &later };
    let change = TransactionOutpoint::new(start.txid(), 0);
    let entry = &pending_funds[&change];
    assert_eq!(entry.amount, 98_700_000);
    let message = signed::settlement(id, accepted);
    let sig = cancellation.try_sign_with_rng(&mut rng, message.as_byte_slice(), signed::CANCEL, false).unwrap();
    let release = payer_secret.try_sign_with_rng(&mut rng, message.as_byte_slice(), signed::FINALIZE, false).unwrap();
    let fresh = successor.try_sign_with_rng(&mut rng, message.as_byte_slice(), signed::FINAL_POSSESSION, false).unwrap();
    // Use the original historical view for each paid operation. Recreate
    // the owner projection from activation on every cold open.
    let request_policy = Policy { ..policy };
    policy.payer.next_nonce = 13;
    let prefix = originals.iter().map(|(at, tx, ..)| (*at, tx)).collect::<Vec<_>>();
    let source = RegisteredHistory {
        grant,
        terms,
        keys: &keys,
        signatures: &both,
        cancellation: &cancel_key,
        payer_nonce: 0,
        funding: &funding,
        committee: &prefix,
    };
    let committee = |state: &State, coins: &UtxoCollection, where_: Origin, signed: &Transaction| {
        let (expected, _, chain, proposal, sponsor, reservation, daa, start) =
            originals.get(state.nonce() as usize).ok_or_else(|| io::Error::other("missing original context"))?;
        if where_ != *expected {
            return Err(io::Error::other("wrong committee position"));
        }
        let selected = View {
            history: chain,
            anchor: (proposal.parent, proposal.prerequisite_state, *start),
            parent: where_.parent,
            active: (proposal.prior_policy, proposal.generation),
            funds: coins,
            payer,
            registration: Some(registration),
            successor: None,
        };
        let prior = Block {
            window: branch(where_.parent),
            block: where_.carrier,
            containing_daa: *daa,
            accepting_daa: *daa,
            reserved: *reservation,
            selected: &selected,
        };
        let context = Policy { payer: *sponsor, ..request_policy };
        let fixture = FundingFixture::new(&prior);
        let funds = fixture.at(coins);
        let original = OriginalView {
            validator: &validator,
            params: &params,
            policy: &context,
            block: &prior,
            funding: &funds,
            past_median_time: 0,
        };
        original.committee(where_, signed, state, coins, proposal)
    };
    // Authentication is bound to the direct origin, not merely a matching fee input.
    {
        let (first_vote, signed, _, proposal, sponsor, reservation, daa, start) = &originals[0];
        let chain = &originals[0].2;
        let selected = View {
            history: chain,
            anchor: (proposal.parent, proposal.prerequisite_state, *start),
            parent: first_vote.parent,
            active: (proposal.prior_policy, proposal.generation),
            funds: &funding,
            payer,
            registration: Some(registration),
            successor: None,
        };
        let context = Policy { payer: *sponsor, ..request_policy };
        let block = Block {
            window: branch(first_vote.parent),
            block: first_vote.accepting,
            containing_daa: *daa,
            accepting_daa: *daa,
            reserved: *reservation,
            selected: &selected,
        };
        let fixture = FundingFixture::new(&block);
        let coins = fixture.at(&funding);
        let original = OriginalView {
            validator: &validator,
            params: &params,
            policy: &context,
            block: &block,
            funding: &coins,
            past_median_time: 0,
        };
        for at in [Origin { carrier: h(990), ..*first_vote }, Origin { parent: h(991), ..*first_vote }] {
            assert!(original.committee(at, signed, &State::new(0), &funding, proposal).is_err());
        }
        let mismatched = Block { containing_daa: *daa - 1, ..block };
        let mixed = OriginalView { block: &mismatched, ..original };
        assert!(mixed.committee(*first_vote, signed, &State::new(0), &funding, proposal).is_err());
    }
    let replay_full = |journal: &Journal,
                       request_block: &Block<'_>,
                       settlement_block: &Block<'_>,
                       suffix: &[(Origin, &Transaction)],
                       spends: &[(Origin, &Transaction)],
                       change: Option<SpendSwitch<'_>>,
                       views: &[Block<'_>]| {
        let initial =
            |prior: &owner::Enrollment, verified| owner::Ledger::open(&params, &request_policy, request_block, verified, prior);
        journal.resume_owner(
            source,
            committee,
            initial,
            suffix,
            |prior, staged, coins, where_, signed| {
                let (p, b) = if where_.accepting == request_block.block {
                    (&request_policy, request_block)
                } else {
                    (&policy, settlement_block)
                };
                let selected = coins.clone();
                let fixture = FundingFixture::new(b);
                let funding = fixture.at(&selected);
                OriginalView { validator: &validator, params: &params, policy: p, block: b, funding: &funding, past_median_time: 0 }
                    .owner(where_, signed, prior, staged, coins)
            },
            spends,
            change,
            |prior, restored, coins, where_, signed| {
                let at = views.iter().find(|b| b.block == where_.accepting).ok_or_else(|| io::Error::other("missing spend view"))?;
                let fixture = FundingFixture::new(at);
                let funding = fixture.at(coins);
                OriginalView {
                    validator: &validator,
                    params: &params,
                    policy: &policy,
                    block: at,
                    funding: &funding,
                    past_median_time: 0,
                }
                .spend(where_, signed, prior, restored, coins)
            },
        )
    };
    let replay_branch =
        |journal: &Journal, request_block: &Block<'_>, settlement_block: &Block<'_>, suffix: &[(Origin, &Transaction)]| {
            replay_full(journal, request_block, settlement_block, suffix, &[], None, &[]).map(|(ledger, coins, mut history, _)| {
                let at = if suffix.len() > 1 { settlement_block } else { request_block };
                let mut header = Header::from_precomputed_hash(at.block, vec![at.selected.parent()]);
                let mut branch = (*view.history).clone();
                branch.extend(suffix.iter().map(|(where_, _)| where_.accepting));
                let selected = View { parent: at.block, history: &branch, successor: ledger.finalized(), ..view };
                if !suffix.is_empty() {
                    header.daa_score = request_block.accepting_daa - 1;
                    assert!(history.take_notices(&header, &selected).is_err());
                    header.daa_score = at.accepting_daa;
                    let detached = View { parent: h(902), ..view };
                    let mut other = Header::from_precomputed_hash(detached.parent, vec![]);
                    other.daa_score = header.daa_score;
                    assert!(history.take_notices(&other, &detached).is_err());
                }
                header.daa_score = at.accepting_daa;
                let read = history.read_owner_at(&header, &selected).unwrap();
                assert_eq!((read.genesis, read.owner, read.payer), (genesis, owner, payer.owner));
                assert_eq!(
                    (read.recovery_fees, read.payer_nonce, read.next_nonce),
                    (ledger.fees(), ledger.payer_nonce(), ledger.owner().next_nonce())
                );
                assert_eq!(read.native_successor_active, ledger.finalized().is_some());
                if suffix.len() == 2 {
                    // The resolution and the application must both be selected.
                    let detached = View { history: view.history, ..selected };
                    assert!(history.read_owner_at(&header, &detached).is_err());
                }
                if suffix.len() == 1 {
                    let revoked =
                        View { registration: Some(owner::Registration { recovery_healthy: false, ..registration }), ..selected };
                    let status = history.read_owner_at(&header, &revoked).unwrap();
                    assert_eq!(status.status, read.status);
                    assert!(!status.credentials.unwrap().recovery);
                    assert!(status.credentials.unwrap().cancellation);
                    let degraded =
                        View { registration: Some(owner::Registration { dependencies_healthy: false, ..registration }), ..selected };
                    let health = history.read_owner_at(&header, &degraded).unwrap().credentials.unwrap();
                    assert!(!health.sponsor && !health.recovery && !health.cancellation);
                    // The decision blocks alone are insufficient. An absent
                    // anchor or vote must not consume the notice projection.
                    let decisions = ledger.transport();
                    for absent in [
                        decisions.successor().unwrap().anchor,
                        decisions.freeze().unwrap().votes.values().next().unwrap().block,
                        decisions.successor().unwrap().votes.values().next().unwrap().block,
                    ] {
                        let mut history_gap = branch.clone();
                        assert!(history_gap.remove(&absent));
                        let gap = View { history: &history_gap, ..selected };
                        assert!(history.read_owner_at(&header, &gap).is_err());
                        assert!(history.take_notices(&header, &gap).is_err());
                    }
                    let missing = View { registration: None, ..selected };
                    assert!(history.read_owner_at(&header, &missing).is_err());
                    let switched = View { registration: Some(owner::Registration { consent: h(800), ..registration }), ..selected };
                    assert!(history.read_owner_at(&header, &switched).is_err());
                    let tip = h(915);
                    let descendant = View { parent: tip, ..selected };
                    let mut quiet = Header::from_precomputed_hash(tip, vec![at.block]);
                    quiet.daa_score = expires;
                    assert!(matches!(history.read_owner_at(&quiet, &descendant).unwrap().status, owner::Status::Eligible(_)));
                    quiet.daa_score += 1;
                    let expired = history.read_owner_at(&quiet, &descendant).unwrap();
                    assert!(matches!(expired.status, owner::Status::Expired(_)));
                    assert_eq!((expired.recovery_fees, expired.next_nonce, expired.payer_nonce), (100_000, 8, 13));
                }
                let public = history.take_notices(&header, &selected).unwrap();
                let snapshot = serde_json::to_value(&public).unwrap();
                let events = snapshot["history"]["requests"].as_array().unwrap();
                assert_eq!(events.len(), usize::from(!suffix.is_empty()));
                if let Some(application) = events.first() {
                    assert_eq!(application["accepted"]["block"], request_block.block.to_string());
                    assert_eq!(application["accepted"]["txid"], raw.id().to_string());
                    assert_eq!(application["earliest"], request_block.accepting_daa + 3);
                    assert_eq!(application["expires"], expires);
                    assert_eq!(application["nonce"], 7);
                    if suffix.len() == 1 {
                        assert!(application["resolution"].is_null());
                    } else {
                        let outcome = if ledger.owner().successor().is_some() { "finalized" } else { "cancelled" };
                        assert_eq!(application["resolution"]["outcome"], outcome);
                        assert_eq!(application["resolution"]["at"]["block"], settlement_block.block.to_string());
                    }
                }
                (ledger, coins, history.receipts)
            })
        };
    let replay = |journal: &Journal, suffix: &[(Origin, &Transaction)]| replay_branch(journal, &block, &at, suffix);
    {
        let db = reconnect();
        let mut journal = Journal::new(db.clone());
        assert!(journal.detach_registration(source, committee, LIMIT).is_err());
        if !switching {
            let reference = Journal::new(connect());
            let clean = replay(&reference, &[(first, &raw)]).unwrap();
            assert_eq!((&clean.0, &clean.1), (&pending, &pending_funds));
        }
        assert!(replay(&journal, &[]).is_err());
        assert!(replay(&journal, &[(first, &bad)]).is_err());
        assert!(replay(&journal, &[(Origin { parent: h(999), ..first }, &raw)]).is_err());
        let (restored, coins, _) = replay(&journal, &[(first, &raw)]).unwrap();
        assert_eq!((&restored, &coins), (&pending, &pending_funds));
        if !switching {
            eprintln!("owner writer_exit=73 restart_matches_clean=true nonce={} fees={}", restored.payer_nonce(), restored.fees());
        }
        // Missing, damaged and orphaned rows must never bootstrap authority.
        let key = |id: Hash64| [b"isolated/PQ02/owner/".as_slice(), id.as_byte_slice()].concat();
        let vote_key = [b"isolated/PQ02/accepted/".as_slice(), prefix[1].0.accepting.as_byte_slice()].concat();
        let saved_vote = db.get(&vote_key).unwrap().unwrap();
        let mut changed_vote = saved_vote.clone();
        *changed_vote.last_mut().unwrap() ^= 1;
        db.put(&vote_key, changed_vote).unwrap();
        assert!(replay(&journal, &[(first, &raw)]).is_err());
        db.delete(&vote_key).unwrap();
        assert!(replay(&journal, &[(first, &raw)]).is_err());
        db.put(&vote_key, saved_vote).unwrap();
        let original_key = [b"isolated/PQ02/original/".as_slice(), first.accepting.as_byte_slice()].concat();
        let saved_original = db.get(&original_key).unwrap().unwrap();
        let mut changed_original = saved_original.clone();
        *changed_original.last_mut().unwrap() ^= 1;
        db.put(&original_key, changed_original).unwrap();
        let corrupt = replay(&journal, &[(first, &raw)]).err().unwrap();
        assert!(journal.repair_originals(&corrupt, LIMIT).is_err());
        db.put(&original_key, &saved_original).unwrap();
        let intact = snapshot(&db);
        db.delete(&original_key).unwrap();
        // Two pages in acceptance order. A missing row does not excuse
        // corruption elsewhere or permit release before replaying the suffix.
        let reverse = [b"isolated/PQ02/tx/".as_slice(), prefix[1].1.id().as_byte_slice()].concat();
        let reverse_row = db.get(&reverse).unwrap().unwrap();
        db.put(&reverse, &reverse_row[1..]).unwrap();
        let corrupt = replay(&journal, &[(first, &raw)]).err().unwrap();
        assert!(journal.repair_originals(&corrupt, LIMIT).is_err());
        db.delete(&reverse).unwrap();
        let wrong = replay(&journal, &[(first, &bad)]).err().unwrap();
        assert!(journal.repair_originals(&wrong, LIMIT).is_err());
        let missing = replay(&journal, &[(first, &raw)]).err().unwrap();
        assert_eq!(missing.kind(), io::ErrorKind::WouldBlock);
        let abandoned = journal.repair_originals(&missing, LIMIT).unwrap();
        let bytes = abandoned.size_in_bytes() as u64;
        drop(abandoned);
        assert!(journal.repair_originals(&missing, bytes - 1).is_err());
        assert!(db.get(&reverse).unwrap().is_none());
        db.write(journal.repair_originals(&missing, bytes).unwrap()).unwrap();
        assert_eq!(db.get(&reverse).unwrap().unwrap(), reverse_row);
        assert!(journal.repair_originals(&missing, LIMIT).is_err());
        assert!(db.get(&original_key).unwrap().is_none());
        let resumed = Journal::new(db.clone());
        let next = replay(&resumed, &[(first, &raw)]).err().unwrap();
        db.write(resumed.repair_originals(&next, LIMIT).unwrap()).unwrap();
        assert_eq!(snapshot(&db), intact);
        let (verified, coins, _) = replay(&resumed, &[(first, &raw)]).unwrap();
        assert_eq!((&verified, &coins), (&pending, &pending_funds));
        let registration_key = b"isolated/PQ02/owner-registration-v1";
        let bytes = db.get(registration_key).unwrap().unwrap();
        let mut stale = bytes.clone();
        *stale.last_mut().unwrap() ^= 1;
        db.put(registration_key, &stale).unwrap();
        assert!(replay(&journal, &[(first, &raw)]).is_err());
        db.put(registration_key, &bytes).unwrap();
        let original = db.get(key(first.accepting)).unwrap().unwrap();
        let mut corrupted = original.clone();
        corrupted[0] ^= 1;
        db.put(key(first.accepting), &corrupted).unwrap();
        assert!(replay(&journal, &[(first, &raw)]).is_err());
        db.delete(key(first.accepting)).unwrap();
        assert!(journal.read().is_err());
        assert!(replay(&journal, &[(first, &raw)]).is_err());
        db.put(key(first.accepting), &original).unwrap();
        db.put(key(h(999)), &original).unwrap();
        assert!(replay(&journal, &[(first, &raw)]).is_err());
        db.delete(key(h(999))).unwrap();
        let mut short = pending_funds[&change].clone();
        short.amount -= 1;
        journal.funds().write_many(&[(change, short)]).unwrap();
        assert!(replay(&journal, &[(first, &raw)]).is_err());
        journal.funds().write_many(&[(change, pending_funds[&change].clone())]).unwrap();
        assert_eq!(replay(&journal, &[(first, &raw)]).unwrap().1, pending_funds);
        ledger = restored;
        funds = coins;
    }
    let complete = signed::Proof { successor: &new, authorization: &release, possession: &fresh };
    let mut cancelled = None;
    for action in
        [signed::Signed::Cancel { id, accepted, signature: &sig }, signed::Signed::Finalize { id, accepted, proof: complete }]
    {
        let cancel = matches!(action, signed::Signed::Cancel { .. });
        let payload = owner::payload(owner, action).unwrap();
        let tx = paid(&params, &policy, &keys, &payer_secret, &mut rng, change, entry, payload, expires, 87, true);
        let stale = View { history: &history, ..later };
        assert!(accept(&mut ledger, &mut funds, &policy, &Block { selected: &stale, ..at }, &tx, entry).is_err());
        assert_eq!((&ledger, &funds), (&pending, &pending_funds));
        let effect = accept(&mut ledger, &mut funds, &policy, &at, &tx, entry).unwrap();
        assert_eq!(effect.required().0[2], if cancel { 254 } else { 381 });
        assert_eq!(ledger.owner().successor(), if cancel { None } else { Some((1, request.successor_key)) });
        assert_eq!(ledger.owner().pending_at(87), Ok(None));
        assert_eq!((ledger.fees(), ledger.payer_nonce(), ledger.owner().next_nonce()), (200_000, 14, 8));
        assert_eq!(funds[&TransactionOutpoint::new(tx.id(), 0)].amount, 98_600_000);
        let done = (ledger.clone(), funds.clone());
        let last = origin(parent_request, at.block, effect.position().index);
        {
            let db = reconnect();
            let mut journal = Journal::new(db.clone());
            let batch = journal.attach_owner(last, &tx, &effect, LIMIT).unwrap();
            eprintln!("owner cancel={cancel} batch_bytes={}", batch.size_in_bytes());
            db.write(batch).unwrap();
        }
        assert!(pending.finalized().is_none());
        if cancel {
            assert!(ledger.finalized().is_none());
            cancelled = Some(ledger.clone());
        } else {
            use owner::spend;
            let active = ledger.finalized().unwrap();
            let input = TransactionOutpoint::new(tx.id(), 0);
            let coin = funds[&input].clone();
            let mut chain = later_history.clone();
            chain.insert(at.block);
            let selected =
                View { history: &chain, parent: at.block, successor: Some(active), registration: None, funds: &funds, ..view };
            let mut remaining = reserved;
            remaining.used.0[5] += effect.required().0[5];
            let pay = Block {
                window: branch(at.block),
                block: h(402),
                containing_daa: 90,
                accepting_daa: 90,
                reserved: remaining,
                selected: &selected,
            };
            let mut transfer = Transaction::new(
                TX_VERSION,
                vec![TransactionInput::new(input, spend::witness(&new, &[0; SIGNATURE_BYTES]).unwrap(), 0, 1)],
                vec![
                    TransactionOutput::new(30_000_000, p2pkh_mldsa87_spk(&h(800).as_bytes())),
                    TransactionOutput::new(40_000_000, coin.script_public_key.clone()),
                    TransactionOutput::new(28_500_000, coin.script_public_key.clone()),
                ],
                0,
                kaspa_consensus_core::subnets::SUBNETWORK_ID_NATIVE,
                0,
                vec![],
            );
            let mass =
                validator.mass_calculator.calc_contextual_masses(&PopulatedTransaction::new(&transfer, vec![coin.clone()])).unwrap();
            transfer.set_mass(mass.storage_mass);
            let digest = ledger
                .spend_digests(&params, &policy, &pay, &enrollment, &PopulatedTransaction::new(&transfer, vec![coin.clone()]))
                .unwrap()[0];
            let attempt = |state: &owner::Ledger, b: &Block<'_>, signed: &Transaction| {
                validator.accept_isolated_successor_spend(
                    &params,
                    state,
                    &policy,
                    b,
                    &FundingFixture::new(b).at(&funds),
                    2,
                    &enrollment,
                    &PopulatedTransaction::new(signed, vec![coin.clone()]),
                    0,
                    None,
                )
            };
            let wrong = successor.try_sign_with_rng(&mut rng, digest.as_byte_slice(), owner::DOMAIN, false).unwrap();
            transfer.inputs[0].signature_script = spend::witness(&new, &wrong).unwrap();
            assert!(attempt(&ledger, &pay, &transfer).is_err());
            let signature = successor.try_sign_with_rng(&mut rng, digest.as_byte_slice(), spend::DOMAIN, false).unwrap();
            transfer.inputs[0].signature_script = spend::witness(&new, &signature).unwrap();
            assert_eq!(validator.validate_tx_in_isolation(&transfer), Err(TxRuleError::TooBigSignatureScript(0, 16_384)));
            assert!(attempt(&pending, &pay, &transfer).is_err());
            assert!(attempt(cancelled.as_ref().unwrap(), &pay, &transfer).is_err());
            let mut redirected = transfer.clone();
            redirected.outputs.swap(0, 1);
            redirected.finalize();
            assert!(attempt(&ledger, &pay, &redirected).is_err());
            let mut old = transfer.clone();
            old.inputs[0].signature_script = spend::witness(keys.last_chunk::<64>().unwrap(), &signature).unwrap();
            assert!(attempt(&ledger, &pay, &old).is_err());
            for successor in [None, Some(spend::Active { history: h(999), ..active }), Some(spend::Active { generation: 0, ..active })]
            {
                let stale = View { successor, ..selected };
                assert!(attempt(&ledger, &Block { selected: &stale, ..pay }, &transfer).is_err());
            }
            let mut detached_request = chain.clone();
            detached_request.remove(&accepted.block);
            let detached = View { history: &detached_request, ..selected };
            assert!(attempt(&ledger, &Block { selected: &detached, ..pay }, &transfer).is_err());
            let excluded = View { funds: &pending_funds, ..selected };
            assert!(attempt(&ledger, &Block { selected: &excluded, ..pay }, &transfer).is_err());
            let full = Reservations { court: policy.total, ..remaining };
            assert!(attempt(&ledger, &Block { reserved: full, ..pay }, &transfer).is_err());
            let spent = attempt(&ledger, &pay, &transfer).unwrap();
            let pos = origin(at.block, pay.block, 2);
            let suffix = [(first, &raw), (last, &tx)];
            let original = {
                let db = reconnect();
                let mut journal = Journal::new(db.clone());
                let original = snapshot(&db);
                let attach = |signed: &Transaction, limit| {
                    replay_full(
                        &journal,
                        &block,
                        &at,
                        &suffix,
                        &[],
                        Some(SpendSwitch { keep: 0, replacement: &[(pos, signed)], limit }),
                        &[pay],
                    )
                };
                assert!(attach(&transfer, 1).is_err());
                assert!(attach(&old, LIMIT).is_err());
                let (_, _, mut speculative, _) = attach(&transfer, LIMIT).unwrap();
                let mut header = Header::from_precomputed_hash(at.block, vec![parent_request]);
                header.daa_score = at.accepting_daa;
                assert!(speculative.last_successor_at(&header, &View { parent: at.block, ..view }).is_err());
                assert!(speculative.take_notices(&header, &View { parent: at.block, ..view }).is_err());
                assert_eq!(snapshot(&db), original);
                let batch = attach(&transfer, LIMIT).unwrap().3.unwrap();
                eprintln!("successor batch_bytes={}", batch.size_in_bytes());
                db.write(batch).unwrap();
                assert!(attach(&transfer, LIMIT).is_err());
                assert!(journal.detach_owner(last, &tx, &effect, LIMIT).is_err());
                assert!(replay(&journal, &suffix).is_err());
                assert!(replay_full(&journal, &block, &at, &suffix, &[(pos, &redirected)], None, &[pay]).is_err());
                let (_, _, history, batch) = replay_full(&journal, &block, &at, &suffix, &[(pos, &transfer)], None, &[pay]).unwrap();
                assert!(batch.is_none());
                let mut paid = Header::from_precomputed_hash(pay.block, vec![at.block]);
                paid.daa_score = pay.accepting_daa;
                let current = View { parent: pay.block, ..selected };
                let payment = history.last_successor_at(&paid, &current).unwrap().unwrap();
                assert_eq!((payment.block, payment.txid, payment.active), (pay.block, transfer.id(), active));
                let confirmed = history.read_owner_at(&paid, &current).unwrap();
                assert_eq!(payment, spent.read_receipt());
                let totals = history.successor_payments_at(&paid, &current).unwrap().unwrap();
                assert_eq!((totals.first, totals.last, totals.count, totals.fees), (payment, payment, 1, 100_000));
                assert_eq!((confirmed.recovery_fees, payment.fee), (200_000, 100_000));
                assert_eq!((confirmed.payer_nonce, confirmed.next_nonce), (14, 8));
                assert!(confirmed.native_successor_active && confirmed.matches_successor(&payment));
                assert!(!confirmed.matches_successor(&owner::SuccessorReceipt { owner: h(912), ..payment }));
                assert!(!confirmed.matches_successor(&owner::SuccessorReceipt { genesis: h(913), ..payment }));
                let switched = spend::Active { key_commitment: h(914), ..active };
                assert!(!confirmed.matches_successor(&owner::SuccessorReceipt { active: switched, ..payment }));
                assert!(history.read_owner_at(&paid, &View { successor: Some(switched), ..current }).is_err());
                // A disabled present-day key does not erase a previously authenticated fee.
                let inactive = View { successor: None, ..current };
                assert!(!history.read_owner_at(&paid, &inactive).unwrap().native_successor_active);
                assert_eq!(history.last_successor_at(&paid, &inactive).unwrap(), Some(payment));
                assert!(payment.retained(&current).unwrap());
                assert!(!payment.retained(&selected).unwrap());
                assert!(history.last_successor_at(&header, &selected).is_err());
                original
            };
            payments::exercise(
                &params,
                &validator,
                &policy,
                &ledger,
                &enrollment,
                &new,
                &successor,
                &mut rng,
                &selected,
                pay,
                pos,
                &transfer,
                spent.required(),
                &reconnect,
                &base.join("switch"),
                |journal, current, change, views| {
                    replay_full(journal, &block, &at, &suffix, current, change, views).map(|(state, coins, history, batch)| {
                        assert_eq!(state, ledger);
                        if batch.is_none() && !current.is_empty() {
                            let (last, last_tx) = *current.last().unwrap();
                            let mut chain = (*selected.history).clone();
                            chain.extend(current.iter().map(|(o, _)| o.accepting));
                            let post = View { parent: last.accepting, history: &chain, ..selected };
                            let mut header = Header::from_precomputed_hash(last.accepting, vec![last.parent]);
                            header.daa_score = views.iter().find(|v| v.block == last.accepting).unwrap().accepting_daa;
                            let totals = history.successor_payments_at(&header, &post).unwrap().unwrap();
                            assert_eq!(totals.first, spent.read_receipt());
                            assert_eq!(totals.last.txid, last_tx.id());
                            assert_eq!((totals.count, totals.fees), (current.len() as u64, current.len() as u64 * 100_000));
                            assert_eq!((state.fees(), state.owner().next_nonce(), state.payer_nonce()), (200_000, 8, 14));
                        }
                        (coins, batch)
                    })
                },
            );
            let db = reconnect();
            assert_eq!(snapshot(&db), original);
            let journal = Journal::new(db);
            assert_eq!(replay(&journal, &suffix).unwrap().1, funds);
            let (restored, unspent, history, batch) = replay_full(&journal, &block, &at, &suffix, &[], None, &[]).unwrap();
            assert!(batch.is_none());
            assert_eq!((&restored, &unspent), (&ledger, &funds));
            let mut header = Header::from_precomputed_hash(at.block, vec![parent_request]);
            header.daa_score = at.accepting_daa;
            let after = history.read_owner_at(&header, &selected).unwrap();
            assert!(after.native_successor_active);
            assert!(history.last_successor_at(&header, &selected).unwrap().is_none());
            assert_eq!((after.recovery_fees, after.payer_nonce, after.next_nonce), (200_000, 14, 8));
        }
        {
            let db = reconnect();
            let mut journal = Journal::new(db.clone());
            assert!(replay(&journal, &[(first, &raw)]).is_err());
            let (restored, coins, mut receipts) = replay(&journal, &[(first, &raw), (last, &tx)]).unwrap();
            assert_eq!((&restored, &coins), (&done.0, &done.1));
            let renewed = receipts.pop().unwrap();
            assert!(journal.detach_owner(first, &raw, &receipts[0], LIMIT).is_err());
            assert!(journal.detach_owner(last, &tx, &renewed, 1).is_err());
            assert!(journal.detach_owner(Origin { ordinal: 4, ..last }, &tx, &renewed, LIMIT).is_err());
            let batch = journal.detach_owner(last, &tx, &renewed, LIMIT).unwrap();
            drop(batch);
            assert_eq!(replay(&journal, &[(first, &raw), (last, &tx)]).unwrap().0, restored);
            db.write(journal.detach_owner(last, &tx, &renewed, LIMIT).unwrap()).unwrap();
        }
        let journal = Journal::new(reconnect());
        let (again, coins, _) = replay(&journal, &[(first, &raw)]).unwrap();
        assert_eq!((&again, &coins), (&pending, &pending_funds));
        assert!(ledger.undo(&mut funds, parent, accepted, &start).is_err());
        assert!(ledger.undo(&mut funds, parent, effect.position(), &effect).is_err());
        let mut wrong_index = effect.position();
        wrong_index.index += 1;
        assert!(ledger.undo(&mut funds, parent_request, wrong_index, &effect).is_err());
        let mut wrong_block = effect.position();
        wrong_block.block = h(402);
        assert!(ledger.undo(&mut funds, parent_request, wrong_block, &effect).is_err());
        assert_eq!((&ledger, &funds), (&done.0, &done.1));
        eprintln!(
            "owner cancel={cancel} resources={:?}, fee={} payer_nonce={} owner_nonce={}",
            effect.required().0,
            ledger.fees(),
            ledger.payer_nonce(),
            ledger.owner().next_nonce()
        );
        ledger.undo(&mut funds, parent_request, effect.position(), &effect).unwrap();
        assert_eq!((&ledger, &funds), (&pending, &pending_funds));
    }
    eprintln!("owner request resources={:?}", start.required().0);
    ledger.undo(&mut funds, parent, accepted, &start).unwrap();
    {
        let db = reconnect();
        let mut journal = Journal::new(db.clone());
        let (_, _, receipts) = replay(&journal, &[(first, &raw)]).unwrap();
        assert!(journal.detach_owner(first, &bad, &receipts[0], LIMIT).is_err());
        db.write(journal.detach_owner(first, &raw, &receipts[0], LIMIT).unwrap()).unwrap();
    }
    let journal = Journal::new(reconnect());
    let (restored, coins, receipts) = replay(&journal, &[]).unwrap();
    assert!(receipts.is_empty());
    assert_eq!(journal.read().unwrap(), Some((parent, current.clone())));
    assert_eq!((&restored, &coins), (&before, &before_funds));
    assert_eq!((&ledger, &funds), (&before, &before_funds));
    drop(journal);
    // A sibling includes the same signed request two DAA later. The fee
    // signature binds its absolute expiry. Acceptance positions are branch-local.
    let sibling = Block { block: h(410), containing_daa: 86, accepting_daa: 86, ..block };
    let moved = accept(&mut ledger, &mut funds, &request_policy, &sibling, &raw, &before_funds[&point]).unwrap();
    let location = moved.position();
    let moved_first = origin(parent, sibling.block, location.index);
    assert_eq!(moved.txid(), start.txid());
    assert_eq!(pending.owner().pending_at(84).unwrap().unwrap().earliest, 87);
    assert_ne!(moved.links(), start.links());
    let waiting = ledger.owner().pending_at(86).unwrap().unwrap();
    assert_eq!((waiting.accepted, waiting.earliest, waiting.request.expires), (location, 89, 96));
    assert_eq!((funds[&change].block_daa_score, funds[&change].amount), (86, 98_700_000));
    assert_eq!((ledger.fees(), ledger.payer_nonce(), ledger.owner().next_nonce()), (100_000, 13, 8));
    {
        let db = reconnect();
        let mut journal = Journal::new(db.clone());
        db.write(journal.attach_owner(moved_first, &raw, &moved, LIMIT).unwrap()).unwrap();
        assert!(journal.detach_owner(first, &raw, &start, LIMIT).is_err());
        assert!(journal.detach_registration(source, committee, LIMIT).is_err());
    }
    let sibling_funds = funds.clone();
    let mut sibling_history = history.clone();
    sibling_history.insert(sibling.block);
    let branch_view = View { history: &sibling_history, parent: sibling.block, funds: &sibling_funds, ..view };
    let ready = Block {
        window: branch(sibling.block),
        block: h(411),
        containing_daa: 89,
        accepting_daa: 89,
        reserved,
        selected: &branch_view,
    };
    let input = &sibling_funds[&change];
    let stored = ledger.clone();
    let settlement = signed::settlement(id, location);
    assert_ne!(settlement, message);
    let auth = payer_secret.try_sign_with_rng(&mut rng, settlement.as_byte_slice(), signed::FINALIZE, false).unwrap();
    let pop = successor.try_sign_with_rng(&mut rng, settlement.as_byte_slice(), signed::FINAL_POSSESSION, false).unwrap();
    let valid = signed::Proof { successor: &new, authorization: &auth, possession: &pop };
    let mut payment = |action| {
        paid(
            &params,
            &policy,
            &keys,
            &payer_secret,
            &mut rng,
            change,
            input,
            owner::payload(owner, action).unwrap(),
            expires,
            89,
            true,
        )
    };
    let finish = payment(signed::Signed::Finalize { id, accepted: location, proof: valid });
    // Even correctly paid new frames cannot recycle either old proof.
    for stale in [
        signed::Signed::Cancel { id, accepted: location, signature: &sig },
        signed::Signed::Finalize { id, accepted: location, proof: complete },
        signed::Signed::Finalize { id, accepted: location, proof: signed::Proof { possession: &fresh, ..valid } },
    ] {
        let stale_tx = payment(stale);
        assert!(accept(&mut ledger, &mut funds, &policy, &ready, &stale_tx, input).is_err());
        assert_eq!((&ledger, &funds), (&stored, &sibling_funds));
    }
    for daa in [87, 88, 97] {
        let outside = Block { block: h(420 + daa), containing_daa: daa, accepting_daa: daa, ..ready };
        assert!(accept(&mut ledger, &mut funds, &policy, &outside, &finish, input).is_err());
        assert_eq!((&ledger, &funds), (&stored, &sibling_funds));
    }
    let mut at_expiry = ledger.clone();
    let mut expiry_coins = funds.clone();
    let deadline = Block { block: h(499), containing_daa: expires, accepting_daa: expires, ..ready };
    let _last_valid = accept(&mut at_expiry, &mut expiry_coins, &policy, &deadline, &finish, input).unwrap();
    assert_eq!(at_expiry.owner().successor(), Some((1, request.successor_key)));
    let finalized = accept(&mut ledger, &mut funds, &policy, &ready, &finish, input).unwrap();
    let moved_last = origin(sibling.block, ready.block, finalized.position().index);
    assert_eq!(ledger.owner().successor(), Some((1, request.successor_key)));
    assert_eq!((ledger.fees(), ledger.payer_nonce(), ledger.owner().next_nonce()), (200_000, 14, 8));
    {
        let db = reconnect();
        let mut journal = Journal::new(db.clone());
        assert!(replay(&journal, &[(first, &raw)]).is_err());
        let rebuilt = replay_branch(&journal, &sibling, &ready, &[(moved_first, &raw)]).unwrap();
        assert_eq!((&rebuilt.0, &rebuilt.1), (&stored, &sibling_funds));
        db.write(journal.attach_owner(moved_last, &finish, &finalized, LIMIT).unwrap()).unwrap();
    }
    {
        let db = reconnect();
        let mut journal = Journal::new(db.clone());
        let suffix = [(moved_first, &raw), (moved_last, &finish)];
        let (settled, balance, receipts) = replay_branch(&journal, &sibling, &ready, &suffix).unwrap();
        assert_eq!((&settled, &balance), (&ledger, &funds));
        for ((where_, tx), receipt) in suffix.iter().zip(&receipts).rev() {
            db.write(journal.detach_owner(*where_, tx, receipt, LIMIT).unwrap()).unwrap();
        }
    }
    eprintln!("owner sibling request=86 earliest=89 expires=96 stale_rejected=3 restored_fee=0");
    {
        let db = reconnect();
        let mut journal = Journal::new(db.clone());
        assert_eq!(replay(&journal, &[]).unwrap().1, before_funds);
        let all_rows = || snapshot(&db);
        let original_rows = all_rows();
        let mut wrong = prefix.clone();
        wrong.swap(0, 1);
        assert!(journal.detach_registration(RegisteredHistory { committee: &wrong, ..source }, committee, LIMIT).is_err());
        let mut changed = prefix[0].1.clone();
        *changed.inputs[0].signature_script.last_mut().unwrap() ^= 1;
        assert_eq!(changed.id(), prefix[0].1.id());
        wrong = prefix.clone();
        wrong[0].1 = &changed;
        assert!(journal.detach_registration(RegisteredHistory { committee: &wrong, ..source }, committee, LIMIT).is_err());
        assert!(journal.detach_registration(RegisteredHistory { committee: &prefix[1..], ..source }, committee, LIMIT).is_err());
        let shifted = owner::Grant { initial_nonce: 8, ..grant };
        assert!(journal.detach_registration(RegisteredHistory { grant: shifted, ..source }, committee, LIMIT).is_err());
        let batch = journal.detach_registration(source, committee, LIMIT).unwrap();
        let bytes = batch.size_in_bytes() as u64;
        drop(batch);
        assert!(journal.detach_registration(source, committee, bytes - 1).is_err());
        assert_eq!(replay(&journal, &[]).unwrap().0, before);
        assert_eq!(all_rows(), original_rows);
        eprintln!("owner registration rewind_rows={} batch_bytes={bytes}", prefix.len());
    }
    const UNRELATED: &[u8] = b"isolated/unrelated/example";
    {
        let db = reconnect();
        let mut journal = Journal::new(db.clone());
        db.put(UNRELATED, b"untouched").unwrap();
        let batch = journal.detach_registration(source, committee, LIMIT).unwrap();
        db.write(batch).unwrap();
        assert!(journal.detach_registration(source, committee, LIMIT).is_err());
    }
    {
        let db = reconnect();
        let mut journal = Journal::new(db.clone());
        assert_eq!(journal.read().unwrap(), None);
        assert!(journal.restore_enrollment(grant, terms).is_err());
        assert!(replay(&journal, &[]).is_err());
        let entries: UtxoCollection = journal
            .funds()
            .iterator()
            .map(|row| {
                let (outpoint, entry) = row.unwrap();
                (outpoint, entry.as_ref().clone())
            })
            .collect();
        assert_eq!(entries, funding);
        assert_eq!(db.get(UNRELATED).unwrap().as_deref(), Some(b"untouched".as_slice()));
        // A different selected grant needs its own verified source.
        let alternate = signed::Terms { wait: 4, ..terms };
        let alt_id = alternate.consent_id().unwrap();
        let alt_grant =
            owner::Grant { anchor: h(620), consent: alt_id, initial_nonce: 9, payment: owner::payment_id(&policy, alt_id).unwrap() };
        assert!(journal.register_owner(alt_grant, alternate, &keys, &both, &cancel_key, LIMIT).is_err());
        let a = libcrux_ml_dsa::ml_dsa_87::sign(&ml.signing_key, alt_id.as_byte_slice(), signed::CONSENT, [51; 32]).unwrap();
        let b = payer_secret.try_sign_with_rng(&mut rng, alt_id.as_byte_slice(), signed::CONSENT, false).unwrap();
        let c = cancellation.try_sign_with_rng(&mut rng, alt_id.as_byte_slice(), signed::CANCEL_POSSESSION, false).unwrap();
        let dual = [a.as_slice(), &b].concat();
        db.write(journal.register_owner(alt_grant, alternate, &keys, &dual, &c, LIMIT).unwrap()).unwrap();
        assert!(journal.restore_enrollment(grant, terms).is_err());
        assert_eq!(journal.restore_enrollment(alt_grant, alternate).unwrap().id(), alt_id);
        let empty =
            RegisteredHistory { grant: alt_grant, terms: alternate, signatures: &dual, cancellation: &c, committee: &[], ..source };
        db.write(journal.detach_registration(empty, committee, LIMIT).unwrap()).unwrap();
        assert!(journal.restore_enrollment(alt_grant, alternate).is_err());
        eprintln!("owner registration restored=100000000 alternate_registration=true unrelated_preserved=true");
    }
}
