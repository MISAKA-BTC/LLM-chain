//! Review-only PLAN2 tests. These are not compiled or executed by this draft.
use super::*;
use libcrux_ml_dsa::ml_dsa_87;
use crate::{
    config::params::palw_t12_shipped_params,
    palw_gc2::profile::{Gc2Profile, fixture_profile},
    palw_kernel_route_v1::palw_kernel_route_policy_v1,
    palw_mode_v2::PalwConsensusMode,
    palw_native_carriage_v22::NativeCarrierEnvelopeV22,
    palw_native_resource_v1::NativeWireReaderV1,
    palw_state_v2::{
        PalwBondKeyV2, PalwChainStateV2, PalwStateDeltaV2, PalwTransitionExtrasV1, TransitionBuilder, apply_delta_v2,
        gc2_dealer_funding::{FundingPolicy, FundingTerms, StagePolicy, StageWindow},
        gc2_dealer_reader::DealerGrant,
        gc2_protocol_profile::{PROFILE_KEY, ProtocolProfileRow},
        gc2_shared_calendar::SharedSupply,
        qf1_terminal_court::scan_row,
        revert_delta_v2,
    },
    palw_tb1::publication::gc2::GateCRound,
    tx::TransactionOutpoint,
};

fn plan(n: usize, keys: [[u8; 2592]; 4], sponsor: [u8; 2592]) -> DealerPlan {
    let h = Hash64::from_u64_word;
    let profile = fixture_profile(h(42));
    let envelope = NativeCarrierEnvelopeV22 {
        max_payload_bytes: 60_000,
        max_inputs: 4,
        max_outputs: 4,
        max_signature_script_bytes: 8192,
        max_output_script_bytes: 69,
        max_sig_ops: 4,
        max_storage_mass: 100_000,
    };
    let policy = FundingPolicy {
        dealer_principal: 100,
        retention_after_certificate_daa: 10,
        retained_extra_bytes: 4096,
        minimum_admission_fee: 1,
        fees_per_service_unit: 1,
        admission: envelope.clone(),
        shared: SharedSupply {
            positions: 64,
            total: [1_000_000; 6],
            ordinary: [0; 6],
            retained_bytes: 1_000_000,
            io_available: 1_000_000,
            transport_available: 1_000_000,
        },
        stage: std::array::from_fn(|_| StagePolicy {
            envelope: envelope.clone(),
            units: 4,
            after_previous_daa: 1,
            verification_units: 64,
            io_bytes: 1000,
            transport_bytes: 1000,
        }),
    };
    let mut funding = PendingFunding {
        grant: DealerGrant {
            round: GateCRound {
                network: profile.manifest().network,
                genesis: profile.manifest().genesis,
                profile: profile.dealer_id(),
                authorization: h(5),
                slot: h(6),
                roster_root: h(7),
                close_blue_score: 40,
                release_from_daa: 50,
                deadline_exclusive_daa: 60,
            },
            authority_anchor: h(8),
            reserved_capacity: h(9),
            exchange_from_blue: 30,
            exchange_until_blue: 35,
            holder_keys: keys,
            channel_keys: [[17; 2592]; 4],
        },
        policy,
        payment_budget: h(10),
        until_daa: 70,
        fee_inputs: (0..n).map(|i| TransactionOutpoint::new(h(11), i as u32)).collect(),
    };
    let mut terms = FundingTerms {
        parent: h(12),
        grant: h(5),
        reservation: h(9),
        capacity_policy: funding.policy.id().unwrap(),
        payment_budget: h(10),
        bonds: std::array::from_fn(|i| PalwBondKeyV2(TransactionOutpoint::new(h(13), i as u32))),
        until_daa: 70,
        stages: [StageWindow { earliest_daa: 25, deadline_daa: 29 }; 7],
    };
    let mut result = DealerPlan { funding: funding.clone(), terms: terms.clone(), sponsor };
    funding.payment_budget = result.payment_budget_id().unwrap();
    terms.payment_budget = funding.payment_budget;
    terms.reservation = terms.reservation_id(funding.grant.round.genesis, funding.grant.round.slot).unwrap();
    funding.grant.reserved_capacity = terms.reservation;
    funding.grant.round.authorization = funding.grant.authorization_id().unwrap();
    terms.grant = funding.grant.round.authorization;
    result.funding = funding;
    result.terms = terms;
    result
}
fn unsigned_packet(plan: &DealerPlan, full: Hash64) -> Vec<u8> {
    let zero = [0; MLDSA87_SIGNATURE_LEN];
    plan.encode_plan_v2(full, [&zero; 5]).unwrap()
}
fn opening_for(plan: &DealerPlan, profile: Gc2Profile) -> PlanAuthorizationV2 {
    PlanAuthorizationV2::from_accepted(
        profile.id(),
        plan,
        Hash64::from_u64_word(20),
        &PalwBlockContextV2 { block: Hash64::from_u64_word(21), daa_score: 25, blue_score: 25, subsidy: 0 },
        &unsigned_packet(plan, profile.id()),
    )
    .unwrap()
}
fn route(plan: &DealerPlan, profile: Gc2Profile) -> PalwKernelRouteStateV1 {
    let h = Hash64::from_u64_word;
    let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default());
    route.aux.insert(
        (TABLE, PROFILE_KEY.to_vec()),
        borsh::to_vec(&ProtocolProfileRow { version: 1, manifest: *profile.manifest() }).unwrap(),
    );
    let reservation = plan.terms.reservation;
    for outpoint in &plan.funding.fee_inputs {
        route.aux.insert(
            (TABLE, crate::palw_state_v2::gc2_shared_calendar::fee_lock_key(outpoint).unwrap()),
            borsh::to_vec(&plan.funding.payment_budget).unwrap(),
        );
    }
    route.aux.insert((TABLE, key(SLOT_USE_V2, plan.funding.grant.round.slot)), borsh::to_vec(&reservation).unwrap());
    route.aux.insert((TABLE, key(PENDING_FUNDING, reservation)), borsh::to_vec(&plan.funding).unwrap());
    route.aux.insert((TABLE, key(AUTHORIZATION_KEY, reservation)), borsh::to_vec(&opening_for(plan, profile)).unwrap());
    route
}
fn plan_price(raw: &[u8]) -> io::Result<u64> {
    use crate::{pq_accounts::auth_limits::native_static, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};
    native_static(&Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, raw.to_vec()))
        .map(|usage| usage.checks)
}
fn invalid_packet(raw: &[u8]) {
    assert_eq!(parse(raw).err().expect("invalid packet").kind(), io::ErrorKind::InvalidData);
}
fn accepts_row(key: &[u8], raw: &[u8]) -> bool {
    let mut frame = NativeWireReaderV1::new(raw, raw.len() as u64);
    scan_row(key, &mut frame).is_ok() && frame.remaining() == 0
}

