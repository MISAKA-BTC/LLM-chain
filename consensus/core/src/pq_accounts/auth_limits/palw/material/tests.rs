use super::*;
use crate::{
    Hash64,
    palw_lifecycle_objects_v2::{PALW_LIFECYCLE_TX_VERSION_V2, PalwLifecycleTxPayloadV2},
    palw_material_release_recovery_v2::PalwMaterialRecoverySignatureV2,
    palw_monetary_material_v1::{
        PalwMaterialFeeEnrollmentV2, PalwMonetaryMaterialActionV1 as Action, PalwMonetaryMaterialEnrollmentV1 as Enrollment,
        PalwMonetaryMaterialOfferV1 as Offer, PalwMonetaryMaterialReplacementV1,
    },
    palw_state_v2::{PalwBondKeyV2, PalwConsensusObjectV2 as Object},
    pq_accounts::auth_limits::{Scheme, native_static},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint},
};

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn bond(n: u64) -> PalwBondKeyV2 {
    PalwBondKeyV2(TransactionOutpoint::new(h(n), 0))
}
fn sig() -> Vec<u8> {
    vec![0; SIG]
}
fn service(n: usize) -> Enrollment {
    Enrollment {
        terms: PalwMonetaryMaterialTermsV1 {
            version: 1,
            root: h(1),
            dependencies: vec![h(2)],
            exec_plan_root: Some(h(3)),
            sponsor: bond(4),
            nonce: h(5),
            policy: h(6),
            max_material_bytes: 30,
            material_manifest: None,
            native_session: None,
            window_daa: 20,
            enrollment_until_daa: 50,
            payment_relative_until_finality: true,
        },
        offers: (0..n)
            .map(|i| Offer { provider: bond(10 + i as u64), collateral_sompi: 1, prepaid_fee_sompi: 1, signature: sig() })
            .collect(),
    }
}
fn action_object(action: Action, signature: Vec<u8>) -> Object {
    Object::MonetaryMaterialActionV1 { action: Box::new(action), signer: bond(4), signature }
}
fn encoded(object: Object) -> Vec<u8> {
    borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object }).unwrap()
}
fn exact(object: Object, checks: u64) {
    let mut raw = encoded(object);
    let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, raw.clone());
    assert_eq!(native_static(&tx).unwrap(), Scheme::MlDsa87.cost().times(checks).unwrap());
    assert!(super::super::price(&raw[..raw.len() - 1]).is_err());
    raw.push(0);
    assert!(super::super::price(&raw).is_err());
}

#[test]
fn material_fees_retain_service_signatures_and_reject_misaligned_providers() {
    exact(Object::MonetaryMaterialEnrolledV1 { enrollment: Box::new(service(2)), signature: sig() }, 3);
    let replacement = PalwMonetaryMaterialReplacementV1 { root: h(1), previous: h(2), sequence: 1, enrollment: service(3) };
    exact(Object::MonetaryMaterialReplacedV1 { replacement: Box::new(replacement), signature: sig() }, 4);
    let mut fee =
        Box::new(PalwMaterialFeeEnrollmentV2 { ruleset: h(1), enrollment: service(3), provider_fee_signatures: vec![sig(); 3] });
    exact(action_object(Action::EnrollFeeV2(fee.clone()), sig()), 7);
    exact(action_object(Action::ReplaceFeeV2 { previous: h(2), sequence: 8, enrollment: fee.clone() }, sig()), 7);
    fee.provider_fee_signatures.pop();
    assert!(super::super::price(&encoded(action_object(Action::EnrollFeeV2(fee), sig()))).is_err());
}

