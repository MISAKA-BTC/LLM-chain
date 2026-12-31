//! Test setup for storage owners downstream of native EXEC and Gate C.
use super::*;
use crate::palw_gc2::{
    attestation::{GATE_C_REPLAY_SIGNATURE_DOMAIN, GateCAssignment, PositiveVote, Reservation},
    certificate::{CertificateEnvelope, encode},
    draw::{DrawPolicy, ReservedSeat, SeedMaterial, SharedPanelCandidate, VerifiedGateCRelease, derive_draw, population_root},
};
use crate::palw_state_v2::{
    PalwBondStateV2, PalwBondStatusV2, PalwDeltaEntryV2, PalwStateDeltaV2, PalwTransitionExtrasV1, bmr1, gc2_certification,
    palw_court_capacity_fold_v1::public_material_key,
};
use libcrux_ml_dsa::ml_dsa_87;

pub(in crate::palw_state_v2) fn install_original(
    route: &mut PalwKernelRouteStateV1,
    manifest: &crate::palw_gc2::profile::IsolatedGc2Manifest,
    anchor: Hash64,
    slot: u64,
    reservation: Hash64,
    original_block: Hash64,
    open: u64,
    order: Hash64,
) -> Hash64 {
    let h = Hash64::from_u64_word;
    let (context, terms, _) = registration(manifest.contract_id().unwrap(), open);
    let registration = Hash64::from_bytes(crate::palw_tb1::exec_registration::registration_key(&context));
    let claim = crate::palw_state_v2::gc2_original_receipt::tests::install_scoped_source_with_contract(
        route,
        manifest,
        anchor,
        slot,
        reservation,
        original_block,
        registration,
        open,
        true,
        (h(8), order),
        terms.original_contract,
    );
    let stock_owner = [
        crate::palw_state_v2::palw_court_capacity_fold_v1::WINNER_STOCK_SLOT.as_slice(),
        &2200u64.to_be_bytes(),
        reservation.as_byte_slice(),
    ]
    .concat();
    route.aux.insert((TABLE, stock_owner), borsh::to_vec(&Some(claim)).unwrap());
    claim
}