#[test]
fn gc2_plan2_exact_dynamic_extent_and_legacy_layout_are_preserved() {
    let full = fixture_profile(Hash64::from_u64_word(42)).id();
    for n in [1, 64] {
        let plan = plan(n, [[1; 2592]; 4], [2; 2592]);
        let body = borsh::to_vec(&plan).unwrap();
        assert_eq!(body.len(), PLAN_BODY_FIXED_BYTES + n * OUTPOINT_BYTES);
        assert_eq!(&body[FEE_COUNT_IN_PLAN..FEE_COUNT_IN_PLAN + 4], &(n as u32).to_le_bytes());
        let packet = unsigned_packet(&plan, full);
        assert_eq!(packet.len(), 48_661 + 68 * n);
        assert_eq!(&packet[74..74 + body.len()], body.as_slice());
        assert_eq!(plan_price(&packet).unwrap(), 5);
        let parsed = parse(&packet).unwrap();
        assert_eq!(parsed.profile, Some(full));
        assert_eq!(*parsed.plan, plan);
        let mut legacy = super::super::TAG.to_vec();
        legacy.extend_from_slice(&body);
        legacy.extend_from_slice(&[0; 5 * MLDSA87_SIGNATURE_LEN]);
        assert_eq!(legacy.len(), 48_595 + 68 * n);
        assert_eq!(plan_price(&legacy).unwrap(), 5);
        let decoded = parse(&legacy).unwrap();
        assert_eq!(decoded.profile, None);
        assert_eq!(*decoded.plan, plan);
    }
}