#[test]
fn each_recovery_and_offer_counts_even_when_the_signers_are_the_same() {
    let monetary = Box::new(service(PROVIDERS));
    let terms = PalwMaterialRecoveryTermsV2 {
        version: 2,
        root: h(1),
        initial_consent: h(2),
        sponsor: bond(4),
        nonce: h(3),
        policy: h(6),
        max_generations: 3,
        all_generation_ack: true,
    };
    let providers = monetary
        .offers
        .iter()
        .map(|entry| PalwMaterialRecoverySignatureV2 { provider: entry.provider, signature: sig() })
        .collect::<Vec<_>>();
    let enroll = PalwMaterialRecoveryActionV2::FundedEnroll {
        monetary: monetary.clone(),
        terms,
        providers: providers.clone(),
        sponsor_signature: sig(),
    };
    exact(action_object(Action::RecoveryV2(Box::new(enroll)), sig()), 18);
    let replace = PalwMaterialRecoveryActionV2::ReplaceBeforeV4 {
        valid_until_daa: 40,
        recovery: h(3),
        replacement: Box::new(PalwMonetaryMaterialReplacementV1 { root: h(1), previous: h(2), sequence: 1, enrollment: *monetary }),
        providers,
        sponsor_signature: sig(),
    };
    exact(action_object(Action::RecoveryV2(Box::new(replace)), sig()), 18);
    let mut excess = service(PROVIDERS + 1);
    assert!(
        super::super::price(&encoded(Object::MonetaryMaterialEnrolledV1 { enrollment: Box::new(excess.clone()), signature: sig() }))
            .is_err()
    );
    excess.offers.pop();
    excess.offers[1].signature.pop();
    assert!(
        super::super::price(&encoded(Object::MonetaryMaterialEnrolledV1 { enrollment: Box::new(excess), signature: sig() })).is_err()
    );
}

#[test]
fn release_cannot_be_reused_as_an_unsigned_checkpoint_or_provider_action() {
    let release = Action::Release { root: h(1), consent: h(2), tail_block: h(3) };
    exact(action_object(release.clone(), vec![]), 0);
    assert!(super::super::price(&encoded(action_object(release, sig()))).is_err());
    let ack = Action::RecoveryV2(Box::new(PalwMaterialRecoveryActionV2::Acknowledge {
        root: h(1),
        receipt: h(2),
        stream: h(3),
        previous: h(4),
        sequence: 1,
    }));
    assert!(super::super::price(&encoded(action_object(ack.clone(), vec![]))).is_err());
    exact(action_object(ack, sig()), 1);
    exact(Object::DaTransferV1 { claim: h(1), producer: bond(4), signature: sig() }, 1);
}

#[test]
fn only_exec_root_and_not_its_historical_header_requires_the_root_bond() {
    use crate::palw_work_slice_v2::{PalwExecOriginWitnessV1, PalwWorkRootDeclarationV2};
    let declaration = PalwWorkRootDeclarationV2 {
        root_claim_id: h(1),
        canonical_job_id: h(2),
        input_root: h(3),
        kernel_version: 1,
        plan_root: h(4),
        total_work: 5,
        boundaries: vec![1, 5],
        initial_state_root: h(6),
        prefix_claim: h(7),
        evidence_policy_root: h(8),
        extra_executors: vec![bond(9)],
        expiry_daa: 100,
        signature: sig(),
    };
    exact(Object::ExecWorkRootOpenedV2 { declaration: Box::new(declaration) }, 1);
    exact(Object::ExecOriginRecordedV1 { witness: Box::new(PalwExecOriginWitnessV1 { claim: h(1), header: vec![0; 512] }) }, 0);
}

#[test]
fn class_metadata_and_provider_requests_reopen_one_selected_bond_each() {
    use crate::{
        palw_class_semantics_v1::PalwClassSemanticsDeclarationV1, palw_provider_court_v1::ProviderSubjectV1,
        palw_public_material_v1::PublicUnitV1, palw_tokenizer_rendering_v1::PalwTokenizerRenderingRuleV1,
    };
    let declaration = PalwClassSemanticsDeclarationV1 {
        version: 1,
        class_id: h(1),
        artifact_root: h(2),
        model_profile_id: h(3),
        runtime_manifest_hash: h(4),
        runtime_class_id: h(5),
        tokenizer_id: h(6),
        cu_ruleset_id: h(7),
        token_table_root: h(8),
        rendering_rule: PalwTokenizerRenderingRuleV1::QwenByteLevelJsonV1,
        raw_tokenizer_bytes: 10,
        tokenizer_key_events: 11,
        prefix_state_relation: None,
    };
    exact(Object::ClassSemanticsDeclaredV1 { declaration: Box::new(declaration), signature: sig() }, 1);
    exact(
        Object::ProviderChallengeV1 {
            subject: ProviderSubjectV1::KernelClaim { claim: h(1) },
            provider: bond(2),
            unit: PublicUnitV1::KernelCommitments,
            valid_until_daa: 3,
            challenger: bond(4),
            signature: sig(),
        },
        1,
    );
}

