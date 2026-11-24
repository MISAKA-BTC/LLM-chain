//! Short component fixture for signed PFS3 admission, ADR-0176, worker UTXO creation, and certified settlement.
use kaspa_consensus_core::{
    Hash64, TransactionId, palw_attempt_v2::*, palw_bond_budget_v1::*, palw_kernel_route_v1::*, palw_rfc0018_v1::*,
    palw_security_certification_v1::*, palw_state_v2::*, tx::TransactionOutpoint,
};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_kernel::model_eligibility_v1::*;
fn params() -> PalwStateParamsV2 {
    PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h64(1), 4, 1000, 100, 1000, 0).unwrap().with_fp_quanta(8, 64).unwrap()
}
fn fp_commit(claim_word: u64, executor_pubkey: &[u8]) -> PalwConsensusObjectV2 {
    PalwConsensusObjectV2::FreePromptCommitted {
        job_pin: Hash64::default(),
        public_job: None,
        eval: None,
        claim: h64(claim_word),
        class_id: h64(1),
        bond: bond_key(1),
        executor_pubkey: executor_pubkey.to_vec(),
        work_leaves: 40,
        prompt_token_ids_hash: h64(0x7E00 ^ claim_word),
        prompt_tokens: 0,
        prompt_token_ids: Vec::new(),
        decode_tokens_executed: 2,
        trace_root: h64(41),
        output_root: h64(42),
        execution_root: h64(43),
        trace_chunk_count: 4,
        trace_retention_daa: 999_999,
        consumed_prefix_state: kaspa_consensus_core::palw_freeprompt_v3::PalwFpPrefixStateV1::genesis(h64(1)),
    }
}

fn op_id(v: u64) -> Hash64 {
    palw_operator_id_v2(&[v as u8; 8])
}
fn h64(v: u64) -> Hash64 {
    Hash64::from_u64_word(v)
}

fn bond_key(v: u64) -> PalwBondKeyV2 {
    PalwBondKeyV2(TransactionOutpoint { transaction_id: TransactionId::from_u64_word(v), index: 0 })
}
fn ctx(daa: u64) -> PalwBlockContextV2 {
    PalwBlockContextV2 { block: h64(daa), daa_score: daa, blue_score: daa, subsidy: 100 }
}

fn register_class() -> PalwConsensusObjectV2 {
    PalwConsensusObjectV2::ClassRegistered {
        class_id: h64(1),
        artifact_root: h64(11),
        slash_value_per_pwu: 5,
        pwu_rule: PalwPwuRuleV2::MaxPerAttempt(160),
        initial_target: u128::MAX,
        share_permille: 1000,
        activation_daa: 0,
        admission: None,
    }
}

fn register_bond(bond: u64, pubkey: &[u8], operator: u8) -> PalwConsensusObjectV2 {
    PalwConsensusObjectV2::BondRegistered {
        bond: bond_key(bond),
        pubkey: pubkey.to_vec(),
        operator_pubkey: vec![operator; 8],
        collateral: 1_000,
        payout_payload: Hash64::from_u64_word(0x9A11),
        capable_classes: Default::default(),
        signature: Vec::new(),
    }
}

fn armed_with(policy: PalwBondBudgetPolicyV1) -> PalwStateParamsV2 {
    params().with_worker_carve_permille(620).unwrap().with_bond_budget(Some(PalwBondBudgetMirrorV1 {
        from_daa: 100,
        policy,
        allocation: None,
    }))
}
fn test_policy(rho: u32) -> PalwBondBudgetPolicyV1 {
    PalwBondBudgetPolicyV1 {
        version: PALW_BOND_BUDGET_POLICY_VERSION_V2,
        window_daa: 50,
        capital_unit_sompi: 1_000,
        rho,
        claims_per_unit: 2,
        block_units_per_unit: 2 * PALW_BUDGET_BLOCK_UNIT_V1,
        reward_per_unit_sompi: 2_000,
        final_weight_per_unit: 1_000,
        max_open_claims_per_bond: 1_000,
        slice_rights_by_rho: false,
        round_rights: PalwRoundRightsPolicyV1::CountAgainstBlocks,
        liability_hold_daa: PALW_BOND_BUDGET_LIABILITY_HOLD_INTERIM_DAA_V1,
        export_cap_permille: PALW_BOND_BUDGET_EXPORT_CAP_MAX_PERMILLE_V1,
        weight_value: PalwWeightValuePolicyV1::Unknown,
        hold: None,
    }
}

