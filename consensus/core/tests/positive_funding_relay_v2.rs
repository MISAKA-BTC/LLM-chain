//! Fixed body and structural pair DATA. These tests do not claim canonical R
//! acceptance, metadata burn, custody, a future output or payment entitlement.
use kaspa_consensus_core::{
    Hash64,
    palw_kernel_route_v1::{PalwKernelRouteStateV1 as Route, palw_kernel_route_policy_v1},
    palw_native_resource_v1::{NativeSnapshotResourceLimitsV1, arm_native_logical_limits_v1},
    palw_positive_funding_relay_v2::*,
    palw_positive_relay_signature_v2::FundingRelaySignatureTemplateV2,
    palw_positive_rows_v2::restore::validate_positive_aux_restore_v2,
    tx::TransactionOutpoint,
};
use libcrux_ml_dsa::ml_dsa_87::portable as mldsa;
use misaka_palw_positive_contract::{
    ContractError,
    assignment::{AssignmentId, funding_relay::*, funding_relay_policy::*, funding_relay_rows::*},
    identity::*,
    native::KERNEL_AUX_TABLE,
    rows::*,
};
fn d(n: u8) -> Digest {
    Digest([n; 64])
}
fn fixture() -> (FundingRelayRegistrationBodyV2, [u8; PUBKEY_BYTES]) {
    let keys = mldsa::generate_key_pair([51; 32]);
    let key = *keys.verification_key.as_ref();
    let point = NativeOutpoint { transaction: NativeHash64([52; 64]), index: 1 };
    let mut terms = FundingRelayTermsV2 {
        version: 2,
        revision: 1,
        contract_network: d(1),
        contract_ruleset: d(2),
        assignment: AssignmentId(d(3)),
        contract_anchor: NativeHash64([4; 64]),
        relay_ruleset: d(5),
        relay_policy: d(6),
        payer_bond: NativeOutpoint { transaction: NativeHash64([7; 64]), index: 0 },
        payer: principal(&key),
        refund_payload: Digest(kaspa_hashes::blake2b_512_address_payload(&key).as_bytes()),
        funding_purpose: RelayFundingPurposeV2::PosterA,
        target: RelayTargetV2::InitialAssignment { bundle: d(9), poster_nonce: 0 },
        funding_outpoint: point,
        expected_amount: 1000,
        template: RelayTemplateV2::NativeOp12NoCaseNoReceiptsV1,
        register_before_daa: 100,
        funding_admission_before_daa: 200,
        custody_until_daa: 500,
        metadata_fee_schedule: d(10),
        physical_custody_profile: d(11),
        max_metadata_fee: 1_000_000_000,
    };
    let (fees, physical, policy) = metadata_preimages();
    terms.relay_policy = policy.id();
    terms.metadata_fee_schedule = fees.id();
    terms.physical_custody_profile = physical.id();
    let template = FundingRelaySignatureTemplateV2::new(
        terms.assignment,
        TransactionOutpoint::new(Hash64::from_bytes(point.transaction.0), point.index),
        terms.expected_amount,
        key,
    )
    .unwrap();
    let purpose = mldsa::sign(&keys.signing_key, &terms.id().0, FUNDING_RELAY_REGISTER_CONTEXT_V2, [53; 32]).unwrap();
    let relay = template.sign(&keys.signing_key, [54; 32]).unwrap();
    (
        FundingRelayRegistrationBodyV2 {
            version: 2,
            revision: 1,
            operation: 14,
            terms,
            purpose_signature: *purpose.as_ref(),
            relay_signature: relay,
        },
        key,
    )
}
#[test]
fn exact_body_and_real_typed_owner_enforce_both_frame_and_construction_limits() {
    let (body, key) = fixture();
    let raw = borsh::to_vec(&body).unwrap();
    let mut carrier = vec![1, 0, 176];
    carrier.extend_from_slice(&raw);
    assert!(funding_relay_carrier_matches_v2(&body, &carrier));
    assert!(!funding_relay_carrier_matches_v2(&body, &carrier[1..]));
    carrier.push(0);
    assert!(!funding_relay_carrier_matches_v2(&body, &carrier));
    carrier.pop();
    carrier[raw.len()] ^= 1;
    assert!(!funding_relay_carrier_matches_v2(&body, &carrier));
    let q = quote_funding_relay_body_v2(&raw, raw.len() as u64).unwrap();
    assert_eq!(q.encoded_bytes, raw.len() as u64);
    assert_eq!(q.signatures, 2);
    assert!(q.scan_steps > 0);
    assert_eq!(q.decoded_inline_bytes, std::mem::size_of::<FundingRelayRegistrationBodyV2>() as u64);
    assert!(quote_funding_relay_body_v2(&raw, (raw.len() - 1) as u64).is_err());
    arm_native_logical_limits_v1(Some(NativeSnapshotResourceLimitsV1 { memory_bytes: 1 << 20, database_bytes: 1 << 20 }));
    assert!(ReservedFundingRelayBodyV2::decode(&raw, raw.len() as u64, q.logical_decode_requests - 1).is_err());
    let owned = ReservedFundingRelayBodyV2::decode(&raw, raw.len() as u64, q.logical_decode_requests).unwrap();
    assert_eq!(owned.body(), &body);
    assert_eq!(owned.quote(), q);
    drop(owned);

    verify_funding_relay_package_signatures_v2(&body, &key, 32_000).unwrap();
    assert!(verify_funding_relay_package_signatures_v2(&body, &key, 1).is_err());
    let mut wrong = body.clone();
    wrong.purpose_signature[0] ^= 1;
    assert!(verify_funding_relay_package_signatures_v2(&wrong, &key, 32_000).is_err());
    let mut wrong = body;
    wrong.relay_signature[0] ^= 1;
    assert!(verify_funding_relay_package_signatures_v2(&wrong, &key, 32_000).is_err());
}
#[test]
fn fixed_body_scan_rejects_every_cut_trailing_unknown_variant_and_wrong_operation() {
    let (body, _) = fixture();
    let raw = borsh::to_vec(&body).unwrap();
    for end in 0..raw.len() {
        assert!(quote_funding_relay_body_v2(&raw[..end], 20_000).is_err());
    }
    let mut changed = raw.clone();
    changed.push(0);
    assert!(quote_funding_relay_body_v2(&changed, 20_000).is_err());
    for offset in [0, 2, 4, 590] {
        let mut changed = raw.clone();
        changed[offset] = 255;
        assert!(quote_funding_relay_body_v2(&changed, 20_000).is_err());
    }
}
#[test]
fn structural_restore_requires_complete_same_material_and_one_purpose_per_outpoint() {
    use misaka_palw_positive_contract::native::NativeRowKey;
    let (body, key) = fixture();
    let origin = AcceptedOrigin {
        accepting_block: NativeHash64([55; 64]),
        carrier_block: NativeHash64([56; 64]),
        carrier_transaction: NativeHash64([57; 64]),
        accepted_tx_ordinal: 0,
        event_ordinal: 0,
        accepted_daa: 50,
        accepted_blue_score: 50,
    };
    let material = AcceptedMaterial { origin, digest: body.material_id() };
    let (fees, physical, policy) = metadata_preimages();
    let usage = FundingRelayUsageV2 {
        frame_bytes: 10_346,
        decoded_bytes: 16_000,
        heap_bytes: 32_000,
        retained_bytes: 32_000,
        database_bytes: 32_000,
        batch_bytes: 32_000,
        replay_reads: 10,
        replay_work: 100,
        signatures: 2,
    };
    let quote = fees.quote(&policy, &physical, &body.terms, usage, origin.accepted_daa).unwrap();
    let auth = FundingRelayAuthorizationRowV2 {
        terms: body.terms,
        payer_key: key,
        purpose_signature: body.purpose_signature,
        origin,
        material,
        metadata_quote: AcceptedMaterial { origin, digest: quote.id() },
        metadata_charge: AcceptedMaterial { origin, digest: d(59) },
        policy,
        fees,
        physical,
        quote,
    };
    let custody = FundingRelayCustodyRowV2 {
        funding_outpoint: body.terms.funding_outpoint,
        purpose: body.terms.funding_purpose,
        terms: body.terms.id(),
        relay_signature: body.relay_signature,
        material,
        reservation: auth.pending_reservation_material(500),
        retention_until_daa: 500,
        binding: None,
    };
    let encode = |body: NativeRowBody| {
        let row = NativeRowValue::new(body).unwrap();
        ((KERNEL_AUX_TABLE, row.body.key().encode()), row.encode().unwrap())
    };
    let mut rows = std::collections::BTreeMap::new();
    let (k, v) = encode(NativeRowBody::FundingRelayAuthorization(auth.clone()));
    rows.insert(k, v);
    assert!(validate_positive_aux_restore_v2(&rows).is_err());
    let (k, v) = encode(NativeRowBody::FundingRelayCustody(custody.clone()));
    rows.insert(k.clone(), v);
    let report = validate_positive_aux_restore_v2(&rows).unwrap();
    assert_eq!(report.rows, 2);
    assert_eq!(report.signature_checks, 2);
    assert_eq!(report.cases, 0);
    let mut changed = custody.clone();
    changed.relay_signature[0] ^= 1;
    rows.insert(k.clone(), encode(NativeRowBody::FundingRelayCustody(changed)).1);
    assert!(validate_positive_aux_restore_v2(&rows).is_err());
    let bound_origin = AcceptedOrigin {
        accepting_block: NativeHash64([60; 64]),
        carrier_transaction: body.terms.funding_outpoint.transaction,
        accepted_daa: 150,
        accepted_blue_score: 150,
        ..origin
    };
    let mut orphan = custody.clone();
    orphan.binding = Some(FundingRelayBindingV2 {
        origin: bound_origin,
        original_funding: body.terms.funding_outpoint,
        predecessor: None,
        original_contract: d(9),
        reservation: AcceptedMaterial { origin: bound_origin, digest: d(60) },
    });
    orphan.check_pair(&auth).unwrap();
    rows.insert(k.clone(), encode(NativeRowBody::FundingRelayCustody(orphan)).1);
    assert!(matches!(
        validate_positive_aux_restore_v2(&rows),
        Err(kaspa_consensus_core::palw_positive_rows_v2::PositiveRowErrorV2::MissingRequiredRow)
    ));

    rows.insert(k, encode(NativeRowBody::FundingRelayCustody(custody)).1);
    let mut other = auth;
    other.terms.funding_purpose = RelayFundingPurposeV2::CaseC;
    other.terms.target =
        RelayTargetV2::InitialCase { result: ResultId(d(61)), funding_scope: FundingScopeId(d(62)), consent: FundingConsentId(d(63)) };
    other.quote =
        other.fees.quote(&other.policy, &other.physical, &other.terms, other.quote.usage, other.origin.accepted_daa).unwrap();
    other.metadata_quote.digest = other.quote.id();
    let (k, v) = encode(NativeRowBody::FundingRelayAuthorization(other));
    rows.insert(k, v);
    assert!(validate_positive_aux_restore_v2(&rows).is_err());
    assert!(rows.keys().all(|(_, k)| matches!(k.get(4), Some(19 | 20))));
    assert_eq!(
        NativeRowKey::FundingRelayAuthorization { funding: body.terms.funding_outpoint, purpose: body.terms.funding_purpose }
            .encode()
            .len(),
        74
    );
}