#[test]
fn gc2_plan2_raw_count_version_and_trailing_bytes_fail_before_decode() {
    let full = fixture_profile(Hash64::from_u64_word(42)).id();
    let packet = unsigned_packet(&plan(1, [[1; 2592]; 4], [2; 2592]), full);
    for count in [0, 2, 65, u32::MAX] {
        let mut bad = packet.clone();
        bad[74 + FEE_COUNT_IN_PLAN..78 + FEE_COUNT_IN_PLAN].copy_from_slice(&count.to_le_bytes());
        assert!(plan_price(&bad).is_err());
        invalid_packet(&bad);
    }
    let mut unknown = packet.clone();
    unknown[72..74].copy_from_slice(&2u16.to_le_bytes());
    invalid_packet(&unknown);
    let mut no_scope = packet.clone();
    no_scope[8..72].fill(0);
    invalid_packet(&no_scope);
    let mut trailing = packet.clone();
    trailing.push(0);
    invalid_packet(&trailing);
    invalid_packet(&packet[..packet.len() - 1]);
    let mut changed_tag = packet.clone();
    changed_tag[7] = b'1';
    invalid_packet(&changed_tag);
}

#[test]
fn gc2_plan2_all_five_signatures_bind_full_profile_domain_and_seat_order() {
    let pairs = [1, 2, 3, 4, 5].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
    let keys = std::array::from_fn(|i| pairs[i].verification_key.as_slice().try_into().unwrap());
    let sponsor = pairs[4].verification_key.as_slice().try_into().unwrap();
    let plan = plan(1, keys, sponsor);
    let profile = fixture_profile(Hash64::from_u64_word(42)).id();
    let message = plan.message_v2(profile).unwrap();
    let signatures: [MLDSA87Signature; 5] = std::array::from_fn(|i| {
        ml_dsa_87::sign(&pairs[i].signing_key, message.as_byte_slice(), SIGNATURE_DOMAIN_V2, [i as u8; 32]).unwrap()
    });
    let packet = plan.encode_plan_v2(profile, std::array::from_fn(|i| signatures[i].as_slice().try_into().unwrap())).unwrap();
    let parsed = parse(&packet).unwrap();
    verify_signatures(&parsed.plan, parsed.profile, parsed.signatures).unwrap();
    assert!(verify_signatures(&plan, None, parsed.signatures).is_err());
    assert!(verify_signatures(&plan, Some(Hash64::from_u64_word(900)), parsed.signatures).is_err());
    let mut reordered = parsed.signatures.to_vec();
    let (first, rest) = reordered.split_at_mut(MLDSA87_SIGNATURE_LEN);
    first.swap_with_slice(&mut rest[..MLDSA87_SIGNATURE_LEN]);
    assert!(verify_signatures(&plan, Some(profile), &reordered).is_err());
    for seat in 0..5 {
        let mut corrupt = parsed.signatures.to_vec();
        corrupt[seat * MLDSA87_SIGNATURE_LEN + 100] ^= 1;
        assert!(verify_signatures(&plan, Some(profile), &corrupt).is_err(), "approval {seat}");
    }
    let mut other_sponsor = plan.clone();
    other_sponsor.sponsor = keys[0];
    assert!(verify_signatures(&other_sponsor, Some(profile), parsed.signatures).is_err());
    let legacy_message = plan.message().unwrap();
    let old: [MLDSA87Signature; 5] = std::array::from_fn(|i| {
        ml_dsa_87::sign(&pairs[i].signing_key, legacy_message.as_byte_slice(), super::super::SIGNATURE_DOMAIN, [i as u8; 32]).unwrap()
    });
    let old: Vec<u8> = old.iter().flat_map(|sig| sig.as_slice().iter().copied()).collect();
    verify_signatures(&plan, None, &old).unwrap();
    assert!(verify_signatures(&plan, Some(profile), &old).is_err());
}