fn assert_replayable(p: &PalwStateParamsV2, parent: &PalwChainStateV2, child: &PalwChainStateV2, delta: &PalwStateDeltaV2) {
    assert_eq!(&apply_delta_v2(parent, delta, p).unwrap(), child, "the delta is the transition");
    assert_eq!(&revert_delta_v2(child, delta, p).unwrap(), parent, "the delta reverts");
    let reloaded = PalwStateCarriageV2::from_state(child).into_state(p, Some(child.state_root())).expect("the carriage reloads");
    assert_eq!(&reloaded, child, "reload is the state");
}
fn approvals_for(state: &PalwChainStateV2, id: Hash64, keys: &[ml_dsa_87::MLDSA87KeyPair]) -> Vec<PalwConsensusObjectV2> {
    let domain = h64(999);
    let exam = palw_certification_id_v1(&id);
    let row = state
        .kernel_route_state_v1()
        .unwrap()
        .aux_row::<PalwClaimCertificationRowV1>(PALW_SECURITY_CERTIFICATION_TABLE_V1, &certification_claim_key_v1(&exam))
        .unwrap();
    assert_eq!(row.draws.len(), 75);
    assert!(!row.draws.contains(&row.producer_bond));
    let mut approvals = Vec::new();
    for (i, key) in keys.iter().enumerate() {
        let signer = bond_key(i as u64 + 2);
        let verifier = palw_kernel_bond_id_v1(&signer);
        if !row.draws.contains(&verifier) {
            continue;
        }
        let attestation = EligibilityAttestationV1 {
            version: ELIGIBILITY_ATTESTATION_VERSION_V1,
            network: domain.as_bytes(),
            exam,
            verifier,
            verdict: EligibilityVerdictV1::Reproduced,
            transcript: state.claim(&id).unwrap().execution_root.as_bytes(),
            claim_mismatches: vec![],
        };
        let bytes = misaka_palw_kernel::route::KernelRouteObjectV1::AttestEligibilityExamV1 { attestation }.encode();
        let message = palw_kernel_route_message_v1(domain, &signer, &bytes);
        let signature =
            ml_dsa_87::sign(&key.signing_key, message.as_byte_slice(), PALW_KERNEL_ROUTE_OBJECT_MLDSA87_CONTEXT_V1, [0; 32]).unwrap();
        assert!(kaspa_consensus_core::palw_constraint_stream_carriage_v1::palw_staged_verify_mldsa87_v1(
            key.verification_key.as_ref(),
            message.as_byte_slice(),
            signature.as_ref(),
            PALW_KERNEL_ROUTE_OBJECT_MLDSA87_CONTEXT_V1
        ));
        approvals.push(PalwConsensusObjectV2::KernelRouteV1 { bytes, signer, signature: signature.as_ref().to_vec() });
    }
    approvals
}