fn relay_route(body: &FundingRelayRegistrationBodyV2, payer: [u8; PUBKEY_BYTES]) -> (Route, AcceptedOrigin) {
    let origin = AcceptedOrigin {
        accepting_block: NativeHash64([55; 64]),
        carrier_block: NativeHash64([56; 64]),
        carrier_transaction: NativeHash64([57; 64]),
        accepted_tx_ordinal: 0,
        event_ordinal: 0,
        accepted_daa: 50,
        accepted_blue_score: 50,
    };

    let (fees, physical, policy) = metadata_preimages();
    let fee = fees.registration_quote(&policy, &physical, &body.terms, origin.accepted_daa).unwrap().fee;
    let (auth, custody) = FundingRelayAuthorizationRowV2::registration_rows(
        body,
        payer,
        origin,
        policy,
        fees,
        physical,
        FundingRelayCarrierFeesV2::new(fee, 0, fee, 0).unwrap(),
    )
    .unwrap();
    // Recreate every dependent digest, reservation and metadata charge.
    custody.check_pair(&auth).unwrap();
    let mut route =
        Route::new(palw_kernel_route_policy_v1(Hash64::from_u64_word(61), Hash64::from_u64_word(62)), None, Default::default());
    for value in [NativeRowBody::FundingRelayAuthorization(auth), NativeRowBody::FundingRelayCustody(custody)] {
        let row = NativeRowValue::new(value).unwrap();
        route.aux.insert((KERNEL_AUX_TABLE, row.body.key().encode()), row.encode().unwrap());
    }
    (route, origin)
}

