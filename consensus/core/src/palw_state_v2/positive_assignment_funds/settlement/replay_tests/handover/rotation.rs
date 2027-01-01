//! Raw registration fold only. Input script and selected ancestry are
//! supplied by the outer native owner, not established by this fixture.
use super::*;
use crate::{
    config::params::{ForkActivation, PositiveAssignmentFenceV2, PositiveCourtFenceV2, TESTNET_PARAMS},
    palw_native_resource_v1::{NativeDemandCheckerV1, NativeSnapshotResourceLimitsV1, arm_native_logical_limits_v1},
    palw_prompt_ids_v1::PalwPromptIdsFormV1,
    palw_state_v2::positive_assignment::InitialRelayFeeStageV2,
    tx::{ScriptPublicKey, TransactionInput, TransactionOutput, UtxoEntry},
};

#[test]
fn personal_r2_raw_preview_and_fold_observe_the_same_charge_and_require_both_signatures() {
    let limits = NativeSnapshotResourceLimitsV1 { memory_bytes: 64 << 20, database_bytes: 1 << 20 };
    arm_native_logical_limits_v1(Some(limits));
    let checker = NativeDemandCheckerV1::new(limits);
    let PersonalRelay { installed, a, mut next, r2, auth, .. } = personal_relay_prefix();
    let mut network = TESTNET_PARAMS;
    let activation = ForkActivation::new(0);
    let positive = PositiveCourtFenceV2::unapproved_probe_at(activation);
    network.palw_positive_assignment_v2 = Some(PositiveAssignmentFenceV2 {
        activation,
        policy: assignment_probe::policy(&positive),
        native_preimages: None,
        service_capacity: None,
    });
    network.palw_positive_court_v2 = Some(positive);
    // Capture the R2 service schedule independently of the prior R.
    let mut fence = relay_probe::relay_fence(0);
    fence.physical.max_heap_bytes = 4 << 20;
    fence.policy.physical_custody_profile = fence.physical.id();
    network.palw_positive_funding_relay_v2 = Some(fence.clone());
    next.physical_custody_profile = fence.physical.id();
    next.relay_policy = fence.policy.id();
    next.relay_ruleset = network.palw_positive_funding_relay_rule_scope_v2_at(r2.accepted_daa).unwrap().ruleset();
    let quote = fence.fees.registration_quote(&fence.policy, &fence.physical, &next, r2.accepted_daa).unwrap();
    let gross = quote.fee + 12;
    let observed = FundingRelayCarrierFeesV2::new(gross, 5, gross - 5, 7).unwrap();
    let open = AssignmentRelayOpenV2 { material: a.admission_material, refund_before: 500 };
    let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0).unwrap();
    let extras = PalwTransitionExtrasV1::default();
    let builder = || TransitionBuilder::new(&installed, &params, false, false, false, false, &extras);
    let action = |body: FundingRelayRegistrationBodyV2, fees, original| {
        let mut payload = vec![1, 0, 176];
        payload.extend(borsh::to_vec(&body).unwrap());
        let spk = ScriptPublicKey::from_vec(0, vec![]);
        let tx = Transaction::new(
            0,
            vec![TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(801), 0), vec![], 0, 0)],
            vec![TransactionOutput::new(9, spk.clone())],
            0,
            crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            payload,
        );
        let origin = AcceptedOrigin { carrier_transaction: NativeHash64(tx.id().as_bytes()), ..r2 };
        let rules = NativeAssignmentRulesV2::resolve(
            &network,
            r2.accepted_daa,
            Hash64::from_bytes(next.contract_network.0),
            PalwPromptIdsFormV1::Flat,
        )
        .unwrap();
        let raw = PositiveAssignmentRawActionV2::from_native_transport_v2(
            vec![tx].into(),
            0,
            vec![UtxoEntry::new(gross + 9, spk, 0, false)],
            gross,
            origin,
            Hash64::from_bytes(a.origin.accepting_block.0),
            None,
            rules,
            checker.reserve_requests_v1(100_000, 0).unwrap(),
            checker.reserve_requests_v1(100_000, 0).unwrap(),
        )
        .unwrap()
        .with_signed_anchor_clock_v2(Hash64::from_bytes(next.contract_anchor.0), 0)
        .unwrap()
        .with_relay_carrier_fees_v2(fees)
        .unwrap();
        if original { raw.with_case_relay_contract_v2(a.id(), open).unwrap() } else { raw }
    };
    let point = point(r2);
    let body = signed_personal_body(next);
    let mut preview = builder();
    let plan = preview
        .install_initial_assignment_relay_v2(
            &point,
            &action(body.clone(), observed.before_registration(), true),
            InitialRelayFeeStageV2::Preview,
        )
        .unwrap();
    assert_eq!(plan, observed);
    let mut fold = builder();
    let raw = action(body.clone(), observed, true);
    fold.apply_positive_assignment_raw_v2(&point, &raw).unwrap();
    assert_eq!(preview.entries, fold.entries);
    assert_eq!(fold.entries.len(), 2);
    let pending = fold.state.state_root();
    assert!(fold.apply_positive_assignment_raw_v2(&point, &raw).is_err());
    assert_eq!(fold.state.state_root(), pending);
    assert_eq!(preview.entries, fold.entries);
    let mut purpose = body.clone();
    purpose.purpose_signature[0] ^= 1;
    let mut relay = body.clone();
    relay.relay_signature[0] ^= 1;
    for invalid in [
        action(body.clone(), observed, false),
        action(body, observed.before_registration(), true),
        action(purpose, observed, true),
        action(relay, observed, true),
        action(signed_personal_body(auth.terms), observed, true),
    ] {
        let mut rejected = builder();
        assert!(rejected.apply_positive_assignment_raw_v2(&point, &invalid).is_err());
        assert!(rejected.entries.is_empty());
        assert_eq!(rejected.state.state_root(), installed.state_root());
    }
}