#[test]
fn drawn_approval_unlocks_a_funded_quantum_once() {
    let domain = h64(999);
    let id = h64(0xFC);
    let policy = PalwSecurityCertificationPolicyV1 {
        verifier_maturity_daa: 80,
        prosecution_window_daa: 70,
        ..PalwSecurityCertificationPolicyV1::approved_v1(86400)
    };
    let params = armed_with(test_policy(1)).with_rfc0018_v1(Some(PalwRfc0018MirrorV1 {
        gate_c_from_daa: Some(100),
        gate_c_rule: PalwGateCRuleV1::SecurityCertifiedV1,
        certification: policy,
        ..Default::default()
    }));
    let extras = PalwTransitionExtrasV1 {
        kernel_route: Some(PalwKernelRouteExtrasV1 { network_domain: domain, ..Default::default() }),
        round_lane: Some(kaspa_consensus_core::palw_execution_lane_v1::PalwExecLaneFoldV1 {
            schedule_span_daa: 10,
            ..Default::default()
        }),
        ..Default::default()
    };
    let step = |state: &PalwChainStateV2, daa, objects: &[PalwConsensusObjectV2], work: PalwBlockWorkV3<'_>| {
        let context = ctx(daa);
        apply_palw_transition_v7(state, &params, None, &context, objects, work, &[], h64(daa), false, false, false, false, &extras)
    };
    let producer = ml_dsa_87::generate_key_pair([1; 32]);
    let mut objects = vec![register_class(), register_bond(1, producer.verification_key.as_ref(), 21)];
    let keys: Vec<_> = (2u8..=8).map(|n| ml_dsa_87::generate_key_pair([n; 32])).collect();
    for (n, key) in (2u8..=8).zip(&keys) {
        objects.push(register_bond(n.into(), key.verification_key.as_ref(), n));
    }
    let mut state = step(&PalwChainStateV2::genesis(), 1, &objects, PalwBlockWorkV3::None).unwrap().0;
    let commitment = fp_commit(0xFC, producer.verification_key.as_ref());
    state = step(&state, 101, &[commitment], PalwBlockWorkV3::None).unwrap().0;
    let bind = |claim| PalwConsensusObjectV2::PanelBound {
        claim,
        anchor: h64(77),
        seats: vec![PalwPanelSeatV2 { bond: bond_key(8), operator_id: op_id(8) }],
    };
    let license = |claim, daa| {
        use kaspa_consensus_core::palw_panel_v2::{PALW_RECEIPT_V2_MLDSA87_CONTEXT, palw_receipt_message_v2};
        let mut receipt = kaspa_consensus_core::palw_panel_v2::PalwSeatReceiptV2 {
            claim,
            seat_bond: bond_key(8),
            verdict: kaspa_consensus_core::palw_panel_v2::PalwReceiptVerdictV2::Valid,
            signed_daa: daa,
            signature: vec![],
        };
        let msg = palw_receipt_message_v2(domain, claim, receipt.verdict, daa);
        receipt.signature = ml_dsa_87::sign(&keys[6].signing_key, msg.as_byte_slice(), PALW_RECEIPT_V2_MLDSA87_CONTEXT, [0; 32])
            .unwrap()
            .as_ref()
            .to_vec();
        PalwConsensusObjectV2::ReceiptLicensed { claim, receipts: vec![receipt] }
    };
    state = step(&state, 102, &[bind(id)], PalwBlockWorkV3::None).unwrap().0;
    state = step(&state, 103, &[license(id, 103)], PalwBlockWorkV3::None).unwrap().0;
    state = step(&state, 124, &[], PalwBlockWorkV3::None).unwrap().0;
    assert!(matches!(state.claim(&id).unwrap().phase, PalwClaimPhaseV2::Final { .. }));
    let owner = kaspa_pq_validator_core::ValidatorKey::from_seed([1; 32]);
    let unripe = owner.build_fp_receipt_spend_envelope(domain, h64(5), 1700, 7, id, 0, bond_key(1).0, h64(77));
    assert!(matches!(
        step(&state, 125, &[], PalwBlockWorkV3::ReceiptSpend(&unripe.spend)),
        Err(PalwStateV2Error::ReceiptUncertified(_))
    ));
    let attempt_for = |n: u64, nonce| {
        let key = kaspa_pq_validator_core::ValidatorKey::from_seed([n as u8; 32]);
        let challenge = challenge_v2(domain, h64(5), 1700, nonce, h64(1), &bond_key(n).0);
        let attempt = PalwAttemptUnsignedV2 {
            version: PALW_ATTEMPT_V2_VERSION,
            network_domain: domain,
            challenge,
            class_id: h64(1),
            executor_bond: bond_key(n).0,
            executor_pubkey: key.public_key().to_vec(),
            operator_id: op_id(n),
            artifact_root: h64(11),
            trace_root: h64(31),
            output_root: h64(32),
            pwu: 40,
            trace_manifest_root: h64(33),
            trace_chunk_count: 4,
            trace_retention_daa: 999999,
            execution_root: h64(nonce),
        };
        let signature = key.sign_with_context(attempt_id_v2(&attempt).as_byte_slice(), PALW_ATTEMPT_V2_MLDSA87_CONTEXT).to_vec();
        PalwAttemptEnvelopeV2 { attempt, signature }
    };
    let anchor = attempt_for(2, 9);
    state = step(&state, 130, &[], PalwBlockWorkV3::Attempt(&anchor)).unwrap().0;
    let first_anchor = attempt_id_v2(&anchor.attempt);
    state = step(&state, 131, &[bind(first_anchor)], PalwBlockWorkV3::None).unwrap().0;
    let mut approvals = approvals_for(&state, id, &keys);
    approvals.push(license(first_anchor, 132));
    state = step(&state, 132, &approvals, PalwBlockWorkV3::None).unwrap().0;
    state = step(&state, 194, &[], PalwBlockWorkV3::None).unwrap().0;
    assert_eq!(palw_claim_certified_daa_v1(&state, &id), Some(194));
    // A second admitted attempt fixes the beacon; no alternative beacon or ticket is searched.
    let draw_attempt = attempt_for(3, 10);
    state = step(&state, 195, &[], PalwBlockWorkV3::Attempt(&draw_attempt)).unwrap().0;
    let facts = [195, 130].map(|d| kaspa_consensus_core::palw_fp_beacon_v3::PalwChainBlockFactV3 {
        block: h64(d),
        daa_score: d,
        pow_algo_id: 6,
    });
    let beacon = kaspa_consensus_core::palw_fp_beacon_v3::derive_beacon_fact_v3(195, 6, 1, facts).unwrap();
    let mut header: kaspa_consensus_core::header::Header = (&kaspa_consensus_core::config::params::DEVNET_PARAMS.genesis).into();
    header.parents_by_level = vec![vec![h64(195)]].try_into().unwrap();
    header.timestamp = 1700;
    header.nonce = 7;
    header.daa_score = 196;
    header.blue_score = 196;
    header.pow_algo_id = 7;
    header.palw_state_root = state.state_root();
    let pre_pow = kaspa_consensus_core::hashing::header::pre_pow_hash_64(&header);
    let mut envelope = None;
    for index in 0..2 {
        let candidate = owner.build_fp_receipt_spend_envelope(
            domain,
            pre_pow,
            header.timestamp,
            header.nonce,
            id,
            index,
            bond_key(1).0,
            beacon.beacon_block,
        );
        match kaspa_consensus_core::palw_fp_admission_v3::check_palw_receipt_spend_admission_full_v4(
            &state,
            &ctx(196),
            domain,
            pre_pow,
            1700,
            7,
            1,
            50,
            &beacon,
            &candidate,
            kaspa_consensus_core::palw_constraint_stream_carriage_v1::palw_staged_verify_mldsa87_v1,
            None,
            Some(&params),
        ) {
            Ok(_) => {
                envelope = Some(candidate);
                break;
            }
            Err(kaspa_consensus_core::palw_fp_admission_v3::PalwFpAdmissionV3Error::TicketRejected { .. }) => (),
            Err(error) => panic!("signed receipt admission: {error}"),
        }
    }
    let envelope = envelope.expect("a winning quantum at the fixed beacon");
    header.palw_commitment = envelope.encode();
    header.finalize();
    let decoded = kaspa_consensus_core::palw_freeprompt_v3::PalwReceiptSpendEnvelopeV3::decode(&header.palw_commitment).unwrap();
    decoded
        .validate_stateless_v3(domain, kaspa_consensus_core::hashing::header::pre_pow_hash_64(&header), header.timestamp, header.nonce)
        .unwrap();
    let spend = decoded.spend;
    assert!(state.bond_budget_spend_fits_v1(&params, &id, 196, || 62));
    let beacon_claim = attempt_id_v2(&draw_attempt.attempt);
    let position = PalwBlockContextV2 { block: header.hash, daa_score: 196, blue_score: 196, subsidy: 100 };
    let (paid, delta, _) = apply_palw_transition_v7(
        &state,
        &params,
        None,
        &position,
        &[bind(beacon_claim)],
        PalwBlockWorkV3::ReceiptSpend(&spend),
        &[],
        Hash64::default(),
        false,
        false,
        false,
        false,
        &extras,
    )
    .unwrap();
    let consumed = |s: &PalwChainStateV2| s.bond_budget().unwrap().claim_row(&id).unwrap().consumed;
    assert_eq!(consumed(&paid).reward_sompi - consumed(&state).reward_sompi, 62);
    assert_eq!(consumed(&paid).block_units - consumed(&state).block_units, PALW_BUDGET_BLOCK_UNIT_V1);
    assert!(matches!(step(&paid, 197, &[], PalwBlockWorkV3::ReceiptSpend(&spend)), Err(PalwStateV2Error::QuantumAlreadySpent { .. })));
    assert!(!paid.bond_budget_spend_fits_v1(&params, &id, 197, || 62));
    assert_replayable(&params, &state, &paid, &delta);

    let payout_daa = check_worker_utxo(
        header.hash,
        paid.bond(&bond_key(1)).unwrap().payout_payload,
        position.subsidy,
        consumed(&paid).reward_sompi - consumed(&state).reward_sompi,
    );
    state = step(&paid, 197, &[license(beacon_claim, 197)], PalwBlockWorkV3::None).unwrap().0;
    let follow = attempt_for(4, 11);
    let follow_id = attempt_id_v2(&follow.attempt);
    state = step(&state, 198, &[], PalwBlockWorkV3::Attempt(&follow)).unwrap().0;
    state = step(&state, 199, &[bind(follow_id)], PalwBlockWorkV3::None).unwrap().0;
    state = step(&state, 200, &[license(follow_id, 200)], PalwBlockWorkV3::None).unwrap().0;
    state = step(&state, 221, &[], PalwBlockWorkV3::None).unwrap().0;
    let settlement =
        |s: &PalwChainStateV2| kaspa_consensus_core::palw_settlement_v1::palw_settlement_v1(s, &params, None, payout_daa).unwrap();
    assert!(!settlement(&state).settled);
    let next = attempt_for(5, 12);
    state = step(&state, 230, &[], PalwBlockWorkV3::Attempt(&next)).unwrap().0;
    state = step(&state, 231, &[], PalwBlockWorkV3::None).unwrap().0;
    let approvals = approvals_for(&state, follow_id, &keys);
    state = step(&state, 232, &approvals, PalwBlockWorkV3::None).unwrap().0;
    assert!(!settlement(&state).settled);
    let (settled, delta, _) = step(&state, 291, &[], PalwBlockWorkV3::None).unwrap();
    let view = settlement(&settled);
    assert!(view.settled && view.gate_c_in_force);
    assert_eq!(view.safe_frontier_daa, 198);
    assert_eq!(consumed(&settled), consumed(&paid));
    assert_replayable(&params, &state, &settled, &delta);
    let work = paid.claim(&id).unwrap().work_id.expect("the admitted work identity survives payment");
    assert_eq!(settled.claim(&id).unwrap().work_id, Some(work));
    eprintln!(
        "fixture claim={id} certificate=194 quantum={} award={} paidRoot={} frontier={} settledRoot={}",
        spend.quantum_index,
        header.hash,
        paid.state_root(),
        view.safe_frontier_daa,
        settled.state_root()
    );
}