#[test]
fn served_relay_rechecks_both_signatures_even_when_all_material_links_and_roots_agree() {
    use kaspa_consensus_core::palw_positive_rows_v2::PositiveRowErrorV2;
    let (body, payer) = fixture();
    let build = |body: &FundingRelayRegistrationBodyV2| relay_route(body, payer).0;
    let serve = |route: &Route| {
        Route::from_served_rows_v1(
            &borsh::to_vec(&route.header).unwrap(),
            route.aux.iter().map(|((t, k), v)| (*t, k.clone(), v.clone())),
            &route.ledger_root(),
            &route.aux_root(),
        )
    };
    let route = build(&body);
    let recovered = serve(&route).unwrap();
    assert_eq!(recovered.aux, route.aux);
    assert_eq!(validate_positive_aux_restore_v2(&recovered.aux).unwrap().signature_checks, 2);
    for purpose in [false, true] {
        let mut changed = body.clone();
        if purpose {
            changed.purpose_signature[0] ^= 1;
        } else {
            changed.relay_signature[0] ^= 1;
        }
        let other = build(&changed);
        assert_eq!(validate_positive_aux_restore_v2(&other.aux), Err(PositiveRowErrorV2::Contract(ContractError::Signature)));
        let why = serve(&other).unwrap_err();
        assert!(why.contains("inconsistent Positive aux rows") && why.contains("Signature"), "{why}");
    }
    let keys = mldsa::generate_key_pair([51; 32]);
    for replace_refund in [false, true] {
        let mut changed = body.clone();
        if replace_refund {
            changed.terms.refund_payload = d(86);
        } else {
            changed.terms.expected_amount += 1;
        }
        // A valid purpose over new terms cannot repurpose the original
        // pre-signed input or redirect its refund to another payload.
        changed.purpose_signature =
            *mldsa::sign(&keys.signing_key, &changed.terms.id().0, FUNDING_RELAY_REGISTER_CONTEXT_V2, [87; 32]).unwrap().as_ref();
        let other = build(&changed);
        let error = if replace_refund { ContractError::Identity } else { ContractError::Signature };
        assert_eq!(validate_positive_aux_restore_v2(&other.aux), Err(PositiveRowErrorV2::Contract(error)));
        assert!(serve(&other).unwrap_err().contains("inconsistent Positive aux rows"));
    }
    // A failed page cannot poison a retry with the original selected pair.
    assert_eq!(serve(&route).unwrap().aux, recovered.aux);
}