#[test]
fn poster_successor_binds_both_signatures_and_payer_to_one_payment_only() {
    use crate::palw_positive_funding_relay_v2::LiveRelaySignaturesV2;
    arm_native_logical_limits_v1(Some(NativeSnapshotResourceLimitsV1 { memory_bytes: 64 << 20, database_bytes: 1 << 20 }));
    let PersonalRelay { mut next, auth, .. } = personal_relay_prefix();
    next.funding_purpose = RelayFundingPurposeV2::PosterA;
    let key = auth.payer_key;
    let body = signed_personal_body(next);
    let owner = LiveRelaySignaturesV2::default();
    let budget = 32_000;
    assert!(owner.verify(&body, &key, 1).is_err());
    owner.verify(&body, &key, budget).unwrap();
    assert!(owner.verify(&body, &key, 1).is_err());
    let mut wrong_key = key;
    wrong_key[0] ^= 1;
    assert!(owner.verify(&body, &wrong_key, budget).is_err());
    for purpose in [true, false] {
        let mut changed = body.clone();
        if purpose {
            changed.purpose_signature[0] ^= 1;
        } else {
            changed.relay_signature[0] ^= 1;
        }
        assert!(owner.verify(&changed, &key, budget).is_err());
        assert!(LiveRelaySignaturesV2::default().verify(&changed, &key, budget).is_err());
    }
    // Another correctly signed body is only valid for a fresh job.
    next.expected_amount += 1;
    let replacement = signed_personal_body(next);
    assert!(owner.verify(&replacement, &key, budget).is_err());
    LiveRelaySignaturesV2::default().verify(&replacement, &key, budget).unwrap();
    owner.verify(&body, &key, budget).unwrap();
}

#[test]
fn bind_result_only_shares_the_exact_case_registration_within_one_action() {
    use crate::palw_positive_funding_relay_v2::LiveRelaySignaturesV2;
    use misaka_palw_positive_contract::identity::{FundingConsentId, FundingScopeId, ResultId};
    arm_native_logical_limits_v1(Some(NativeSnapshotResourceLimitsV1 { memory_bytes: 64 << 20, database_bytes: 1 << 20 }));
    let PersonalRelay { mut next, auth, .. } = personal_relay_prefix();
    let key = auth.payer_key;
    let owner = LiveRelaySignaturesV2::default();
    let budget = 32_000;
    assert!(owner.verify(&signed_personal_body(next), &key, budget).is_err());
    next.funding_purpose = RelayFundingPurposeV2::CaseC;
    next.target = RelayTargetV2::InitialCase {
        result: ResultId(Digest([41; 64])),
        funding_scope: FundingScopeId(Digest([42; 64])),
        consent: FundingConsentId(Digest([43; 64])),
    };
    let body = signed_personal_body(next);
    owner.verify(&body, &key, budget).unwrap();
    owner.verify(&body, &key, budget).unwrap();
    let mut altered = body.clone();
    altered.relay_signature[1] ^= 1;
    assert!(owner.verify(&altered, &key, budget).is_err());
    next.expected_amount += 1;
    let another = signed_personal_body(next);
    assert!(owner.verify(&another, &key, budget).is_err());
    LiveRelaySignaturesV2::default().verify(&another, &key, budget).unwrap();
}

fn replay_registration(rows: &PositiveAuxRowsV2, terms: FundingRelayTermsV2, r2: AcceptedOrigin) -> Result<(), PalwStateV2Error> {
    let (r, pending) = signed_personal_registration(terms, r2);
    let mut prefix = rows.clone();
    insert(&mut prefix, Body::FundingRelayAuthorization(r));
    let v = NativeRowValue::new(Body::FundingRelayCustody(pending)).unwrap();
    let k = v.body.key().encode();
    let bytes = v.encode().unwrap();
    check_replay_tail(&prefix, KERNEL_AUX_TABLE, &k, None, Some(&bytes))?;
    prefix.insert((KERNEL_AUX_TABLE, k.clone()), bytes.clone());
    check_replay_tail(&prefix, KERNEL_AUX_TABLE, &k, None, Some(&bytes))
}

