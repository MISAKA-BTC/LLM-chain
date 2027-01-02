use super::*;
use crate::{
    config::params::{DEVNET_PARAMS, PqEnforcementMode},
    mldsa87_primitives::p2pkh_mldsa87_spk,
    pq_accounts::LaunchRules,
    tx::{PopulatedTransaction, TransactionInput, TransactionOutput},
};
use fips205::{
    slh_dsa_shake_256s::{KG, PrivateKey},
    traits::{KeyGen, SerDes, Signer},
};
use misaka_pq_auth::governance_draft::Seat;
use rand::{SeedableRng, rngs::StdRng};
use std::collections::BTreeSet;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

struct View<'a> {
    history: &'a BTreeSet<Hash64>,
    anchor: (Hash64, Hash64, u64),
    parent: Hash64,
    active: (Hash64, u64),
    funds: &'a UtxoCollection,
    payer: AccountPolicy,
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
) -> Transaction {
    let mut witness =
        FeeWitness { nonce: policy.payer.next_nonce, expires_daa, fee_limit: 100_000, keys, signature: &[0; SIGNATURE_BYTES] };
    let mut tx = Transaction::new(
        TX_VERSION,
        vec![TransactionInput::new(point, witness.encode().unwrap(), 0, 1)],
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
    let message = witness.digest(&policy.payer, &tx, entry, daa).unwrap();
    let signature = signer.try_sign_with_rng(rng, message.as_byte_slice(), FEE_DOMAIN, false).unwrap();
    witness.signature = &signature;
    tx.inputs[0].signature_script = witness.encode().unwrap();
    tx
}

#[test]
fn isolated_seven_seat_v2_collects_both_quorums_and_reverses_atomic_apply() {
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
    // The sixth dimension is retained bytes across both phases, not per-block Mass.
    // Keep all 12 carriers until the history retention contract releases them.
    let total = Resources([500_000, 500_000, 500_000, 500_000, 500_000, 1 << 20]);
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
    let mut peak_transient = 0;
    let mut saw_insufficient_stock = false;
    let mut history = BTreeSet::from([freeze.parent]);
    let mut parent = freeze.parent;
    let branch = |parent| Window { genesis, params_id: params.consensus_params_id(), parent, opens_daa: 50, closes_daa: 100 };
    let mut rng = StdRng::from_seed([38; 32]);
    let mut funds = UtxoCollection::new();
    let mut point = TransactionOutpoint::new(h(80), 0);
    funds.insert(point, UtxoEntry::new(100_000_000, p2pkh_mldsa87_spk(&owner.as_bytes()), 1, false));
    let mut current = State::new(0);
    let mut decision = freeze;
    let mut prior_apply = None;
    for phase in [0, 1u64] {
        let offset = phase * 20;
        let ballot = Ballot::new(&decision, &plan, enrolled, 51 + offset).unwrap();
        let anchor = (decision.parent, decision.prerequisite_state, 50 + offset);
        let mut last_vote = None;
        for (index, seat) in [3u8, 0, 6, 1, 4].into_iter().enumerate() {
            let signature =
                pairs[usize::from(seat)].1.try_sign_with_rng(&mut rng, ballot.id().as_byte_slice(), ballot.domain(), false).unwrap();
            let daa = 51 + offset + index as u64;
            let block_id = h(300 + daa);
            let entry = funds[&point].clone();
            let payload = vote_payload(ballot.id(), seat, &signature).unwrap();
            let raw = paid(&params, &policy, &keys, &payer_secret, &mut rng, point, &entry, payload, decision.expires_daa, daa);
            let populated = PopulatedTransaction::new(&raw, vec![entry]);
            let view =
                View { history: &history, anchor, parent, active: (decision.prior_policy, decision.generation), funds: &funds, payer };
            let block =
                Block { window: branch(parent), block: block_id, containing_daa: daa, accepting_daa: daa, reserved, selected: &view };
            if index == 0 {
                let denied = Block { reserved: Reservations { court: Resources([0, 499_999, 0, 0, 0, 0]), ..reserved }, ..block };
                assert!(preview(&current, &params, &policy, &denied, &decision, &populated).is_err());
                let mut bad = raw.clone();
                let end = bad.inputs[0].signature_script.len() - 1;
                bad.inputs[0].signature_script[end] ^= 1;
                assert!(
                    preview(
                        &current,
                        &params,
                        &policy,
                        &block,
                        &decision,
                        &PopulatedTransaction::new(&bad, vec![funds[&point].clone()])
                    )
                    .is_err()
                );
            }
            if index == 1 {
                let mut repeated = raw.clone();
                repeated.payload[72] = 3;
                repeated.finalize();
                let repeated = PopulatedTransaction::new(&repeated, vec![funds[&point].clone()]);
                assert!(preview(&current, &params, &policy, &block, &decision, &repeated).is_err());
                let mut premature = raw.clone();
                premature.payload = apply_payload(ballot.id(), (1 << 0) | (1 << 1) | (1 << 3) | (1 << 4) | (1 << 6));
                premature.finalize();
                let premature = PopulatedTransaction::new(&premature, vec![funds[&point].clone()]);
                assert!(preview(&current, &params, &policy, &block, &decision, &premature).is_err());
            }
            let effect = preview(&current, &params, &policy, &block, &decision, &populated).unwrap();
            let mut draft = raw.clone();
            draft.inputs[0].signature_script.clear();
            draft.set_mass(0);
            let origin = PaymentOrigin::Committee { state: &current, decision: &decision };
            let quote = estimate_before_payment(&params, &policy, &block, &draft, &keys, 100_000, origin).unwrap();
            assert_eq!((quote.phase, quote.required, quote.fee), (Phase::Seat, effect.required, effect.fee));
            assert_eq!(estimate_retained_payment(&params, &policy, &block, &populated, origin).unwrap(), quote);
            let changed = raw.clone();
            changed.set_mass(raw.mass() + 1);
            let wrong = PopulatedTransaction::new(&changed, vec![funds[&point].clone()]);
            assert!(estimate_retained_payment(&params, &policy, &block, &wrong, origin).is_err());
            assert_eq!((quote.input, quote.change, quote.storage_mass), (point, raw.outputs[0].value, raw.mass()));
            assert!(draft.inputs[0].signature_script.is_empty());
            assert_eq!(draft.mass(), 0);
            assert!(estimate_before_payment(&params, &policy, &block, &draft, &keys, 99_999, origin).is_err());
            let expired = Block { accepting_daa: decision.expires_daa + 1, ..block };
            assert!(estimate_before_payment(&params, &policy, &expired, &draft, &keys, 100_000, origin).is_err());
            let exhausted = Block { reserved: Reservations { gc2: total, ..reserved }, ..block };
            assert!(estimate_before_payment(&params, &policy, &exhausted, &draft, &keys, 100_000, origin).is_err());
            assert_eq!(effect.required.0[2], 254);
            let stock = reserved.used.0[5].checked_add(effect.required.0[5]).unwrap();
            // Hold the other 548,576 bytes for previously booked obligations.
            // A 500,000-byte free lane cannot retain both decisions' entire history.
            if stock > 500_000 && !saw_insufficient_stock {
                let mut limited = reserved;
                limited.gc2.0[5] = total.0[5] - 500_000;
                let full = Block { reserved: limited, ..block };
                assert!(preview(&current, &params, &policy, &full, &decision, &populated).is_err());
                saw_insufficient_stock = true;
            }
            reserved.used.0[5] = stock;
            peak_transient = peak_transient.max(effect.required.0[1]);
            assert!(effect.required.0[1] < 500_000);
            assert_eq!(effect.fee, 100_000);
            effect.apply(&mut current, &mut funds).unwrap();
            assert!(effect.apply(&mut current, &mut funds).is_err());
            point = TransactionOutpoint::new(raw.id(), 0);
            history.insert(block_id);
            parent = block_id;
            policy.payer.next_nonce = current.nonce();
            last_vote = Some(effect);
        }
        let expired = current.expired_at(decision.expires_daa + 1);
        assert!(expired.pending.is_none());
        assert_eq!(expired.nonce(), current.nonce());
        assert!(current.pending.is_some());
        current = State::restore(&borsh::to_vec(&current).unwrap()).unwrap();
        let daa = 56 + offset;
        let block_id = h(300 + daa);
        let entry = funds[&point].clone();
        let mask = [0, 1, 3, 4, 6].into_iter().fold(0u64, |mask, seat| mask | (1 << seat));
        let raw = paid(
            &params,
            &policy,
            &keys,
            &payer_secret,
            &mut rng,
            point,
            &entry,
            apply_payload(ballot.id(), mask),
            decision.expires_daa,
            daa,
        );
        let populated = PopulatedTransaction::new(&raw, vec![entry]);
        let mut sibling = history.clone();
        sibling.remove(&h(351 + offset));
        let view =
            View { history: &history, anchor, parent, active: (decision.prior_policy, decision.generation), funds: &funds, payer };
        let block =
            Block { window: branch(parent), block: block_id, containing_daa: daa, accepting_daa: daa, reserved, selected: &view };
        let fork_view = View { history: &sibling, ..view };
        assert!(preview(&current, &params, &policy, &Block { selected: &fork_view, ..block }, &decision, &populated).is_err());
        if phase == 1 {
            let replaced = EmergencyPlan { minimum_notice: 1, ..plan };
            let switched = Policy { plan: &replaced, ..policy };
            assert!(preview(&current, &params, &switched, &block, &decision, &populated).is_err());
        }
        let effect = preview(&current, &params, &policy, &block, &decision, &populated).unwrap();
        let mut draft = raw.clone();
        draft.inputs[0].signature_script.clear();
        let origin = PaymentOrigin::Committee { state: &current, decision: &decision };
        let quote = estimate_before_payment(&params, &policy, &block, &draft, &keys, 100_000, origin).unwrap();
        assert_eq!((quote.phase, quote.required, quote.fee), (Phase::Apply, effect.required, effect.fee));
        assert_eq!(effect.required.0[2], 127);
        peak_transient = peak_transient.max(effect.required.0[1]);
        reserved.used.0[5] = reserved.used.0[5].checked_add(effect.required.0[5]).unwrap();
        let effect = Effect::restore(&borsh::to_vec(&effect).unwrap()).unwrap();
        effect.apply(&mut current, &mut funds).unwrap();
        assert!(effect.apply(&mut current, &mut funds).is_err());
        assert!(last_vote.unwrap().undo(&mut current, &mut funds).is_err());
        effect.undo(&mut current, &mut funds).unwrap();
        assert!(current.pending.is_some());
        assert!(funds.contains_key(&point));
        effect.apply(&mut current, &mut funds).unwrap();
        assert!(current.pending.is_none());
        point = TransactionOutpoint::new(raw.id(), 0);
        history.insert(block_id);
        policy.payer.next_nonce = current.nonce();
        if phase == 0 {
            assert_eq!(current.freeze().unwrap().votes.len(), 5);
            assert!(current.successor().is_none());
            parent = h(70);
            history.insert(parent);
            policy.payer.crypto_generation += 1;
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
        prior_apply = Some(effect);
    }
    assert_eq!(current.successor().unwrap().votes.len(), 5);
    assert_eq!(current.successor().unwrap().policy, plan.successor_policy);
    assert!(saw_insufficient_stock);
    assert!(reserved.used.0[5] <= total.0[5]);
    assert!(peak_transient <= params.max_block_mass);
    eprintln!("isolated recovery V2: 12 carriers, peak transient Mass {peak_transient}, retained bytes {}", reserved.used.0[5]);
    assert_eq!(current.nonce(), 12);
    assert_eq!(funds[&point].amount, 98_800_000);
    prior_apply.unwrap().undo(&mut current, &mut funds).unwrap();
    assert!(current.freeze().is_some());
    assert!(current.successor().is_none());
    assert_eq!(current.nonce(), 11);
}