#[test]
fn gc2_plan2_restored_opening_cannot_be_missing_or_downgraded() {
    let profile = fixture_profile(Hash64::from_u64_word(42));
    let plan = plan(1, [[1; 2592]; 4], [2; 2592]);
    let mut route = route(&plan, profile);
    validate_snapshot(&route).unwrap();
    let auth_key = (TABLE, key(AUTHORIZATION_KEY, plan.terms.reservation));
    let opening_raw = route.aux.remove(&auth_key).unwrap();
    assert!(validate_snapshot(&route).is_err());
    assert!(opening(&route, &plan.funding).is_err());
    route.aux.insert(auth_key, opening_raw);
    let slot = plan.funding.grant.round.slot;
    route.aux.insert((TABLE, key(SLOT_USE, slot)), borsh::to_vec(&plan.terms.reservation).unwrap());
    assert!(validate_snapshot(&route).is_err());
    route.aux.remove(&(TABLE, key(SLOT_USE_V2, slot)));
    assert!(opening(&route, &plan.funding).is_err(), "PLAN1 cannot inherit new authority");
    route.aux.remove(&(TABLE, key(AUTHORIZATION_KEY, plan.terms.reservation)));
    assert_eq!(opening(&route, &plan.funding).unwrap(), None);
    validate_snapshot(&route).unwrap();
}

#[test]
fn gc2_plan2_row_whitelist_and_terminal_tombstone_preserve_original_scope() {
    let profile = fixture_profile(Hash64::from_u64_word(42));
    let plan = plan(1, [[1; 2592]; 4], [2; 2592]);
    let mut route = route(&plan, profile);
    let reservation = plan.terms.reservation;
    let opening = opening_for(&plan, profile);
    let raw = borsh::to_vec(&opening).unwrap();
    assert_eq!(raw.len(), 394);
    assert!(accepts_row(&key(AUTHORIZATION_KEY, reservation), &raw));
    assert!(!accepts_row(&key(AUTHORIZATION_KEY, reservation), &raw[..raw.len() - 1]));
    assert!(!accepts_row(&key(AUTHORIZATION_KEY, reservation)[..AUTHORIZATION_KEY.len() + 63], &raw));
    assert!(accepts_row(&key(SLOT_USE_V2, plan.funding.grant.round.slot), reservation.as_byte_slice()));
    route.aux.remove(&(TABLE, key(PENDING_FUNDING, reservation)));
    assert!(validate_snapshot(&route).is_err(), "orphan opening");
    route.aux.remove(&(TABLE, key(AUTHORIZATION_KEY, reservation)));
    route.aux.insert(
        (TABLE, key(TERMINAL_RECEIPT, reservation)),
        borsh::to_vec(&(plan.funding.until_daa, plan.funding.until_daa + 1, plan.funding.payment_budget)).unwrap(),
    );
    validate_snapshot(&route).unwrap();
    route.aux.insert(
        (TABLE, key(TERMINAL_RECEIPT, reservation)),
        borsh::to_vec(&(plan.funding.until_daa, plan.funding.until_daa, plan.funding.payment_budget)).unwrap(),
    );
    assert!(validate_snapshot(&route).is_err(), "deadline itself is not terminal");
}