fn check_worker_utxo(receipt: Hash64, payout: Hash64, subsidy: u64, debit: u64) -> u64 {
    use kaspa_consensus::{model::stores::ghostdag::GhostdagData, processes::coinbase::CoinbaseManager};
    use kaspa_consensus_core::{
        BlockHashMap,
        blockhash::BlockHashes,
        coinbase::{BlockRewardData, MinerData},
        config::params::ForkedParam,
        mldsa87_primitives::p2pkh_mldsa87_spk,
        tx::ValidatedTransaction,
        utxo::utxo_diff::UtxoDiff,
    };
    let manager = CoinbaseManager::new(150, 204, 1000, 100, ForkedParam::new_const(1000));
    assert_eq!(manager.calc_block_subsidy(196), subsidy);
    let worker = p2pkh_mldsa87_spk(&payout.as_bytes());
    let miner = MinerData::new(p2pkh_mldsa87_spk(&[0x77; 64]), Vec::<u8>::new());
    let dag = GhostdagData::new(197, 0.into(), receipt, BlockHashes::new(vec![receipt]), BlockHashes::new(vec![]), Default::default());
    let mut rewards = BlockHashMap::default();
    rewards.insert(receipt, BlockRewardData::new(subsidy, 0, 0, worker.clone()));
    let fee_split = kaspa_consensus_core::dns_finality::FeeSplitParams {
        subsidy_worker_base_bps: 6200,
        subsidy_worker_inclusion_bps: 800,
        subsidy_validator_bps: 3000,
        subsidy_service_bps: 0,
        normal_fee_worker_bps: 9000,
        normal_fee_validator_bps: 1000,
        normal_fee_service_bps: 0,
        finality_fee_validator_bps: 7500,
        finality_fee_worker_bps: 2500,
        finality_fee_service_bps: 0,
    };
    let split = Some(&fee_split);
    let cb = manager
        .expected_coinbase_transaction(
            197,
            0,
            miner.clone(),
            &dag,
            &rewards,
            &Default::default(),
            &[],
            split,
            (0, 0),
            0,
            &Default::default(),
            false,
            &Default::default(),
            &Default::default(),
            &Default::default(),
        )
        .unwrap()
        .tx;
    assert!(
        manager
            .compare_coinbase_transaction_v2(
                &cb,
                197,
                0,
                miner,
                &dag,
                &rewards,
                &Default::default(),
                &[],
                split,
                (0, 0),
                0,
                &Default::default(),
                false,
                &Default::default(),
                &Default::default(),
                &Default::default()
            )
            .unwrap()
            .matches
    );
    let mut utxos = UtxoDiff::default();
    utxos.add_transaction(&ValidatedTransaction::new_coinbase(&cb), 198).unwrap();
    let outpoint = TransactionOutpoint::new(cb.id(), 0);
    let output = &utxos.add[&outpoint];
    assert!(output.is_coinbase);
    assert_eq!(output.script_public_key, worker);
    assert_eq!(output.amount, debit);
    assert_eq!(utxos.with_diff(&utxos.as_reversed()).unwrap(), UtxoDiff::default());
    eprintln!("fixture workerOutpoint={}:0 amount={} acceptingDaa={}", cb.id(), output.amount, output.block_daa_score);
    output.block_daa_score
}
