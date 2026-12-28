use super::*;
use crate::pipeline::virtual_processor::FundingFixture;

mod journal;
mod paid_window;
use fips205::{slh_dsa_shake_256s::KG, traits::{KeyGen, SerDes, Signer}};
use kaspa_consensus_core::{
    Hash64, config::params::{DEVNET_PARAMS, PqEnforcementMode}, mass::MassCalculator,
    mldsa87_primitives::p2pkh_mldsa87_spk, palw_attempt_v2::palw_network_domain_v2_for, pq_accounts::LaunchRules,
    pq_accounts::native::recovery_fee::{
        ledger::Window, transport_capacity::{Reservations, Resources},
        transport_v2::{FEE_DOMAIN, FeeWitness, Selected, vote_payload},
    },
    tx::{TransactionInput, TransactionOutpoint, TransactionOutput, UtxoEntry},
};
use misaka_pq_auth::{
    account::{AccountPolicy, recovery_fee::{Context, Operation}},
    governance_draft::{Authority, EmergencyPlan, Seat, recovery_v2::{Ballot, SIGNATURE_BYTES}},
};
use rand::{SeedableRng, rngs::StdRng};

struct Parent {
    account: AccountPolicy,
    point: TransactionOutpoint,
    funds: UtxoEntry,
}
fn h(n: u64) -> Hash64 { Hash64::from_u64_word(n) }

impl Selected for Parent {
    fn parent(&self) -> Hash64 { h(1) }
    fn contains(&self, block: Hash64) -> std::io::Result<bool> { Ok(block == h(1)) }
    fn policy_generation(&self) -> std::io::Result<(Hash64, u64)> { Ok((h(3), 4)) }
    fn anchor_daa(&self, block: Hash64, state: Hash64) -> std::io::Result<Option<u64>> {
        Ok(((block, state) == (h(1), h(2))).then_some(99))
    }
    fn payer_account(&self, owner: Hash64) -> std::io::Result<Option<AccountPolicy>> {
        Ok((self.account.owner == owner).then_some(self.account))
    }
    fn ordinary_funds(&self, point: &TransactionOutpoint, _: u64) -> std::io::Result<Option<UtxoEntry>> {
        Ok((*point == self.point).then(|| self.funds.clone()))
    }
}