#[test]
fn relay_delta_restores_the_same_pair_and_never_installs_an_orphan_or_resigned_image() {
    use kaspa_consensus_core::palw_state_v2::{
        PalwBlockContextV2, PalwChainStateV2, PalwDeltaEntryV2 as Entry, PalwStateCarriageV2 as Carriage, PalwStateDeltaV2 as Delta,
        PalwStateParamsV2, apply_delta_v2, revert_delta_v2,
    };
    let (mut body, payer) = fixture();
    let (mut route, origin) = relay_route(&body, payer);
    let point = PalwBlockContextV2 {
        block: Hash64::from_bytes(origin.accepting_block.0),
        daa_score: origin.accepted_daa,
        blue_score: origin.accepted_blue_score,
        subsidy: 0,
    };
    let delta = |route: &Route| {
        let mut entries: Vec<_> = route
            .aux
            .iter()
            .map(|((t, k), v)| Entry::KernelRouteRow { table: *t, key: k.clone(), old: None, new: Some(v.clone()) })
            .collect();
        assert_eq!(entries.len(), 2);
        entries.push(Entry::LastPoint { old: None, new: Some(point) });
        Delta { point, entries }
    };
    let accepted = delta(&route);
    let selected = route.aux_root();
    route.aux.clear();
    let params = PalwStateParamsV2::new(500, 1, 1, 1, 1, 1, Hash64::from_u64_word(5), 2, 1000, 1, 1, 1).unwrap();
    let mut base = Carriage::from_state(&PalwChainStateV2::genesis());
    base.kernel_route = Some(route);
    let parent = base.into_state(&params, None).unwrap();
    let child = apply_delta_v2(&parent, &accepted, &params).unwrap();
    assert_eq!(child.kernel_route_state_v1().unwrap().aux_root(), selected);
    let restarted = Carriage::from_state(&child).into_state(&params, Some(child.state_root())).unwrap();
    let undone = revert_delta_v2(&restarted, &accepted, &params).unwrap();
    assert_eq!(undone.state_root(), parent.state_root());
    assert_eq!(apply_delta_v2(&undone, &accepted, &params).unwrap().state_root(), child.state_root());
    for index in 0..2 {
        let mut truncated = accepted.clone();
        truncated.entries.remove(index);
        assert!(apply_delta_v2(&parent, &truncated, &params).is_err());
        assert!(revert_delta_v2(&child, &truncated, &params).is_err());
    }
    let mut reordered = accepted.clone();
    reordered.entries.swap(0, 1);
    assert!(apply_delta_v2(&parent, &reordered, &params).is_err());
    let mut displaced = accepted.clone();
    displaced.point.blue_score += 1;
    assert!(apply_delta_v2(&parent, &displaced, &params).is_err());
    body.relay_signature[0] ^= 1;
    let (other, _) = relay_route(&body, payer);
    assert!(apply_delta_v2(&parent, &delta(&other), &params).is_err());
    assert_eq!(restarted.state_root(), child.state_root());
}