fn registration(
    profile: Hash64,
    open: u64,
) -> (Vec<u8>, crate::palw_gc2::registration::RegistrationTerms, ml_dsa_87::MLDSA87Signature) {
    use crate::palw_gc2::registration::{self as gc2, RegistrationTerms};
    use crate::palw_model_market_v1::moe2::{Moe2PriceLimits, Moe2QuantityLimits, Moe2WorkerPlan, settlement::Moe2PreDrawQuote};
    use crate::palw_tb1::{
        exec_registration as exec,
        winner_capacity::{LocalEvidencePolicy, SplitFilingPolicy},
        winner_clock::Policy,
    };
    let h = Hash64::from_u64_word;
    let owner = ml_dsa_87::generate_key_pair([71; 32]);
    let mut base = exec::HEX64_POST_FINAL_DOMAIN.to_vec();
    for id in [h(21), h(11), h(22), h(17), h(18), h(23), h(24), h(25), h(10), h(10), h(26), h(27), h(28), h(29), h(30)] {
        base.extend_from_slice(id.as_byte_slice());
    }
    base.extend_from_slice(owner.verification_key.as_slice());
    base.extend_from_slice(&[31; 32]);
    let mut target = [0; 33];
    target[0] = 1;
    base.extend(target);
    for n in [2u32, 259, 260, 2] {
        base.extend(n.to_be_bytes());
    }
    for n in [64u64, open, open + 100] {
        base.extend(n.to_be_bytes());
    }
    let clock = Policy {
        from_daa: open,
        notice: 64,
        hard: 100,
        material: 110,
        liability: 130,
        data: 1,
        reexecution: 1,
        filing: 1,
        adjudication: 1,
        inclusion: 1,
        daa_per_service_unit: 1,
        replay_units_per_daa: 1,
        network_stock_bytes: 8_000_000,
        evidence_bytes: 512,
        source_body_bytes: 64,
        max_position_tiles: 1,
    };
    assert!(clock.valid());
    base.extend(borsh::to_vec(&clock).unwrap());
    base.extend(exec::LOCAL_EVIDENCE_TAG);
    base.extend(
        borsh::to_vec(&LocalEvidencePolicy {
            from_daa: open,
            concurrent_cases: 2,
            openings_per_case: 859,
            parameter_pieces_per_case: 16,
            parallel_openings: 4,
        })
        .unwrap(),
    );
    base.extend(exec::SPLIT_FILING_TAG);
    base.extend(
        borsh::to_vec(&SplitFilingPolicy {
            from_daa: open,
            cases_per_claim: 2,
            witness_bytes: 200_000,
            chunk_bytes: 16_384,
            min_fee_per_part: 1,
        })
        .unwrap(),
    );
    base.extend(
        borsh::to_vec(&exec::PostFinalTerms {
            last_final_daa: open + 20,
            notice_width_daa: 10,
            miner_liability_sompi: 50,
            panel_liability_sompi: 40,
        })
        .unwrap(),
    );
    let quote = Moe2PreDrawQuote {
        funding_bond: PalwBondKeyV2(TransactionOutpoint::new(h(33), 0)),
        model: h(10),
        artifact_root: h(10),
        policy: h(28),
        quote_anchor: h(34),
        valid_from: open,
        deadline: 2200,
        limits: Moe2QuantityLimits {
            max_reward: 100,
            max_purchase_sompi: 100,
            min_out: 1,
            max_purchase_units: 100,
            max_lp_sompi: 100,
            max_lp_units: 100,
        },
        plan: Moe2WorkerPlan::Moe3Atoms,
        price_limits: Moe2PriceLimits { max_output_slippage_bps: 100, max_purchase_impact_bps: 100 },
    };
    base.extend(exec::MOE2_QUOTE_DOMAIN);
    base.extend(borsh::to_vec(&quote).unwrap());
    let contract = RegistrationTerms::original_contract(profile, &base);
    let mut terms = RegistrationTerms {
        version: 2,
        protocol_profile: profile,
        original_contract: contract,
        model_descriptor: h(11),
        rule: h(12),
        decoder: h(13),
        runtime_semantics: h(14),
        input_generator: h(15),
        prompt: crate::palw_gc2::SeedTokenAlphabet::prompt_commitment(&[7, 8]).unwrap(),
        resource_envelope: h(19),
        expiry_policy: gc2::funded_expiry_commitment(profile, contract, h(19), open, open + 100),
    };
    if let Some(rule) = gc2::trace_retention_policy(profile, open) {
        terms.version = gc2::TRACE_RETENTION_VERSION;
        terms.expiry_policy = rule.expiry_commitment(terms.expiry_policy);
    }
    let context = gc2::wrap(&base, terms).unwrap();
    let reg_sig = ml_dsa_87::sign(&owner.signing_key, &exec::registration_key(&context), gc2::SIGNATURE_DOMAIN, [35; 32]).unwrap();
    exec::ExecRegistration::verify(&context, &reg_sig).unwrap();
    (context, terms, reg_sig)
}