#[test]
fn pending_case_rotation_requires_the_selected_case_reservation_and_a_positive_debit() {
    use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture_for;
    use crate::palw_positive_rows_v2::tests::signed_bundle_for_assignment;
    let PersonalRelay { auth, next, r2, spend, .. } = personal_relay_prefix();
    let (mut a, ..) = journal_fixture_for(auth.payer_key);
    a.worker_key = *ml::generate_key_pair([1; 32]).verification_key.as_ref();
    a.source_consent.budget.retention_until = 480;
    a.bundle.source_consent = a.source_consent.id();
    let (_, _, mut c, mut f, ..) = signed_bundle_for_assignment(1, true, Some(&a), 31);
    let original = f.original_outpoint;
    let registered = AcceptedOrigin { accepted_tx_ordinal: 2, carrier_transaction: NativeHash64([90; 64]), ..a.origin };
    let at = AcceptedOrigin { accepted_tx_ordinal: 1, carrier_transaction: original.transaction, ..r2 };
    a.status = AssignmentStatusV2::Consumed { case: c.case, result: c.result };
    a.last_event = at;
    f.funding_origin = at;
    f.last_settlement = None;
    c.last_event = at;
    c.reservation = crate::palw_positive_assignment_material_v2::assigned_case_reservation_v2(&a, at, &c, &f);
    let first = FundingRelayTermsV2 {
        assignment: a.id(),
        payer_bond: a.bundle.terms.poster,
        funding_purpose: RelayFundingPurposeV2::CaseC,
        target: RelayTargetV2::InitialCase { result: c.result, funding_scope: f.consent.scope, consent: f.consent.id() },
        funding_outpoint: original,
        expected_amount: f.initial_locked,
        ..next
    };
    let (old, mut hold) = signed_personal_registration(first, registered);
    hold.binding = Some(FundingRelayBindingV2 {
        origin: at,
        original_funding: original,
        original_contract: f.consent.id().0,
        predecessor: None,
        reservation: c.reservation,
    });
    let terms = FundingRelayTermsV2 {
        target: RelayTargetV2::Continuation {
            original_funding: original,
            predecessor: original,
            parent_spend: spend.carrier_transaction,
            original_contract: f.consent.id().0,
        },
        expected_amount: f.initial_locked - 1,
        funding_outpoint: next.funding_outpoint,
        ..first
    };
    let mut rows = PositiveAuxRowsV2::new();
    insert(&mut rows, Body::Assignment(a.clone()));
    insert(&mut rows, Body::Funding(f.clone()));
    insert(&mut rows, Body::Case(c));
    let open = AssignmentRelayOpenV2 { material: a.admission_material, refund_before: 500 };
    assert!(open.retained_case(&rows, &a, &mut 4).is_err());
    insert(&mut rows, Body::FundingRelayAuthorization(old));
    insert(&mut rows, Body::FundingRelayCustody(hold));
    let mut work = 4;
    open.retained_case(&rows, &a, &mut work).unwrap();
    assert_eq!(work, 0);
    let longer = AssignmentRelayOpenV2 { refund_before: 501, ..open };
    assert!(longer.retained_case(&rows, &a, &mut 4).is_err());
    replay_registration(&rows, terms, r2).unwrap();
    assert!(replay_registration(&rows, FundingRelayTermsV2 { expected_amount: first.expected_amount, ..terms }, r2).is_err());
    // The current output is gone. C's original registration still
    // protects rollback and must cover the Open independently.
    f.current_outpoint = None;
    let at = AcceptedOrigin { accepted_daa: 490, ..spend };
    f.last_settlement = Some(AcceptedMaterial { origin: at, digest: Digest(at.carrier_transaction.0) });
    for leg in [&mut f.fee, &mut f.capital, &mut f.surplus] {
        leg.refunded = leg.remaining;
        leg.remaining = 0;
    }
    let mut discharged = rows.clone();
    insert(&mut discharged, Body::Funding(f));
    let mut work = 3;
    open.retained_case(&discharged, &a, &mut work).unwrap();
    assert_eq!(work, 0);
    assert_eq!(open.retained_case(&discharged, &a, &mut 2).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    assert_eq!(longer.retained_case(&discharged, &a, &mut 3).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    c.reservation.digest.0[0] ^= 1;
    insert(&mut rows, Body::Case(c));
    assert!(replay_registration(&rows, terms, r2).is_err());
}

#[test]
fn pending_poster_rotation_reopens_the_unspent_account_and_bound_pair_on_both_edges() {
    use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture_for;
    let PersonalRelay { auth, next, r2, spend, .. } = personal_relay_prefix();
    let (mut a, f, ..) = journal_fixture_for(auth.payer_key);
    a.source_consent.budget.retention_until = 480;
    a.bundle.source_consent = a.source_consent.id();
    let original = f.original_outpoint;
    let first = FundingRelayTermsV2 {
        assignment: a.id(),
        payer_bond: a.bundle.terms.poster,
        funding_purpose: RelayFundingPurposeV2::PosterA,
        target: RelayTargetV2::InitialAssignment { bundle: a.bundle.id(), poster_nonce: a.bundle.terms.poster_nonce },
        funding_outpoint: original,
        expected_amount: f.initial_locked,
        ..next
    };
    let registration = AcceptedOrigin {
        accepted_daa: 9,
        accepted_blue_score: 9,
        accepting_block: NativeHash64([9; 64]),
        carrier_block: NativeHash64([9; 64]),
        carrier_transaction: NativeHash64([91; 64]),
        ..a.origin
    };
    let (first_auth, mut hold) = signed_personal_registration(first, registration);
    hold.binding = Some(FundingRelayBindingV2 {
        origin: f.funding_origin,
        original_funding: original,
        original_contract: a.bundle.id(),
        predecessor: None,
        reservation: f.reservation,
    });
    let mut rows = PositiveAuxRowsV2::new();
    insert(&mut rows, Body::Assignment(a.clone()));
    insert(&mut rows, Body::AssignmentFunding(f.clone()));
    let open = AssignmentRelayOpenV2 { material: a.admission_material, refund_before: 500 };
    assert!(open.retained_cursors(&rows, &a, 0, 3).is_err());
    insert(&mut rows, Body::FundingRelayAuthorization(first_auth));
    assert!(open.retained_cursors(&rows, &a, 0, 3).is_err());
    let terms = FundingRelayTermsV2 {
        target: RelayTargetV2::Continuation {
            original_funding: original,
            predecessor: original,
            parent_spend: spend.carrier_transaction,
            original_contract: a.bundle.id(),
        },
        expected_amount: f.initial_locked - 5,
        funding_outpoint: next.funding_outpoint,
        ..first
    };
    let replay = |rows: &PositiveAuxRowsV2, terms| replay_registration(rows, terms, r2);
    assert!(replay(&rows, terms).is_err());
    insert(&mut rows, Body::FundingRelayCustody(hold.clone()));
    assert_eq!(open.retained_cursors(&rows, &a, 0, 3).unwrap(), 0);
    assert_eq!(open.retained_cursors(&rows, &a, 0, 2).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    replay(&rows, terms).unwrap();
    assert!(replay(&rows, FundingRelayTermsV2 { expected_amount: f.initial_locked, ..terms }).is_err());
    hold.binding = None;
    insert(&mut rows, Body::FundingRelayCustody(hold));
    assert!(open.retained_cursors(&rows, &a, 0, 3).is_err());
    assert!(replay(&rows, terms).is_err());
}

#[test]
fn full_poster_preflight_requires_a_rotation_after_open_covering_the_original_reserve() {
    use crate::palw_positive_assignment_funds_v2::{
        SelectedFundingV2, native_assignment_outpoint_v2, tentative_tests::journal_fixture_for,
    };
    use crate::palw_positive_relay_signature_v2::assignment_relay_payload_v2;
    let PersonalRelay { auth, next, r2, spend, .. } = personal_relay_prefix();
    let (a, mut f, ..) = journal_fixture_for(auth.payer_key);
    let original = f.original_outpoint;
    f.fee.paid += 5;
    f.fee.remaining -= 5;
    f.earned_service_due = 0;
    f.last_settlement = Some(AcceptedMaterial { origin: spend, digest: Digest([55; 64]) });
    f.current_outpoint = Some(next.funding_outpoint);
    let amount = f.remaining().unwrap();
    let source = native_assignment_outpoint_v2(next.funding_outpoint);
    let spk = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&a.bundle.terms.refund_payload.0);
    let coin = UtxoEntry::new(amount, spk.clone(), spend.accepted_daa, false);
    let inspect = |registration, custody_until_daa| {
        let terms = FundingRelayTermsV2 {
            assignment: a.id(),
            payer_bond: a.bundle.terms.poster,
            funding_purpose: RelayFundingPurposeV2::PosterA,
            target: RelayTargetV2::Continuation {
                original_funding: original,
                predecessor: original,
                parent_spend: spend.carrier_transaction,
                original_contract: a.bundle.id(),
            },
            expected_amount: amount,
            custody_until_daa,
            ..next
        };
        let (r, mut hold) = signed_personal_registration(terms, registration);
        hold.binding = Some(FundingRelayBindingV2 {
            origin: spend,
            predecessor: Some(original),
            original_funding: original,
            original_contract: a.bundle.id(),
            reservation: assignment_relay_rotation_reservation_v2(spend, f.reservation, hold.reservation),
        });
        hold.check_pair(&r).unwrap();
        let template = FundingRelaySignatureTemplateV2::new(a.id(), source, amount, r.payer_key).unwrap();
        let script = template.unlock_script(&hold.relay_signature).unwrap();
        let tx = Transaction::new(
            0,
            vec![TransactionInput::new(source, script, 0, 1)],
            vec![TransactionOutput::new(amount, spk.clone())],
            0,
            crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            assignment_relay_payload_v2(a.id()).to_vec(),
        );
        let mut state = parent(PositiveAuxRowsV2::new());
        let rows = &mut state.kernel_route.as_mut().unwrap().aux;
        insert(rows, Body::Assignment(a.clone()));
        insert(rows, Body::AssignmentFunding(f.clone()));
        insert(rows, Body::FundingRelayAuthorization(r));
        insert(rows, Body::FundingRelayCustody(hold));
        SelectedFundingV2::read(&state).unwrap().full_relay_source_v2(&state, &tx, &coin)
    };
    let end = a.bundle.terms.reserve_until_daa + auth.policy.rollback_margin_daa;
    assert_eq!(inspect(r2, end), Ok(Some(a.id())));
    assert!(inspect(r2, end - 1).is_err());
    let early = AcceptedOrigin { carrier_transaction: r2.carrier_transaction, accepted_tx_ordinal: 0, ..a.origin };
    assert!(inspect(early, end).is_err());
}

#[test]
fn full_join_preflight_reopens_the_personal_reservation_after_a_partial_spend() {
    use crate::palw_positive_assignment_funds_v2::{SelectedFundingV2, native_assignment_outpoint_v2};
    use crate::palw_positive_relay_signature_v2::assignment_relay_payload_v2;
    let PersonalRelay { mut installed, a, mut f, auth: initial, custody, next, r2, spend, .. } = personal_relay_prefix();
    let (auth, mut hold) = signed_personal_registration(FundingRelayTermsV2 { custody_until_daa: 520, ..next }, r2);
    hold.binding = Some(FundingRelayBindingV2 {
        origin: spend,
        predecessor: Some(f.original_outpoint),
        reservation: assignment_relay_rotation_reservation_v2(spend, f.reservation, hold.reservation),
        ..custody.binding.unwrap()
    });
    f.current_outpoint = Some(next.funding_outpoint);
    f.last_settlement = Some(AcceptedMaterial { origin: spend, digest: Digest([55; 64]) });
    f.fee.paid += 2;
    f.fee.remaining -= 2;
    f.earned_service_due = 0;
    let source = native_assignment_outpoint_v2(next.funding_outpoint);
    let amount = f.remaining().unwrap();
    let template = FundingRelaySignatureTemplateV2::new(a.id(), source, amount, auth.payer_key).unwrap();
    let script = template.unlock_script(&hold.relay_signature).unwrap();
    let spk = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&next.refund_payload.0);
    let entry = UtxoEntry::new(amount, spk.clone(), spend.accepted_daa, false);
    let tx = Transaction::new(
        0,
        vec![TransactionInput::new(source, script, 0, 1)],
        vec![TransactionOutput::new(amount, spk)],
        0,
        crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        assignment_relay_payload_v2(a.id()).to_vec(),
    );
    let rows = &mut installed.kernel_route.as_mut().unwrap().aux;
    insert(rows, Body::AssignmentProverFunding(f));
    insert(rows, Body::FundingRelayAuthorization(auth.clone()));
    insert(rows, Body::FundingRelayCustody(hold.clone()));
    let locks = SelectedFundingV2::read(&installed).unwrap();
    assert_eq!(locks.full_relay_source_v2(&installed, &tx, &entry), Ok(Some(a.id())));
    // The pair still authenticates the same input, amount and script.
    // Replacing the personal lease cannot authorize this selected R2.
    let saved = hold.clone();
    hold.binding.as_mut().unwrap().reservation.digest.0[0] ^= 1;
    hold.check_pair(&auth).unwrap();
    insert(&mut installed.kernel_route.as_mut().unwrap().aux, Body::FundingRelayCustody(hold));
    assert!(locks.full_relay_source_v2(&installed, &tx, &entry).is_err());
    insert(&mut installed.kernel_route.as_mut().unwrap().aux, Body::FundingRelayCustody(saved.clone()));
    assert_eq!(locks.full_relay_source_v2(&installed, &tx, &entry), Ok(Some(a.id())));

    // The live R2 is intact and covers ten more scores. It cannot
    // supply the shorter original undertaking or replace its reservation.
    let first = custody.retention_until_daa - initial.policy.rollback_margin_daa;
    let later = saved.retention_until_daa - auth.policy.rollback_margin_daa;
    assert!(first < later);
    let inspect = |state: &PalwChainStateV2| locks.with_full_relay_source_v2(state, &tx, &entry, |_, end| Ok(end));
    assert_eq!(inspect(&installed), Ok(Some(first)));
    let mut changed = custody.clone();
    changed.binding.as_mut().unwrap().reservation.digest.0[0] ^= 1;
    changed.check_pair(&initial).unwrap();
    insert(&mut installed.kernel_route.as_mut().unwrap().aux, Body::FundingRelayCustody(changed));
    assert!(inspect(&installed).is_err());
    let funding = custody.funding_outpoint;
    let purpose = custody.purpose;
    for key in [NativeRowKey::FundingRelayCustody { funding, purpose }, NativeRowKey::FundingRelayAuthorization { funding, purpose }] {
        installed.kernel_route.as_mut().unwrap().aux.remove(&(KERNEL_AUX_TABLE, key.encode())).unwrap();
        assert!(inspect(&installed).is_err());
    }
    insert(&mut installed.kernel_route.as_mut().unwrap().aux, Body::FundingRelayCustody(custody));
    assert!(inspect(&installed).is_err());
    insert(&mut installed.kernel_route.as_mut().unwrap().aux, Body::FundingRelayAuthorization(initial));
    assert_eq!(inspect(&installed), Ok(Some(first)));
}

#[test]
fn full_preflight_requires_the_selected_join_coin_and_literal_registered_unlock() {
    use crate::palw_positive_assignment_funds_v2::{SelectedFundingV2, native_assignment_outpoint_v2};
    use crate::palw_positive_relay_signature_v2::{assignment_full_request_v2, assignment_relay_payload_v2};
    let PersonalRelay { installed, f, auth, custody, a, .. } = personal_relay_prefix();
    let locks = SelectedFundingV2::read(&installed).unwrap();
    let source = native_assignment_outpoint_v2(f.current_outpoint.unwrap());
    let amount = f.remaining().unwrap();
    let template = FundingRelaySignatureTemplateV2::new(a.id(), source, amount, auth.payer_key).unwrap();
    let script = template.unlock_script(&custody.relay_signature).unwrap();
    let spk = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&auth.terms.refund_payload.0);
    let entry = UtxoEntry::new(amount, spk.clone(), f.funding_origin.accepted_daa, false);
    let mut tx = Transaction::new(
        0,
        vec![TransactionInput::new(source, script, 0, 1)],
        vec![TransactionOutput::new(amount, spk)],
        0,
        crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        assignment_relay_payload_v2(a.id()).to_vec(),
    );
    let check = |tx: &Transaction, coin: &UtxoEntry| locks.full_relay_source_v2(&installed, tx, coin).unwrap();
    assert_eq!(check(&tx, &entry), Some(a.id()));
    // The signed initial amount still matches when the entire liability
    // is relabelled as surplus. Full requires an intact personal lock.
    let mut changed = installed.clone();
    let mut empty = f.clone();
    empty.surplus.initial += empty.capital.initial;
    empty.surplus.remaining += empty.capital.remaining;
    empty.capital.initial = 0;
    empty.capital.remaining = 0;
    empty.liability_floor = 0;
    empty.validate_shape().unwrap();
    insert(&mut changed.kernel_route.as_mut().unwrap().aux, Body::AssignmentProverFunding(empty));
    assert!(SelectedFundingV2::read(&changed).unwrap().full_relay_source_v2(&changed, &tx, &entry).is_err());
    for changed in [
        UtxoEntry { amount: amount - 1, ..entry.clone() },
        UtxoEntry { block_daa_score: entry.block_daa_score + 1, ..entry.clone() },
        UtxoEntry { is_coinbase: true, ..entry.clone() },
        UtxoEntry { script_public_key: ScriptPublicKey::from_vec(0, vec![]), ..entry.clone() },
    ] {
        assert_eq!(check(&tx, &changed), None);
    }
    for byte in [0, 3, 3 + misaka_palw_positive_contract::identity::SIGNATURE_BYTES, tx.inputs[0].signature_script.len() - 1] {
        tx.inputs[0].signature_script[byte] ^= 1;
        tx.finalize();
        assert_eq!(check(&tx, &entry), None);
        tx.inputs[0].signature_script[byte] ^= 1;
    }
    for byte in [0, 2, 7, 8, 72, 73, 76] {
        tx.payload[byte] ^= 1;
        tx.finalize();
        assert_eq!(check(&tx, &entry), None);
        tx.payload[byte] ^= 1;
    }
    tx.finalize();
    assert_eq!(check(&tx, &entry), Some(a.id()));
    let mut missing = installed.clone();
    let key = NativeRowKey::FundingRelayCustody { funding: f.original_outpoint, purpose: RelayFundingPurposeV2::ProverJoin };
    missing.kernel_route.as_mut().unwrap().aux.remove(&(KERNEL_AUX_TABLE, key.encode())).unwrap();
    assert!(locks.full_relay_source_v2(&missing, &tx, &entry).is_err());
    let key = NativeRowKey::FundingRelayAuthorization { funding: f.original_outpoint, purpose: RelayFundingPurposeV2::ProverJoin };
    missing.kernel_route.as_mut().unwrap().aux.remove(&(KERNEL_AUX_TABLE, key.encode())).unwrap();
    assert_eq!(locks.full_relay_source_v2(&missing, &tx, &entry), Ok(None));
    let requires = |row: &AssignmentRow, cutoff: Option<u64>| {
        assert_eq!(row.id(), a.id());
        cutoff.map(Some).ok_or("reacquire")
    };
    assert_eq!(locks.with_full_relay_source_v2(&missing, &tx, &entry, requires), Err("reacquire"));
    assert_eq!(
        locks.with_full_relay_source_v2(&installed, &tx, &entry, requires),
        Ok(Some(custody.retention_until_daa - auth.policy.rollback_margin_daa))
    );
    tx.inputs.push(tx.inputs[0].clone());
    tx.finalize();
    assert_eq!(check(&tx, &entry), None);
    tx.payload.push(0);
    assert!(assignment_full_request_v2(&tx).is_none());
}