fn metadata_preimages() -> (FundingRelayFeeScheduleV2, FundingRelayPhysicalProfileV2, FundingRelayPolicyV2) {
    let fees = FundingRelayFeeScheduleV2 {
        version: 2,
        revision: 1,
        admission: 1,
        per_signature: 1,
        per_frame_byte: 1,
        per_retained_byte_daa: 1,
        per_database_byte: 1,
        per_replay_read: 1,
        per_replay_work: 1,
        retirement: 1,
    };
    let physical = FundingRelayPhysicalProfileV2 {
        version: 2,
        revision: 1,
        max_frame_bytes: 64_000,
        max_decoded_bytes: 64_000,
        max_heap_bytes: 128_000,
        max_retained_bytes: 64_000,
        max_database_bytes: 128_000,
        max_batch_bytes: 256_000,
        max_replay_reads: 100,
        max_replay_work: 1_000_000,
        max_signatures: 2,
    };
    let policy = FundingRelayPolicyV2 {
        version: 2,
        revision: 1,
        max_pending_global: 100,
        max_pending_per_poster: 10,
        max_pending_per_prover: 10,
        max_account_candidates: 3,
        max_account_continuations: 5,
        max_stored_rows: 1000,
        max_declared_amount: 1_000_000,
        register_window_daa: 100,
        funding_window_daa: 300,
        custody_window_daa: 1000,
        rollback_margin_daa: 10,
        metadata_fee_schedule: fees.id(),
        physical_custody_profile: physical.id(),
    };
    (fees, physical, policy)
}