#[test]
fn isolated_v2_native_acceptance_only_allows_valid_frames_and_preserves_rbf() {
    let (operator, seat_secret) = KG::keygen_from_seed(&[1; 32], &[2; 32], &[3; 32]);
    let roster_keys: &'static [[u8; 64]; 4] = Box::leak(Box::new([operator.into_bytes(), [4; 64], [5; 64], [6; 64]]));
    let roster = roster_keys.iter().enumerate().map(|(i, key)| Seat {
        id: h(100 + i as u64), operator: h(110 + i as u64), keys: key,
    }).collect::<Vec<_>>();
    let mut params = DEVNET_PARAMS;
    params.max_block_mass = 500_000;
    params.evm_pq_launch = Some(LaunchRules {
        falcon: None,
        activation_daa: 100, slh_verify_gas: 1.try_into().unwrap(), contracts: &[], legacy_reserved: &[],
        recovery_roster: roster_keys, recovery_generation: 7,
    });
    let mut validator = TransactionValidator::new_for_tests(4, 4, 16_384, 256, 100, 10, 32, Default::default())
        .with_lifecycle_undecodable_tolerated_for_tests(false).with_native_pq_activation(Some(100));
    validator.pq_enforcement = PqEnforcementMode::Consensus;
    validator.mass_calculator = MassCalculator::new_with_consensus_params(&params);
    let genesis = params.genesis.hash;
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(genesis));
    let (fee_public, fee_secret) = KG::keygen_from_seed(&[8; 32], &[9; 32], &[10; 32]);
    let ml = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([11; 32]);
    let keys = [ml.verification_key.as_slice(), &fee_public.into_bytes()].concat();
    let owner = kaspa_hashes::blake2b_512_address_payload(ml.verification_key.as_slice());
    let (account, _) = AccountPolicy::prepare(network, owner, None, &keys, true).unwrap();
    let ctx = Context {
        network, genesis, plan: h(8), crypto_generation: 4, account, pre_enrolled: account,
        allowed: Operation::CryptoRecoveryActivate, next_nonce: 0, max_fee: 100_000, max_inputs: 1, max_outputs: 1,
    };
    let plan = EmergencyPlan {
        restrictions: h(9), frozen_policy: h(10), successor_policy: h(11), successor_descriptor: h(12), minimum_notice: 3,
    };
    let policy = Policy { plan: &plan, enrolled: h(8), payer: ctx, total: Resources([500_000; 6]), storage_mass: 500_000, slh_verify_work: 127 };
    let plan = EmergencyPlan { restrictions: policy.restrictions().unwrap(), ..plan };
    let mut decision = FrozenDecision {
        network, genesis, parent: h(1), prerequisite_state: h(2), prior_policy: h(3), generation: 4, roster_generation: 7,
        roster: &roster, proposal: h(13), opens_daa: 100, expires_daa: 110, activation_daa: 113, minimum_notice: 3,
        authority: Authority::FreezeMlDsa87 { plan: h(8) },
    };
    let enrolled = plan.commitment(&decision).unwrap();
    decision.authority = Authority::FreezeMlDsa87 { plan: enrolled };
    let policy = Policy { plan: &plan, enrolled, payer: Context { plan: enrolled, ..ctx }, ..policy };
    let script = p2pkh_mldsa87_spk(&owner.as_bytes());
    let parent = Parent { account, point: TransactionOutpoint::new(h(14), 0),
        funds: UtxoEntry::new(100_000_000, script.clone(), 80, false) };
    let ballot = Ballot::new(&decision, &plan, enrolled, 101).unwrap();
    let mut rng = StdRng::from_seed([12; 32]);
    let vote = seat_secret.try_sign_with_rng(&mut rng, ballot.id().as_byte_slice(), ballot.domain(), false).unwrap();
    let mut witness = FeeWitness { nonce: 0, expires_daa: 110, fee_limit: 100_000, keys: &keys, signature: &[0; SIGNATURE_BYTES] };
    let mut raw = kaspa_consensus_core::tx::Transaction::new(
        kaspa_consensus_core::constants::TX_VERSION,
        vec![TransactionInput::new(parent.point, witness.encode().unwrap(), u64::MAX, 1)],
        vec![TransactionOutput::new(99_900_000, script)], 0, kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE, 0,
        vote_payload(ballot.id(), 0, &vote).unwrap(),
    );
    raw.set_mass(validator.mass_calculator.calc_contextual_masses(
        &PopulatedTransaction::new(&raw, vec![parent.funds.clone()])).unwrap().storage_mass);
    let digest = witness.digest(&policy.payer, &raw, &parent.funds, 101).unwrap();
    let signature = fee_secret.try_sign_with_rng(&mut rng, digest.as_byte_slice(), FEE_DOMAIN, false).unwrap();
    witness.signature = &signature;
    raw.inputs[0].signature_script = witness.encode().unwrap();

    let window = Window { genesis, params_id: params.consensus_params_id(), parent: h(1), opens_daa: 100, closes_daa: 120 };
    let zero = Resources([0; 6]);
    let reserved = Reservations { used: zero, tb1: zero, court: zero, gc2: zero, storage_mass: 0 };
    let block = Block { window, block: h(15), containing_daa: 101, accepting_daa: 101, reserved, selected: &parent };
    let state = State::new(0);
    let coins: UtxoCollection = [(parent.point,parent.funds.clone())].into_iter().collect();
    let call = |raw, block, rbf| {
        let tx = PopulatedTransaction::new(raw, vec![parent.funds.clone()]);
        validator.accept_isolated_recovery_v2(&params, &state, &policy, block, &FundingFixture::new(block).at(&coins), &decision, &tx, 0, rbf)
    };
    assert_eq!(raw.inputs[0].signature_script.len(), 32_480);
    assert_eq!(validator.validate_tx_in_isolation(&raw), Err(TxRuleError::TooBigSignatureScript(0, 16_384)));
    let mut reserved_fee = FundingFixture::new(&block);
    reserved_fee.lock(parent.point);
    let populated = PopulatedTransaction::new(&raw, vec![parent.funds.clone()]);
    assert!(matches!(
        validator.accept_isolated_recovery_v2(&params, &state, &policy, &block, &reserved_fee.at(&coins), &decision, &populated, 0, None),
        Err(TxRuleError::SpendsNonReleasableBond(point)) if point == parent.point
    ));
    let effect = call(&raw, &block, None).unwrap();
    assert_eq!(effect.fee, 100_000);
    assert!(effect.matches_transaction(&raw));
    let mut aliased = coins.clone();
    let (change, output) = effect.change().unwrap();
    aliased.insert(*change, output.clone());
    assert!(matches!(
        validator.accept_isolated_recovery_v2(&params, &state, &policy, &block,
            &FundingFixture::new(&block).at(&aliased), &decision, &populated, 0, None),
        Err(TxRuleError::PqInputUnauthorized(0))
    ));
    let mut future = parent.funds.clone();
    future.block_daa_score = block.accepting_daa + 1;
    let new_view: UtxoCollection = [(parent.point, future.clone())].into_iter().collect();
    assert!(matches!(
        FundingFixture::new(&block).at(&new_view).check(&params, &block, &raw, &[future]),
        Err(TxRuleError::PqInputUnauthorized(0))
    ));
    let mass = validator.mass_calculator.calc_non_contextual_masses(&raw).max().max(raw.mass());
    assert!(call(&raw, &block, Some((mass, 0.0))).is_ok());
    assert!(matches!(call(&raw, &block, Some((mass, 1.0))), Err(TxRuleError::FeerateTooLow)));
    assert!(matches!(call(&raw, &block, Some((mass + 1, 0.0))), Err(TxRuleError::FeerateTooLow)));
    assert!(matches!(call(&raw, &block, Some((mass, -0.5))), Err(TxRuleError::FeerateTooLow)));
    assert!(matches!(call(&raw, &block, Some((mass, f64::NAN))), Err(TxRuleError::FeerateTooLow)));
    let early = Block { containing_daa: 99, ..block };
    assert!(call(&raw, &early, None).is_err());
    let busy = Block { reserved: Reservations { court: Resources([0, 499_999, 0, 0, 0, 0]), ..reserved }, ..block };
    assert!(call(&raw, &busy, None).is_err());
    // One signature for the vote and one for its independent sponsor.
    assert_eq!(effect.required.0[2], 254);
    let mut boundary = block;
    boundary.reserved.tb1.0[2] = 500_000 - 254;
    assert!(call(&raw, &boundary, None).is_ok());
    let mut over = boundary;
    over.reserved.gc2.0[2] = 1;
    assert!(call(&raw, &over, None).is_err());
    let storage = Block { reserved: Reservations { storage_mass: 500_001, ..reserved }, ..block };
    assert!(call(&raw, &storage, None).is_err());
    journal::check_vote_lifecycle(&raw, &state, &effect, || call(&raw, &block, None).unwrap());
    let mut truncated = raw.clone();
    truncated.inputs[0].signature_script.pop();
    assert!(matches!(call(&truncated, &block, None), Err(TxRuleError::PqInputUnauthorized(0))));
}