#[test]
fn retained_join_requires_a_complete_live_pair_even_after_retirement_but_not_after_discharge() {
    let PersonalRelay { mut installed, a, mut role, f, spend, .. } = personal_relay_prefix();
    let rows = &mut installed.kernel_route.as_mut().unwrap().aux;
    role.retired = true;
    insert(rows, Body::AssignmentRole(role));
    let open = AssignmentRelayOpenV2 { material: a.admission_material, refund_before: 500 };
    let mut work = 3;
    open.retained_joins(rows, &a, 1, &mut work).unwrap();
    assert_eq!(work, 0);
    assert!(open.retained_joins(rows, &a, 0, &mut 3).is_err());
    let funding = f.original_outpoint;
    let purpose = RelayFundingPurposeV2::ProverJoin;
    for key in [NativeRowKey::FundingRelayAuthorization { funding, purpose }, NativeRowKey::FundingRelayCustody { funding, purpose }] {
        rows.remove(&(KERNEL_AUX_TABLE, key.encode())).unwrap();
        assert!(open.retained_joins(rows, &a, 1, &mut 3).is_err());
    }
    // Only a zero-balance cursor stops requiring the current pair.
    // The separate settlement walk still verifies the actual refunds.
    discharge_personal_join(rows, f, spend);
    let mut work = 3;
    open.retained_joins(rows, &a, 1, &mut work).unwrap();
    assert_eq!(work, 0);
    assert_eq!(open.retained_joins(rows, &a, 1, &mut 2).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
}

fn discharge_personal_join(rows: &mut PositiveAuxRowsV2, mut f: AssignmentProverFundingRow, spend: AcceptedOrigin) {
    f.current_outpoint = None;
    let at = AcceptedOrigin { accepted_daa: 490, ..spend };
    f.last_settlement = Some(AcceptedMaterial { origin: at, digest: Digest(at.carrier_transaction.0) });
    f.fee.remaining -= 2;
    f.fee.paid = 2;
    f.earned_service_due = 0;
    f.liability_floor = 0;
    for leg in [&mut f.fee, &mut f.capital, &mut f.surplus] {
        leg.refunded = leg.remaining;
        leg.remaining = 0;
    }
    f.validate_shape().unwrap();
    insert(rows, Body::AssignmentProverFunding(f));
}

#[test]
fn discharged_join_still_checks_the_original_signed_refund_end_until_pair_collection() {
    let PersonalRelay { mut installed, a, f, spend, .. } = personal_relay_prefix();
    let rows = &mut installed.kernel_route.as_mut().unwrap().aux;
    let open = AssignmentRelayOpenV2 { material: a.admission_material, refund_before: 500 };
    let funding = f.original_outpoint;
    let purpose = RelayFundingPurposeV2::ProverJoin;
    discharge_personal_join(rows, f, spend);
    open.retained_joins(rows, &a, 1, &mut 3).unwrap();
    let longer = AssignmentRelayOpenV2 { refund_before: 501, ..open };
    assert_eq!(longer.retained_joins(rows, &a, 1, &mut 3).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    let key = NativeRowKey::FundingRelayAuthorization { funding, purpose };
    rows.remove(&(KERNEL_AUX_TABLE, key.encode())).unwrap();
    assert_eq!(open.retained_joins(rows, &a, 1, &mut 3).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn spent_relay_checks_the_original_refund_end_for_each_intermediate_case_and_join_coin() {
    use std::io::ErrorKind;
    let PersonalRelay { a, f, custody, next, r2, spend, .. } = personal_relay_prefix();
    for purpose in [RelayFundingPurposeV2::CaseC, RelayFundingPurposeV2::ProverJoin] {
        let mut rows = PositiveAuxRowsV2::new();
        let terms = FundingRelayTermsV2 { funding_purpose: purpose, ..next };
        let funding = terms.funding_outpoint;
        let check = |aux: &PositiveAuxRowsV2, end, work: &mut u64| {
            AssignmentRelayOpenV2::spent_pair(aux, a.id(), purpose, funding, 480..end, work)
        };
        // A collected historical package is not the current live pair.
        check(&rows, 500, &mut 2).unwrap();
        assert_eq!(check(&rows, 500, &mut 1).unwrap_err().kind(), ErrorKind::WouldBlock);
        let (auth, mut hold) = signed_personal_registration(terms, r2);
        insert(&mut rows, Body::FundingRelayAuthorization(auth));
        assert_eq!(check(&rows, 500, &mut 2).unwrap_err().kind(), ErrorKind::InvalidData);
        insert(&mut rows, Body::FundingRelayCustody(hold.clone()));
        assert_eq!(check(&rows, 500, &mut 2).unwrap_err().kind(), ErrorKind::InvalidData);
        let reservation = if purpose == RelayFundingPurposeV2::CaseC {
            crate::palw_positive_assignment_funds_v2::case_relay_rotation_reservation_v2(spend, f.reservation, hold.reservation)
        } else {
            assignment_relay_rotation_reservation_v2(spend, f.reservation, hold.reservation)
        };
        hold.binding = Some(FundingRelayBindingV2 {
            origin: spend,
            predecessor: Some(f.original_outpoint),
            reservation,
            ..custody.binding.unwrap()
        });
        insert(&mut rows, Body::FundingRelayCustody(hold));
        let mut work = 2;
        check(&rows, 500, &mut work).unwrap();
        assert_eq!(work, 0);
        assert_eq!(check(&rows, 501, &mut 2).unwrap_err().kind(), ErrorKind::InvalidData);
        assert_eq!(check(&rows, 480, &mut 2).unwrap_err().kind(), ErrorKind::InvalidData);
    }
}

#[test]
fn retained_join_rotation_checks_the_current_coin_and_original_refund_tail_independently() {
    let PersonalRelay { mut installed, a, mut f, auth: initial, custody, next, r2, spend, .. } = personal_relay_prefix();
    let rows = &mut installed.kernel_route.as_mut().unwrap().aux;
    let open = AssignmentRelayOpenV2 { material: a.admission_material, refund_before: 500 };
    let original = f.original_outpoint;
    f.current_outpoint = Some(next.funding_outpoint);
    f.last_settlement = Some(AcceptedMaterial { origin: spend, digest: Digest([55; 64]) });
    f.fee.paid += 2;
    f.fee.remaining -= 2;
    f.earned_service_due = 0;
    let reservation = f.reservation;
    insert(rows, Body::AssignmentProverFunding(f));
    // The complete original pair cannot stand in for the current R2.
    assert!(open.retained_joins(rows, &a, 1, &mut 3).is_err());
    for until in [509, 510] {
        let (auth, mut hold) = signed_personal_registration(FundingRelayTermsV2 { custody_until_daa: until, ..next }, r2);
        hold.binding = Some(FundingRelayBindingV2 {
            origin: spend,
            predecessor: Some(original),
            reservation: assignment_relay_rotation_reservation_v2(spend, reservation, hold.reservation),
            ..custody.binding.unwrap()
        });
        if until == 509 {
            // Present an internally consistent hold with the full window,
            // but a payer signature that ends one tick too early.
            hold.retention_until_daa = 510;
            hold.reservation = auth.pending_reservation_material(510);
            hold.binding.as_mut().unwrap().reservation =
                assignment_relay_rotation_reservation_v2(spend, reservation, hold.reservation);
            hold.check_pair(&auth).unwrap();
        }
        insert(rows, Body::FundingRelayAuthorization(auth));
        insert(rows, Body::FundingRelayCustody(hold));
        assert_eq!(open.retained_joins(rows, &a, 1, &mut 5).is_ok(), until == 510);
    }
    assert_eq!(open.retained_joins(rows, &a, 1, &mut 4).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    // Now only the initial payer's signature ends early. A longer physical
    // lease and the complete current pair must not extend that signature.
    let (short, mut lease) =
        signed_personal_registration(FundingRelayTermsV2 { custody_until_daa: 509, ..initial.terms }, initial.origin);
    lease.retention_until_daa = 510;
    lease.reservation = short.pending_reservation_material(510);
    lease.binding = custody.binding;
    lease.check_pair(&short).unwrap();
    insert(rows, Body::FundingRelayAuthorization(short));
    insert(rows, Body::FundingRelayCustody(lease));
    assert_eq!(open.retained_joins(rows, &a, 1, &mut 5).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    insert(rows, Body::FundingRelayAuthorization(initial));
    insert(rows, Body::FundingRelayCustody(custody));
    let purpose = RelayFundingPurposeV2::ProverJoin;
    let key = NativeRowKey::FundingRelayAuthorization { funding: original, purpose };
    rows.remove(&(KERNEL_AUX_TABLE, key.encode())).unwrap();
    assert!(open.retained_joins(rows, &a, 1, &mut 5).is_err());
    let key = NativeRowKey::FundingRelayCustody { funding: original, purpose };
    rows.remove(&(KERNEL_AUX_TABLE, key.encode())).unwrap();
    // Restoring a collected pair is not permission to release the J.
    let mut work = 5;
    open.retained_joins(rows, &a, 1, &mut work).unwrap();
    assert_eq!(work, 0);
}