#[test]
fn gc2_plan2_unfunded_restore_requires_every_original_fee_lock_and_unique_input() {
    use crate::palw_state_v2::gc2_shared_calendar::fee_lock_key;
    let h = Hash64::from_u64_word;
    let profile = fixture_profile(h(42));
    let plan = plan(2, [[1; 2592]; 4], [2; 2592]);
    let mut rows = route(&plan, profile);
    let lock = (TABLE, fee_lock_key(&plan.funding.fee_inputs[1]).unwrap());
    let original = rows.aux.remove(&lock).unwrap();
    assert!(validate_snapshot(&rows).is_err());
    rows.aux.insert(lock.clone(), borsh::to_vec(&h(99)).unwrap());
    assert!(validate_snapshot(&rows).is_err());
    rows.aux.insert(lock, original);
    validate_snapshot(&rows).unwrap();
    let mut repeated = plan.funding.clone();
    repeated.fee_inputs[1] = repeated.fee_inputs[0];
    rows.aux.insert((TABLE, key(PENDING_FUNDING, plan.terms.reservation)), borsh::to_vec(&repeated).unwrap());
    assert!(validate_snapshot(&rows).is_err());
}

#[test]
fn gc2_paid_admission_keeps_foreign_and_future_service_inputs_separate_from_actual_fee() {
    use crate::palw_state_v2::gc2_dealer_funding::check_admission_fee;
    use crate::{
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{PopulatedTransaction, Transaction, TransactionInput, TransactionOutput, UtxoEntry},
    };
    let h = Hash64::from_u64_word;
    let plan = plan(2, [[1; 2592]; 4], [2; 2592]);
    let rows = route(&plan, fixture_profile(h(42)));
    let free = TransactionOutpoint::new(h(89), 1);
    let check = |input: TransactionOutpoint, change: u64, future: &[TransactionOutpoint], prospective: bool| {
        let tx = Transaction::new(
            0,
            vec![TransactionInput::new(input, vec![], 0, 0)],
            vec![TransactionOutput::new(change, Default::default())],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![],
        );
        let populated = PopulatedTransaction::new(&tx, vec![UtxoEntry { amount: 101, ..Default::default() }]);
        check_admission_fee(&populated, &rows, &plan.terms.bonds, future, prospective, 10)
    };
    assert!(check(free, 91, &[], true).is_ok());
    assert!(check(free, 92, &[], true).is_err(), "actual fee falls below admission minimum");
    assert!(check(free, 102, &[], true).is_err(), "outputs exceed populated input");
    assert!(check(free, 91, &[free], true).is_err(), "PLAN cannot spend a newly promised service input");
    assert!(check(plan.funding.fee_inputs[1], 91, &[], true).is_err(), "DEAL cannot spend an earlier lock");
    assert!(check(plan.terms.bonds[0].0, 91, &[], true).is_err());
}

#[test]
fn gc2_service_fee_reserves_follow_signed_units_and_reject_total_overflow() {
    let mut policy = plan(1, [[1; 2592]; 4], [2; 2592]).funding.policy;
    policy.fees_per_service_unit = 3;
    for (i, stage) in policy.stage.iter_mut().enumerate() {
        stage.units = i as u16 + 1;
    }
    assert_eq!(policy.service_fee_reserves().unwrap(), (84, [3, 6, 9, 12, 15, 18, 21]));
    policy.fees_per_service_unit = u64::MAX / 7;
    assert!(policy.service_fee_reserves().is_err(), "sum of individually representable reserves overflows");
}