#[test]
fn derivation_requires_the_executor_key_and_one_fixed_signature() {
    use crate::palw_derived_v1::{PALW_DERIVED_V1_EXECUTOR_PUBKEY_LEN, PALW_DERIVED_V1_VERSION, PalwDerivedArtifactV1};
    let mut object = PalwDerivedArtifactV1 {
        version: PALW_DERIVED_V1_VERSION,
        network_domain: h(1),
        claim_id: h(2),
        output_root: h(3),
        grammar_id: h(4),
        transformer_id: h(5),
        kind: 1,
        dsl_hash: h(6),
        artifact_hash: h(7),
        artifact_bytes: 1,
        executor_pubkey: vec![0; PALW_DERIVED_V1_EXECUTOR_PUBKEY_LEN],
    };
    let frame = |value| Object::DerivedArtifactV1 { object: Box::new(value), signature: sig() };
    exact(frame(object.clone()), 1);
    object.executor_pubkey.pop();
    assert!(super::super::price(&encoded(frame(object))).is_err());
}

#[test]
fn bootstrap_and_routing_objects_each_have_one_signer_regardless_of_evidence() {
    use crate::{
        palw_reader_router_v2::PalwReaderRouterDeclarationV2,
        palw_routed_material_v2::{PalwRoutedMaterialAnswerV2, PalwRoutedMaterialReceiptV2, PalwRoutedMaterialTargetV2},
        palw_routing_court_v2::PalwRoutingCourtAccusationV2,
        palw_source_bootstrap_v1::PalwSourceBootstrapActionV1,
        palw_step_refute::{routing_v2::PalwRoutedStepRefutationV2, tests::skeleton_refutation},
    };
    for action in [
        PalwSourceBootstrapActionV1::Open { policy: h(1), epoch: 2, claim: h(3) },
        PalwSourceBootstrapActionV1::ApproveWithLiabilityV2 { work: h(1), slot: 0, statement: h(2), signed_daa: 3, funding_id: h(4) },
    ] {
        exact(Object::SourceBootstrapV1 { actor: bond(1), action, signature: sig() }, 1);
    }
    let declaration = PalwReaderRouterDeclarationV2 { version: 2, class_id: h(1), artifact_root: h(2), bindings: vec![] };
    exact(Object::ReaderRouterDeclaredV2 { declaration: Box::new(declaration), signature: sig() }, 1);
    let refutation = PalwRoutedStepRefutationV2 { version: 2, step: skeleton_refutation() };
    let receipt = PalwRoutedMaterialReceiptV2 { stream: h(5), sequence: 6, previous: h(7), challenge_deadline_daa: 8 };
    for receipt in [None, Some(receipt)] {
        let answer = PalwRoutedMaterialAnswerV2 {
            version: 2,
            claim: h(1),
            provider: bond(2),
            target: PalwRoutedMaterialTargetV2::Monetary { root: h(3), consent: h(4) },
            refutation: refutation.clone(),
            receipt,
            signature: sig(),
        };
        exact(Object::RoutedMaterialAnsweredV2 { answer: Box::new(answer) }, 1);
    }
    let accusation = PalwRoutingCourtAccusationV2 {
        version: 2,
        claim: h(1),
        execution_root: h(2),
        trace_root: h(3),
        executor_bond: bond(4),
        accuser_bond: bond(5),
        leaf_index: 0,
        refutation,
        artifact_openings: vec![],
        signature: sig(),
    };
    exact(Object::RoutedStepAccusedV2 { accusation: Box::new(accusation) }, 1);
}