#[test]
fn native_fixed_row_scanner_matches_all_targets_and_optional_bound_package() {
    use kaspa_consensus_core::palw_native_resource_v1::{NativeHeapV1, retain_native_value_decode_v1};
    arm_native_logical_limits_v1(Some(NativeSnapshotResourceLimitsV1 { memory_bytes: 1 << 20, database_bytes: 1 << 20 }));
    let keys = mldsa::generate_key_pair([51; 32]);
    let (base, key) = fixture();
    for variant in 0..4 {
        let mut body = base.clone();
        body.terms.target = match variant {
            0 => body.terms.target,
            1 => {
                body.terms.funding_purpose = RelayFundingPurposeV2::CaseC;
                RelayTargetV2::InitialCase {
                    result: ResultId(d(61)),
                    funding_scope: FundingScopeId(d(62)),
                    consent: FundingConsentId(d(63)),
                }
            }
            2 => {
                body.terms.funding_purpose = RelayFundingPurposeV2::ProverJoin;
                RelayTargetV2::InitialProver { prover: body.terms.payer_bond, join: d(64) }
            }
            _ => RelayTargetV2::Continuation {
                original_funding: NativeOutpoint { transaction: NativeHash64([65; 64]), index: 0 },
                predecessor: NativeOutpoint { transaction: NativeHash64([66; 64]), index: 0 },
                parent_spend: body.terms.funding_outpoint.transaction,
                original_contract: d(67),
            },
        };
        body.purpose_signature =
            *mldsa::sign(&keys.signing_key, &body.terms.id().0, FUNDING_RELAY_REGISTER_CONTEXT_V2, [68; 32]).unwrap().as_ref();
        let raw = borsh::to_vec(&body).unwrap();
        assert_eq!(quote_funding_relay_body_v2(&raw, 20_000).unwrap().encoded_bytes, raw.len() as u64);
        let origin = AcceptedOrigin {
            accepting_block: NativeHash64([69; 64]),
            carrier_block: NativeHash64([70; 64]),
            carrier_transaction: NativeHash64([71; 64]),
            accepted_tx_ordinal: 0,
            event_ordinal: 0,
            accepted_daa: 50,
            accepted_blue_score: 50,
        };
        let material = AcceptedMaterial { origin, digest: body.material_id() };
        let (fees, physical, policy) = metadata_preimages();
        let usage = FundingRelayUsageV2 {
            frame_bytes: 10_346,
            decoded_bytes: 16_000,
            heap_bytes: 32_000,
            retained_bytes: 32_000,
            database_bytes: 32_000,
            batch_bytes: 32_000,
            replay_reads: 10,
            replay_work: 100,
            signatures: 2,
        };
        let quote = fees.quote(&policy, &physical, &body.terms, usage, origin.accepted_daa).unwrap();
        let auth = FundingRelayAuthorizationRowV2 {
            terms: body.terms,
            payer_key: key,
            purpose_signature: body.purpose_signature,
            origin,
            material,
            metadata_quote: AcceptedMaterial { origin, digest: quote.id() },
            metadata_charge: AcceptedMaterial { origin, digest: d(72) },
            policy,
            fees,
            physical,
            quote,
        };
        let bound_origin = AcceptedOrigin {
            carrier_transaction: body.terms.funding_outpoint.transaction,
            accepting_block: NativeHash64([73; 64]),
            accepted_daa: 150,
            accepted_blue_score: 150,
            ..origin
        };
        let (original_funding, predecessor, original_contract) = match body.terms.target {
            RelayTargetV2::Continuation { original_funding, predecessor, original_contract, .. } => {
                (original_funding, Some(predecessor), original_contract)
            }
            RelayTargetV2::InitialAssignment { bundle, .. } => (body.terms.funding_outpoint, None, bundle),
            RelayTargetV2::InitialCase { consent, .. } => (body.terms.funding_outpoint, None, consent.0),
            RelayTargetV2::InitialProver { join, .. } => (body.terms.funding_outpoint, None, join),
        };
        let custody = FundingRelayCustodyRowV2 {
            funding_outpoint: body.terms.funding_outpoint,
            purpose: body.terms.funding_purpose,
            terms: body.terms.id(),
            relay_signature: body.relay_signature,
            material,
            reservation: auth.pending_reservation_material(500),
            retention_until_daa: 500,
            binding: Some(FundingRelayBindingV2 {
                origin: bound_origin,
                original_funding,
                predecessor,
                original_contract,
                reservation: AcceptedMaterial { origin: bound_origin, digest: d(76) },
            }),
        };
        custody.check_pair(&auth).unwrap();
        {
            use kaspa_consensus_core::palw_positive_assignment_funds_v2::check_predecessor_package_v2;
            let spend = NativeHash64([81; 64]);
            let next = FundingRelayTermsV2 {
                funding_outpoint: NativeOutpoint { transaction: spend, index: 1 },
                expected_amount: auth.terms.expected_amount - 1,
                target: RelayTargetV2::Continuation {
                    original_funding,
                    predecessor: auth.terms.funding_outpoint,
                    parent_spend: spend,
                    original_contract,
                },
                ..auth.terms
            };
            let check = |t: &FundingRelayTermsV2, row: &FundingRelayCustodyRowV2, at, amount| {
                check_predecessor_package_v2(t, &auth, row, &key, at, amount)
            };
            let amount = auth.terms.expected_amount;
            check(&next, &custody, bound_origin, amount).unwrap();
            let mut foreign = custody.clone();
            foreign.binding.as_mut().unwrap().original_contract = d(74);
            let mut substituted = next;
            if let RelayTargetV2::Continuation { original_contract, .. } = &mut substituted.target {
                *original_contract = d(74);
            }
            // Even two locally agreeing rows cannot relabel the signed F.
            assert!(check(&substituted, &foreign, bound_origin, amount).is_err());
            let pending = FundingRelayCustodyRowV2 { binding: None, ..custody.clone() };
            assert!(check(&next, &pending, bound_origin, amount).is_err());
            assert!(
                check(&next, &custody, AcceptedOrigin { accepting_block: NativeHash64([82; 64]), ..bound_origin }, amount).is_err()
            );
            assert!(check(&next, &custody, bound_origin, amount + 1).is_err());
            for wrong in [
                FundingRelayTermsV2 { expected_amount: amount, ..next },
                FundingRelayTermsV2 { refund_payload: d(83), ..next },
                FundingRelayTermsV2 { contract_anchor: NativeHash64([84; 64]), ..next },
                FundingRelayTermsV2 { assignment: AssignmentId(d(85)), ..next },
            ] {
                assert!(check(&wrong, &custody, bound_origin, amount).is_err());
            }
        }
        if matches!(variant, 1 | 3) {
            let authorization = NativeRowValue::new(NativeRowBody::FundingRelayAuthorization(auth.clone())).unwrap();
            let bound = NativeRowValue::new(NativeRowBody::FundingRelayCustody(custody.clone())).unwrap();
            let actual = [
                authorization.body.key().encode().len(),
                authorization.encode().unwrap().len(),
                bound.body.key().encode().len(),
                bound.encode().unwrap().len(),
                2 * FUNDING_RELAY_MATERIAL_KEY_BYTES_V2,
                raw.len() + 3,
                FUNDING_RELAY_CHARGE_BYTES_V2,
            ]
            .into_iter()
            .sum::<usize>() as u64;
            let initial = case_relay_bound_retained_bytes_v2(0).unwrap();
            let quoted = if variant == 1 { initial } else { case_relay_bound_retained_bytes_v2(1).unwrap() - initial };
            assert_eq!(actual, quoted);
        }

        for body in [NativeRowBody::FundingRelayAuthorization(auth), NativeRowBody::FundingRelayCustody(custody)] {
            let row = NativeRowValue::new(body).unwrap();
            let raw = row.encode().unwrap();
            let key = row.body.key().encode();
            assert_eq!(row.native_heap_v1("fixed relay row").bytes(), Some(0));
            let retained = retain_native_value_decode_v1(&raw, || {
                NativeRowValue::decode(&key, &raw)
                    .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "fixed R row codec"))
            })
            .unwrap();
            assert_eq!(&*retained, &row);
        }
    }
}