#[test]
fn gc2_plan2_atomic_admission_delta_restores_and_reverts_all_authority_rows() {
    let h = Hash64::from_u64_word;
    let profile = fixture_profile(h(42));
    let plan = plan(1, [[1; 2592]; 4], [2; 2592]);
    let authorization = opening_for(&plan, profile);
    let packet = unsigned_packet(&plan, profile.id());
    let accepted = super::super::AcceptedDealerPlan {
        conditional: None,
        shared_units: None,
        selected: None,
        selected_parent: None,
        context: PalwBlockContextV2 {
            block: authorization.accepted_block,
            daa_score: authorization.accepted_daa,
            blue_score: 25,
            subsidy: 0,
        },
        plan: std::sync::Arc::new(parse(&packet).unwrap().plan),
        count: 0,
        authorization: Some(authorization),
    };
    let mut parent = PalwChainStateV2::genesis();
    let mut base = route(&plan, profile);
    base.aux.retain(|(_, k), _| k.as_slice() == PROFILE_KEY);
    parent.kernel_route = Some(base);
    let params = palw_t12_shipped_params();
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("v2") };
    let extras = PalwTransitionExtrasV1::default();
    let mut builder = TransitionBuilder::new(&parent, &bundle.state, false, false, false, false, &extras);
    super::super::fold_dealer_plan(&mut builder, &accepted.context, &accepted).unwrap();
    validate_snapshot(builder.state.kernel_route.as_ref().unwrap()).unwrap();
    let delta = PalwStateDeltaV2 { point: accepted.context, entries: builder.entries };
    let child = apply_delta_v2(&parent, &delta, &bundle.state).unwrap();
    validate_snapshot(child.kernel_route.as_ref().unwrap()).unwrap();
    assert_eq!(child.gc2_capacity_in_daa_range(25, 25).unwrap().retained_bytes, PlanAuthorizationV2::RETAINED_BYTES);
    let restored = revert_delta_v2(&child, &delta, &bundle.state).unwrap();
    assert_eq!(restored.kernel_route, parent.kernel_route);
    assert_eq!(restored.gc2_capacity_in_daa_range(25, 25).unwrap().retained_bytes, 0);
}

#[test]
fn gc2_new_plan2_certificate_capacity_matches_actual_reference_without_repricing_legacy_plan1() {
    use crate::palw_state_v2::gc2_dealer_publication::carrier::{CERTIFICATE_REFERENCE_BYTES, Gc2PublicationReference};
    let h = Hash64::from_u64_word;
    let reference = Gc2PublicationReference::Certificate { slot: h(1), close: h(2), batch: h(3), consent: h(4) };
    let raw = reference.encode();
    assert_eq!(raw.len(), CERTIFICATE_REFERENCE_BYTES);
    assert_eq!(raw.len(), 264);
    assert_eq!(Gc2PublicationReference::from_payload(&raw).unwrap(), Some(reference));
    let mut plan = plan(1, [[1; 2592]; 4], [2; 2592]);
    let original_fee = plan.funding.policy.fees_per_service_unit;
    let original_units = plan.funding.policy.stage[6].units;
    plan.funding.policy.stage[6].envelope.max_payload_bytes = (CERTIFICATE_REFERENCE_BYTES - 1) as u64;
    assert!(check_publication_capacity(&plan.funding.policy).is_err());
    plan.funding.policy.stage[6].envelope.max_payload_bytes = CERTIFICATE_REFERENCE_BYTES as u64;
    check_publication_capacity(&plan.funding.policy).unwrap();
    assert_eq!(plan.funding.policy.fees_per_service_unit, original_fee);
    assert_eq!(plan.funding.policy.stage[6].units, original_units);
    // The old wire remains decodable with its original 136-byte reference
    // envelope. Only the prospective PLAN2 admission branch calls this gate.
    plan.funding.policy.stage[6].envelope.max_payload_bytes = 136;
    let mut legacy = super::super::TAG.to_vec();
    legacy.extend(borsh::to_vec(&plan).unwrap());
    legacy.extend_from_slice(&[0; 5 * MLDSA87_SIGNATURE_LEN]);
    let old = parse(&legacy).unwrap();
    assert_eq!(old.profile, None);
    assert_eq!(old.plan.funding.policy.stage[6].envelope.max_payload_bytes, 136);
    assert!(check_publication_capacity(&old.plan.funding.policy).is_err());
}