/// Install four independent bonds, each with its own Gate-C and G14 hold. The frozen assignment, signatures, selected receipt and
/// position recovery use their production constructors. Only the source
/// fixture and the independent test TB1 opening are supplied by the caller.
pub(in crate::palw_state_v2) fn selected<T>(
    parent: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    src: &OriginalSource,
    g14: Hash64,
    point: PalwBlockContextV2,
    visit: impl FnOnce(&PalwChainStateV2, &PalwChainStateV2, &PalwStateDeltaV2, Gc2Profile, &GateCAssignment<'_>, &[Vec<u8>; 2]) -> T,
) -> T {
    let h = Hash64::from_u64_word;
    let profile = Gc2Profile::from_retained_original(
        parent.gc2_protocol_manifest().unwrap().unwrap(),
        &src.work,
        parent.gc2_public_activation().unwrap(),
    )
    .unwrap();
    let mut extras = PalwTransitionExtrasV1::default();
    extras.gc2_protocol_profile = Some(profile);
    extras.private_common_admission = true;
    let keys = [47, 48, 49, 50].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
    let epoch = params.epoch_length();
    let mut setup = TransitionBuilder::new(parent, params, false, false, false, false, &extras);
    let terms: [_; 4] = std::array::from_fn(|i| PanelEnrollmentTermsV2 {
        version: 2,
        protocol_profile: profile.id(),
        registration_id: src.work.registration_id,
        exec_slot: src.work.exec_slot,
        model: src.work.model_artifact,
        bond: PalwBondKeyV2(TransactionOutpoint::new(h(460 + i as u64), 0)),
        worker_key: keys[i].verification_key.as_slice().try_into().unwrap(),
        role_generation: 1,
        gate_c_capital: profile.manifest().certification.minimum_liability_per_position,
        g14_liability: 40,
        not_before_daa: src.open_daa,
        until_daa_exclusive: src.deadline,
        retention_until_daa: 2200,
        resource_envelope: src.work.resource_envelope,
        gate_c_positions: 1,
    });
    let operators = [h(447), h(448), h(449), h(450)];
    let payouts = [h(451), h(452), h(453), h(454)];
    let panels: [_; 4] = std::array::from_fn(|i| terms[i].registration(operators[i], epoch).unwrap());
    let scope = super::super::scope(profile.id(), src.work.registration_id, src.work.exec_slot).unwrap();
    let bookings: [_; 4] = std::array::from_fn(|i| {
        let t = &terms[i];
        setup
            .write_bond(
                t.bond,
                Some(PalwBondStateV2 {
                    pubkey: t.worker_key.to_vec(),
                    operator_id: operators[i],
                    collateral: params.min_collateral_sompi.checked_add(1_000_000).unwrap(),
                    slashed: 0,
                    status: PalwBondStatusV2::Active,
                    registered_daa: 0,
                    payout_payload: payouts[i],
                    capable_classes: [t.model].into_iter().collect(),
                }),
            )
            .unwrap();
        bmr1::panel_v2::reserve_member(&mut setup, scope, panels[i].panel_id, t, src.open_daa + 4).unwrap()
    });
    let (context, original_terms, owner_sig) = registration(profile.id(), src.open_daa);
    assert_eq!(original_terms.original_contract, src.work.original_contract);
    let (signed, _) = crate::palw_tb1::exec_registration::ExecRegistration::verify(&context, &owner_sig).unwrap();
    let reference = crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference {
        claim: src.subject.original_id,
        attempt: crate::palw_gc2::container_attempt_label(src.subject.attempt),
        close: src.work.execution_anchor,
        slot: src.work.exec_slot,
        reservation: src.reservation,
    };
    src.check_registration(&signed, reference).unwrap();
    let claim = src.subject.original_id;
    let stock = 8096 + crate::palw_gc2::registration::FAULT_STOCK_BYTES + pool_stock() as u64 + 4 * member_stock(1).unwrap();
    setup.write_kernel_row_encoded_v1(TABLE, &public_material_key(src.reservation), Some(&stock)).unwrap();
    for i in 0..4 {
        use crate::palw_gc2::panel_v2::{ENROLLMENT_DOMAIN_V2, encode_enrollment_v2};
        let t = &terms[i];
        let vk = &keys[i].verification_key;
        let message = t.consent_message(vk).unwrap();
        let sign = |nonce| ml_dsa_87::sign(&keys[i].signing_key, message.as_byte_slice(), ENROLLMENT_DOMAIN_V2, [nonce; 32]).unwrap();
        let owner = sign(90 + i as u8);
        let worker = sign(100 + i as u8);
        let packet = encode_enrollment_v2(
            t,
            &context,
            src.work.model_descriptor.as_byte_slice(),
            owner_sig.as_slice().try_into().unwrap(),
            owner.as_slice().try_into().unwrap(),
            worker.as_slice().try_into().unwrap(),
        )
        .unwrap();
        let sealed = PanelEnrollmentV2::decode(&packet).unwrap();
        assert_eq!(sealed.verify_signatures(profile, vk).unwrap().key, src.work.registration_id.as_bytes());
        let origin = PanelEnrollmentOriginV2 {
            version: 2,
            selected_parent: h(620),
            parent_inner_root: h(621),
            accepted: PalwBlockContextV2 { block: h(622), daa_score: src.open_daa + 1, blue_score: 70, subsidy: 0 },
            source_block: h(623),
            index_within_block: 1 + i as u32,
            transaction: h(630 + i as u64),
            packet_commitment: super::super::packet_hash(&packet).unwrap(),
            fee_inputs_commitment: h(640 + i as u64),
            actual_fee: 1,
            mature_daa: src.open_daa,
        };
        let mut raw = borsh::to_vec(&origin).unwrap();
        raw.extend((packet.len() as u32).to_le_bytes());
        raw.extend(packet);
        setup.write_kernel_row(TABLE, member_key(ENROLLMENT, scope, panels[i].panel_id), Some(raw)).unwrap();
        setup.write_kernel_row_encoded_v1(TABLE, &member_key(MEMBER, scope, panels[i].panel_id), Some(&bookings[i])).unwrap();
    }
    setup.write_kernel_row_encoded_v1(TABLE, &key(COUNT, scope), Some(&4u32)).unwrap();
    super::super::release::schedule(&mut setup, scope, terms[0].retention_until_daa + 1).unwrap();
    let (member_count, openings_root) = super::super::booking::visit_route(
        setup.state.kernel_route.as_ref().unwrap(),
        scope,
        profile.manifest().certification.max_population,
        |_, _, _| Ok(()),
    )
    .unwrap();
    let mut book = PoolBookingV2 {
        version: 2,
        protocol_profile: profile.id(),
        registration: src.work.registration_id,
        exec_slot: src.work.exec_slot,
        selected_parent: h(650),
        parent_inner_root: h(651),
        close: PalwBlockContextV2 { block: src.work.execution_anchor, daa_score: src.open_daa + 4, blue_score: 74, subsidy: 0 },
        member_count,
        openings_root,
        full_replays: 8,
        material_bytes: stock,
        metadata_bytes: 4 * member_stock(1).unwrap() + pool_stock() as u64,
        service: crate::palw_tb1::winner_capacity::ServiceVector { compute_mass: 1, transient_mass: 1, verification_units: 8 },
        first_hard: src.open_daa + 100,
        last_hard: src.open_daa + 100,
        retention_until: terms[0].retention_until_daa,
        reservation: src.reservation,
        resources_and_cost: Hash64::default(),
    };
    book.resources_and_cost = super::super::digest(b"MISAKA/PALW/GC2/common-panel-resources-and-cost/v2", &book).unwrap();
    setup.write_kernel_row_encoded_v1(TABLE, &key(POOL, scope), Some(&book)).unwrap();
    let seats: [_; 4] = std::array::from_fn(|i| ReservedSeat {
        reservation: Reservation {
            resource_slot: terms[i].reservation_slot(0).unwrap(),
            liability_lot: super::super::digest(
                b"MISAKA/PALW/GC2/common-panel-native-lot/v2",
                &(terms[i].bond, bookings[i].gate_c_first_lot),
            )
            .unwrap(),
        },
        liability: terms[i].gate_c_capital,
    });
    let candidates: [_; 4] = std::array::from_fn(|i| SharedPanelCandidate {
        registration: &panels[i],
        active: true,
        mature_at_epoch: 0,
        supports_replay: true,
        eligible_stake: 10_000,
        reservations: std::slice::from_ref(&seats[i]),
    });
    let seed = |i| SeedMaterial { session: h(i), material: h(i + 1) };
    let policy = DrawPolicy {
        freeze_position: src.open_daa + 5,
        exec: seed(500),
        g14_panel: seed(502),
        gate_c: seed(504),
        resources_and_cost: book.resources_and_cost,
        minimum_liability_per_seat: profile.manifest().certification.minimum_liability_per_position,
        max_population: 16,
        max_reservations_per_panel: 4,
    };
    let selection = FrozenSelection {
        subject_id: src.subject.subject_id().unwrap(),
        execution_context_id: src.work.execution_context_id().unwrap(),
        assignment_id: h(506),
        g14_approval: g14,
        miner: Participant { actor: h(507), operator: h(508) },
        g14_attestor: Participant { actor: h(509), operator: h(510) },
        population_root: population_root(&candidates).unwrap(),
        selection_epoch: point.daa_score / epoch,
        selection_rule: policy.selection_rule().unwrap(),
        resources_and_cost: policy.resources_and_cost,
        deadline_contract: h(511),
        material_manifest_root: h(512),
        replay_from_daa: 70,
        replay_until_daa_exclusive: 122,
        threshold: profile.threshold(),
    };
    // Choose a reproducible test vector in which all four independent operators
    // receive a seat under the actual draw-with-replacement rule. The live
    // protocol draws exactly once from its committed release.
    let draw = (0..=255u8)
        .find_map(|byte| {
            let release =
                VerifiedGateCRelease::for_test(selection.selection_id().unwrap(), policy.gate_c, src.open_daa + 6, h(513), [byte; 32]);
            derive_draw(&selection, &policy, &candidates, &release).ok()
        })
        .expect("a fixed four-distinct-seat test vector");
    let assignment =
        GateCAssignment::new(&src.work, &src.subject, src.authenticated_exec, &src.computation, &selection, &draw).unwrap();
    assert_eq!(assignment.assigned_panels().count(), 4);
    let sigs: [_; 4] = std::array::from_fn(|i| {
        let request = assignment.positive_vote_request(point.daa_score, panels[i].panel_id).unwrap();
        assert_eq!(request.positions, 1);
        let signature =
            ml_dsa_87::sign(&keys[i].signing_key, request.message.as_byte_slice(), GATE_C_REPLAY_SIGNATURE_DOMAIN, [11 + i as u8; 32])
                .unwrap();
        request.verify_signature(&signature).unwrap();
        signature
    });
    let raw: [Vec<u8>; 2] = [[0, 1, 2], [1, 2, 3]].map(|ids| {
        let mut votes = ids.map(|i| PositiveVote { panel_id: panels[i].panel_id, signature: &sigs[i] });
        votes.sort_unstable_by_key(|v| v.panel_id.as_bytes());
        encode(profile, src.subject.original_id, assignment.selection_id(), assignment.seed_certificate(), &votes).unwrap()
    });
    let parent_id = parent.last_point().unwrap().block;
    let checked = raw.each_ref().map(|wire| {
        CertificateEnvelope::read(profile, wire)
            .unwrap()
            .selected_publication_v1(profile, &assignment, parent_id, point.daa_score)
            .unwrap()
    });
    assert_eq!(checked[0].0.certificate().certificate_id(), checked[1].0.certificate().certificate_id());
    let mut rows = std::collections::BTreeMap::new();
    for (_, proof, _) in &checked {
        let e = &proof.as_ref().unwrap().0;
        assert_eq!(e.voters.len(), 3);
        for vote in &e.voters {
            let i = panels.iter().position(|p| p.panel_id == vote.panel).unwrap();
            let r = RetainedVote {
                version: 2,
                parent: parent_id,
                accepted: point.block,
                daa: point.daa_score,
                operator: operators[i],
                payout: payouts[i],
                epoch_length: epoch,
                first_lot: bookings[i].gate_c_first_lot,
                terms: terms[i].clone(),
                context: e.context,
                vote: vote.clone(),
            };
            if let Some(previous) = rows.insert(vote.panel, r.clone()) {
                assert_eq!(previous, r);
            }
        }
    }
    assert_eq!(rows.len(), 4);
    assert_eq!(rows.values().map(|r| vote_cost(r).unwrap()).sum::<u64>(), 4 * member_stock(1).unwrap());
    let booked = setup.state.clone();
    drop(setup);
    let mut b = TransitionBuilder::new(&booked, params, false, false, false, false, &extras);
    b.entries.push(PalwDeltaEntryV2::LastPoint { old: booked.last_point().copied(), new: Some(point) });
    b.state.set_last_point_for_tests(Some(point));
    for (selected, evidence, _) in &checked {
        gc2_certification::fold(&mut b, &booked, point, selected).unwrap();
        super::fold_evidence(&mut b, &booked, point, selected, evidence.as_ref()).unwrap();
    }
    let route = b.state.kernel_route.as_ref().unwrap();
    for (&panel, r) in &rows {
        check_vote(route, src, r).unwrap();
        let persisted: RetainedVote = route.aux_row(TABLE, &member_key(VOTE, claim, panel)).unwrap();
        assert_eq!(persisted, *r);
    }
    let union = union_digest(route, claim, profile.manifest().certification.max_positions).unwrap();
    assert_eq!(union.0, 4);
    assert_eq!(route.aux_row(TABLE, &key(UNION, claim)), Some(union));
    super::super::rows::validate_snapshot(route).unwrap();
    let delta = PalwStateDeltaV2 { point, entries: b.entries };
    visit(&booked, &b.state, &delta, profile, &assignment, &raw)
}