#[test]
fn case_relay_requires_original_open_and_registration_replay_budget() {
    let (body, _) = fixture();
    let mut terms = body.terms;
    terms.funding_purpose = RelayFundingPurposeV2::CaseC;
    terms.target =
        RelayTargetV2::InitialCase { result: ResultId(d(20)), funding_scope: FundingScopeId(d(21)), consent: FundingConsentId(d(22)) };
    let payload_bytes = 16_000;
    let open = CaseRelayOpenReplayQuoteV2::for_payload(payload_bytes).unwrap();
    let storage = FundingRelayStorageExtentV2::for_terms(&terms).unwrap();
    let payload = storage.body_bytes + 3;
    let aux = storage.retained_bytes - payload - FUNDING_RELAY_CHARGE_BYTES_V2 as u64;
    let (_, mut physical, _) = metadata_preimages();
    physical.max_heap_bytes =
        pending_funding_relay_archive_workspace_v2() + CaseRelayOpenReplayQuoteV2::scratch_bytes() + open.record_bytes;
    physical.max_replay_reads = 21;
    physical.max_replay_work = open.work + storage.retained_bytes + 2 * payload + 6 * aux + 1;
    assert_eq!(check_case_relay_minimum_replay_v2(&terms, &physical, payload_bytes), Ok(()));
    for short in [
        FundingRelayPhysicalProfileV2 { max_heap_bytes: physical.max_heap_bytes - 1, ..physical },
        FundingRelayPhysicalProfileV2 { max_replay_reads: physical.max_replay_reads - 1, ..physical },
        FundingRelayPhysicalProfileV2 { max_replay_work: physical.max_replay_work - 1, ..physical },
    ] {
        assert_eq!(check_case_relay_minimum_replay_v2(&terms, &short, payload_bytes), Err(ContractError::Budget));
    }
    assert_eq!(check_case_relay_minimum_replay_v2(&terms, &physical, 0), Err(ContractError::Budget));
    let prior = terms.funding_outpoint;
    let spend = NativeHash64([86; 64]);
    terms.funding_outpoint = NativeOutpoint { transaction: spend, index: 1 };
    terms.target =
        RelayTargetV2::Continuation { original_funding: prior, predecessor: prior, parent_spend: spend, original_contract: d(87) };
    physical.max_replay_work = u64::MAX;
    let case_heap = pending_funding_relay_payer_scratch_v2(&terms);
    for (purpose, minimum) in [(RelayFundingPurposeV2::CaseC, 25), (RelayFundingPurposeV2::PosterA, 24)] {
        terms.funding_purpose = purpose;
        for reads in 21..=minimum {
            physical.max_replay_reads = reads;
            assert_eq!(check_case_relay_minimum_replay_v2(&terms, &physical, payload_bytes).is_ok(), reads == minimum);
        }
    }
    assert_eq!(
        case_heap - pending_funding_relay_payer_scratch_v2(&terms),
        (MAX_NATIVE_ROW_BYTES + MAX_NATIVE_KEY_BYTES + size_of::<NativeRowValue>()) as u64
    );
}