#[test]
fn gc2_plan2_legacy_pending_has_no_new_index_requirement_but_any_v2_marker_is_strict() {
    let profile = fixture_profile(Hash64::from_u64_word(42));
    let plan = plan(1, [[1; 2592]; 4], [2; 2592]);
    let mut route = route(&plan, profile);
    let slot_key = (TABLE, key(SLOT_USE_V2, plan.funding.grant.round.slot));
    let auth_key = (TABLE, key(AUTHORIZATION_KEY, plan.terms.reservation));
    let slot = route.aux.remove(&slot_key).unwrap();
    let auth = route.aux.remove(&auth_key).unwrap();
    assert_eq!(opening(&route, &plan.funding).unwrap(), None);
    assert_eq!(opening_for_funding(&route, &plan.funding.grant).unwrap(), None);
    validate_snapshot(&route).unwrap();
    route.aux.insert(slot_key.clone(), slot);
    assert!(opening_for_funding(&route, &plan.funding.grant).is_err(), "v2 slot needs opening");
    route.aux.remove(&slot_key);
    route.aux.insert(auth_key, auth);
    assert!(opening_for_funding(&route, &plan.funding.grant).is_err(), "opening needs v2 slot");
    route.aux.remove(&(TABLE, key(PENDING_FUNDING, plan.terms.reservation)));
    assert!(opening_for_funding(&route, &plan.funding.grant).is_err(), "v2 marker needs original pending");
}

#[test]
fn gc2_plan2_unfunded_stock_counts_every_opening_without_double_charging_funding() {
    use crate::palw_state_v2::gc2_dealer_funding::{FUNDING_KEY, FundingRecord};
    let profile = fixture_profile(Hash64::from_u64_word(42));
    let first = plan(1, [[1; 2592]; 4], [2; 2592]);
    let mut second = first.clone();
    second.funding.grant.round.slot = Hash64::from_u64_word(61);
    second.funding.fee_inputs[0].index = 2;
    second.funding.payment_budget = second.payment_budget_id().unwrap();
    second.terms.payment_budget = second.funding.payment_budget;
    second.terms.reservation =
        second.terms.reservation_id(second.funding.grant.round.genesis, second.funding.grant.round.slot).unwrap();
    second.funding.grant.reserved_capacity = second.terms.reservation;
    second.funding.grant.round.authorization = second.funding.grant.authorization_id().unwrap();
    second.terms.grant = second.funding.grant.round.authorization;
    let mut rows = route(&first, profile);
    rows.aux.extend(route(&second, profile).aux);
    let unit = PlanAuthorizationV2::RETAINED_BYTES;
    assert_eq!(unfunded_authorization_stock(&rows, None).unwrap(), 2 * unit);
    assert_eq!(unfunded_authorization_stock(&rows, Some(first.terms.reservation)).unwrap(), unit);
    assert_eq!(unfunded_authorization_stock(&rows, Some(Hash64::from_u64_word(100))).unwrap(), 2 * unit);
    let mut state = PalwChainStateV2::genesis();
    state.kernel_route = Some(rows.clone());
    assert_eq!(state.gc2_capacity_in_daa_range(25, 25).unwrap().retained_bytes, 2 * unit);
    // The physical opening remains allocated after its clock cutoff until
    // the original terminal actually removes it.
    assert_eq!(state.gc2_capacity_in_daa_range(500, 600).unwrap().retained_bytes, 2 * unit);
    let record = FundingRecord {
        transaction: Hash64::from_u64_word(62),
        terms: first.terms.clone(),
        positions: Vec::new(),
        principal_per_seat: first.funding.policy.dealer_principal,
        retained_bytes: 1000 + unit,
    };
    rows.aux.insert((TABLE, key(FUNDING_KEY, first.terms.reservation)), borsh::to_vec(&record).unwrap());
    assert_eq!(unfunded_authorization_stock(&rows, None).unwrap(), unit);
    assert_eq!(
        unfunded_authorization_stock(&rows, Some(first.terms.reservation)).unwrap(),
        unit,
        "an already funded record never gains a self-discount"
    );
    assert_eq!(unfunded_authorization_stock(&rows, Some(second.terms.reservation)).unwrap(), 0);
    state.kernel_route = Some(rows);
    assert_eq!(state.gc2_capacity_in_daa_range(25, 25).unwrap().retained_bytes, 1000 + 2 * unit);
}