#[test]
fn bound_case_relay_requires_the_canonical_assignment_use() {
    use kaspa_consensus_core::palw_positive_rows_v2::PositiveRowErrorV2;

    let (mut body, key) = fixture();
    let keys = mldsa::generate_key_pair([51; 32]);
    body.terms.funding_purpose = RelayFundingPurposeV2::CaseC;
    let consent = FundingConsentId(d(63));
    body.terms.target = RelayTargetV2::InitialCase { result: ResultId(d(61)), funding_scope: FundingScopeId(d(62)), consent };
    body.purpose_signature =
        *mldsa::sign(&keys.signing_key, &body.terms.id().0, FUNDING_RELAY_REGISTER_CONTEXT_V2, [68; 32]).unwrap().as_ref();
    let origin = AcceptedOrigin {
        accepting_block: NativeHash64([69; 64]),
        carrier_block: NativeHash64([70; 64]),
        carrier_transaction: NativeHash64([71; 64]),
        accepted_tx_ordinal: 1,
        event_ordinal: 0,
        accepted_daa: 50,
        accepted_blue_score: 50,
    };
    let (fees, physical, policy) = metadata_preimages();
    let fee = fees.registration_quote(&policy, &physical, &body.terms, origin.accepted_daa).unwrap().fee;
    let (auth, mut custody) = FundingRelayAuthorizationRowV2::registration_rows(
        &body,
        key,
        origin,
        policy,
        fees,
        physical,
        FundingRelayCarrierFeesV2::new(fee, 0, fee, 0).unwrap(),
    )
    .unwrap();
    let encode = |body| {
        let row = NativeRowValue::new(body).unwrap();
        ((KERNEL_AUX_TABLE, row.body.key().encode()), row.encode().unwrap())
    };
    let mut rows = std::collections::BTreeMap::from([
        encode(NativeRowBody::FundingRelayAuthorization(auth.clone())),
        encode(NativeRowBody::FundingRelayCustody(custody.clone())),
    ]);
    assert_eq!(validate_positive_aux_restore_v2(&rows).unwrap().rows, 2);

    let bound_origin = AcceptedOrigin {
        carrier_transaction: body.terms.funding_outpoint.transaction,
        accepting_block: NativeHash64([73; 64]),
        accepted_daa: 150,
        accepted_blue_score: 150,
        ..origin
    };
    custody.binding = Some(FundingRelayBindingV2 {
        origin: bound_origin,
        original_funding: body.terms.funding_outpoint,
        predecessor: None,
        original_contract: consent.0,
        reservation: AcceptedMaterial { origin: bound_origin, digest: d(76) },
    });
    custody.check_pair(&auth).unwrap();
    let (key, value) = encode(NativeRowBody::FundingRelayCustody(custody));
    rows.insert(key, value);
    assert!(matches!(validate_positive_aux_restore_v2(&rows), Err(PositiveRowErrorV2::MissingRequiredRow)));
}