#[test]
fn gc2_plan2_stock_only_retires_with_the_actual_original_terminal_rows() {
    let profile = fixture_profile(Hash64::from_u64_word(42));
    let plan = plan(1, [[1; 2592]; 4], [2; 2592]);
    let mut rows = route(&plan, profile);
    let reservation = plan.terms.reservation;
    let auth_key = (TABLE, key(AUTHORIZATION_KEY, reservation));
    let authorization = rows.aux.remove(&auth_key).unwrap();
    assert!(unfunded_authorization_stock(&rows, None).is_err(), "missing opening cannot invent free capacity");
    rows.aux.insert(auth_key.clone(), authorization);
    rows.aux.remove(&(TABLE, key(PENDING_FUNDING, reservation)));
    assert!(unfunded_authorization_stock(&rows, None).is_err(), "orphan opening cannot be discounted");
    rows.aux.remove(&auth_key);
    rows.aux.insert(
        (TABLE, key(TERMINAL_RECEIPT, reservation)),
        borsh::to_vec(&(plan.funding.until_daa, plan.funding.until_daa + 1, plan.funding.payment_budget)).unwrap(),
    );
    assert_eq!(unfunded_authorization_stock(&rows, None).unwrap(), 0);
    assert!(
        rows.aux.contains_key(&(TABLE, key(SLOT_USE_V2, plan.funding.grant.round.slot))),
        "the original no-reuse tombstone remains"
    );
    rows.aux.remove(&(TABLE, key(SLOT_USE_V2, plan.funding.grant.round.slot)));
    rows.aux.insert((TABLE, key(SLOT_USE, plan.funding.grant.round.slot)), reservation.as_byte_slice().to_vec());
    assert_eq!(unfunded_authorization_stock(&rows, None).unwrap(), 0, "legacy stock interpretation is unchanged");
}

#[test]
fn selected_contract_tag_version_budget_and_consent_domain_are_bound() {
    let profile = fixture_profile(Hash64::from_u64_word(42)).id();
    let mut original = plan(1, [[1; 2592]; 4], [2; 2592]);
    let zero = [0; MLDSA87_SIGNATURE_LEN];
    let commitment = Hash64::from_u64_word(79);
    let v4 = SignedAssignment { version: SELECTED_VERSION, commitment };
    let v6 = SignedAssignment { version: EVENT_VERSION, commitment };
    let expected_v4 = digest(
        b"MISAKA/PALW/GC2/TB1/dealer-service-budget/v4",
        &(original.fee_budget(true).unwrap(), original.terms.parent, commitment),
    )
    .unwrap();
    let budget = original.fee_budget_for_assignment(true, Some(v6)).unwrap();
    assert_eq!(original.fee_budget_for_assignment(true, Some(v4)).unwrap(), expected_v4);
    assert_ne!(budget, expected_v4);
    assert_ne!(v4.domain().unwrap(), v6.domain().unwrap());
    original.terms.payment_budget = budget;
    original.funding.payment_budget = budget;
    let mut packet = original.encode_assignment_plan(profile, true, Some(v6), [&zero; 5]).unwrap();
    assert_eq!(parse(&packet).unwrap().assignment, Some(v6));
    assert_eq!(packet_domain(&packet), PACKET_DOMAIN_V6);
    assert!(original.message_for_assignment(profile, true, Some(v4)).is_err());
    packet[..8].copy_from_slice(TAG_V4);
    invalid_packet(&packet);
    packet[72..74].copy_from_slice(&SELECTED_VERSION.to_le_bytes());
    let changed = parse(&packet).unwrap();
    assert_eq!(changed.assignment, Some(v4));
    assert!(changed.plan.message_for_assignment(profile, true, changed.assignment).is_err());
}
