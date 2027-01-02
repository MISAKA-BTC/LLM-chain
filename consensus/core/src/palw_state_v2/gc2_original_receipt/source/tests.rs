use super::*;
use crate::{
    palw_gc2::profile::{ForfeitureRules, MaturityRules, fixture_profile},
    palw_kernel_route_v1::palw_kernel_route_policy_v1,
};

pub(crate) fn forfeiture_manifest_fixture() -> IsolatedGc2Manifest {
    let mut manifest = *fixture_profile(Hash64::from_u64_word(42)).manifest();
    manifest.maturity =
        Some(MaturityRules { from_daa: 25, max_original_depth: 30, max_progress_bytes: 6630, max_custody_bytes: 6986 });
    manifest.forfeiture = Some(ForfeitureRules { version: 1, from_daa: 30 });
    manifest.validate().unwrap();
    manifest
}

/// Fixed-state fixture for downstream accounting tests. The native Original
/// ingress/signature tests use the sealed runtime constructor separately.
/// Return the canonical Claim: callers must construct their L row with this ID.
#[allow(clippy::too_many_arguments)]
pub(crate) fn install_forfeiture_source(
    route: &mut PalwKernelRouteStateV1,
    manifest: &IsolatedGc2Manifest,
    close: Hash64,
    slot: u64,
    reservation: Hash64,
    original_block: Hash64,
    registration_id: Hash64,
    open_daa: u64,
) -> Hash64 {
    install_scoped_source(
        route,
        manifest,
        close,
        slot,
        reservation,
        original_block,
        registration_id,
        open_daa,
        false,
        (Hash64::from_u64_word(8), Hash64::from_u64_word(9)),
    )
}

pub(crate) fn install_funded_fault_source(
    route: &mut PalwKernelRouteStateV1,
    manifest: &IsolatedGc2Manifest,
    close: Hash64,
    slot: u64,
    reservation: Hash64,
    original_block: Hash64,
    registration_id: Hash64,
    open_daa: u64,
) -> Hash64 {
    install_scoped_source(
        route,
        manifest,
        close,
        slot,
        reservation,
        original_block,
        registration_id,
        open_daa,
        true,
        (Hash64::from_u64_word(8), Hash64::from_u64_word(9)),
    )
}

pub(crate) fn install_scoped_source(
    route: &mut PalwKernelRouteStateV1,
    manifest: &IsolatedGc2Manifest,
    close: Hash64,
    slot: u64,
    reservation: Hash64,
    original_block: Hash64,
    registration_id: Hash64,
    open_daa: u64,
    funded: bool,
    accepted_anchor: (Hash64, Hash64),
) -> Hash64 {
    install_scoped_source_with_contract(
        route,
        manifest,
        close,
        slot,
        reservation,
        original_block,
        registration_id,
        open_daa,
        funded,
        accepted_anchor,
        Hash64::from_u64_word(4),
    )
}

pub(crate) fn install_scoped_source_with_contract(
    route: &mut PalwKernelRouteStateV1,
    manifest: &IsolatedGc2Manifest,
    close: Hash64,
    slot: u64,
    reservation: Hash64,
    original_block: Hash64,
    registration_id: Hash64,
    open_daa: u64,
    funded: bool,
    accepted_anchor: (Hash64, Hash64),
    original_contract: Hash64,
) -> Hash64 {
    let h = Hash64::from_u64_word;
    let mut target = [0; 33];
    target[0] = 1;
    let mut work = WorkContext {
        network_id: manifest.network,
        genesis_hash: manifest.genesis,
        protocol_profile: manifest.contract_id().unwrap(),
        original_contract,
        registration_id,
        registration_slot_key: h(6),
        execution_anchor: close,
        execution_anchor_state: accepted_anchor.0,
        execution_anchor_order: accepted_anchor.1,
        model_artifact: h(10),
        model_descriptor: h(11),
        rule: h(12),
        decoder: h(13),
        runtime_semantics: h(14),
        input_generator: h(15),
        prompt: crate::palw_gc2::SeedTokenAlphabet::prompt_commitment(&[7, 8]).unwrap(),
        exec_round: h(17),
        exec_slot: slot,
        exec_entropy_commitment: h(18),
        ticket_target: target,
        resource_envelope: h(19),
        expiry_policy: h(20),
    };
    if funded {
        work.expiry_policy = crate::palw_gc2::registration::funded_expiry_commitment(
            work.protocol_profile,
            work.original_contract,
            work.resource_envelope,
            open_daa,
            open_daa.checked_add(100).unwrap(),
        );
    }
    let retention = crate::palw_gc2::registration::trace_retention_policy(work.protocol_profile, open_daa).filter(|_| funded);
    if let Some(rule) = retention {
        work.expiry_policy = rule.expiry_commitment(work.expiry_policy);
    }
    let computation = CanonicalComputation {
        numerical_program_and_artifact: h(71),
        input_and_initial_state: if funded { h(72 + slot) } else { h(72) },
        prefix_origin_and_positions: h(73),
        stop_and_readout_semantics: work.runtime_semantics,
    };
    let authenticated_exec = h(74);
    let subject = CertificationSubject {
        attempt: work.attempt_context_key(authenticated_exec).unwrap(),
        work_key: computation.work_key().unwrap(),
        original_id: Hash64::default(),
        roots: [h(23); 4],
        counts: [64; 4],
        ticket: [0; 32],
    };
    let forfeiture = manifest
        .forfeiture
        .zip(manifest.maturity)
        .filter(|(rules, maturity)| open_daa >= rules.from_daa && open_daa >= maturity.from_daa)
        .map(|(rules, _)| AcceptedForfeitureTerms {
            protocol_profile: work.protocol_profile,
            rules_id: rules.terms_id().unwrap(),
            from_daa: rules.from_daa,
        });
    let mut source = OriginalSource {
        version: if retention.is_some() {
            crate::palw_gc2::registration::TRACE_RETENTION_VERSION
        } else if funded {
            crate::palw_gc2::registration::FAULT_STOCK_VERSION
        } else {
            1
        },
        work,
        computation,
        authenticated_exec,
        subject,
        original_block,
        open_daa,
        deadline: open_daa.checked_add(100).unwrap(),
        reservation,
        funding_ref: if funded {
            Hash64::from_bytes(crate::palw_model_market_v1::moe2::settlement::Moe2ExecSlot::consent_ref(
                registration_id.as_bytes(),
                slot,
            ))
        } else {
            h(80)
        },
        forfeiture,
    };
    source.subject.original_id = crate::palw_tb1::qf1_original_carrier::signing_id(
        &source.work.network_id.as_bytes(),
        &registration_id.as_bytes(),
        slot,
        &container_attempt_label(source.subject.attempt),
        &source.body(),
    );
    source.check_manifest(manifest).unwrap();
    let claim = source.subject.original_id;
    let profile = gc2_protocol_profile::ProtocolProfileRow { version: 1, manifest: *manifest };
    route.aux.insert((TABLE, gc2_protocol_profile::PROFILE_KEY.to_vec()), borsh::to_vec(&profile).unwrap());
    route.aux.insert((TABLE, key(b"R", claim)), borsh::to_vec(&(original_block, source.deadline)).unwrap());
    route.aux.insert((TABLE, key(SOURCE_CLOSE, claim)), borsh::to_vec(&close).unwrap());
    route.aux.insert(
        (TABLE, intake_key(&source)),
        borsh::to_vec(&Qf1PanelOriginal {
            original_block,
            deadline: source.deadline,
            registration: registration_id,
            funding_ref: source.funding_ref,
        })
        .unwrap(),
    );
    route.aux.insert((TABLE, key(SOURCE_PREFIX, claim)), borsh::to_vec(&source).unwrap());
    read_source(route, claim).unwrap().unwrap();
    claim
}

fn fixture(open_daa: u64) -> (PalwKernelRouteStateV1, Hash64) {
    let h = Hash64::from_u64_word;
    let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default());
    let claim = install_forfeiture_source(&mut route, &forfeiture_manifest_fixture(), h(7), 3, h(81), h(31), h(5), open_daa);
    (route, claim)
}

#[test]
fn gc2_forfeiture_authority_is_from_the_new_original_source_only() {
    let (mut route, claim) = fixture(30);
    let authority = forfeiture_authorization(&route, claim).unwrap().unwrap();
    assert_eq!(authority.claim, claim);
    assert_eq!(authority.execution_anchor, Hash64::from_u64_word(7));
    assert_eq!((authority.open_daa, authority.from_daa, authority.slot), (30, 30, 3));
    assert_eq!(route.aux.get(&(TABLE, key(SOURCE_PREFIX, claim))).unwrap().len(), 2500);
    let charged = forfeiture_authorization_preflight(&route, claim).unwrap();
    assert_eq!(charged, 3820);
    assert!(charged <= MAX_AUTHORIZATION_READ_BYTES);
    let encoded = borsh::to_vec(&route).unwrap();
    let restored: PalwKernelRouteStateV1 = borsh::from_slice(&encoded).unwrap();
    assert_eq!(forfeiture_authorization(&restored, claim).unwrap(), Some(authority));
    validate_snapshot(&restored).unwrap();
    route.aux.remove(&(TABLE, key(SOURCE_PREFIX, claim)));
    assert_eq!(forfeiture_authorization(&route, claim).unwrap(), None);
    assert_eq!(forfeiture_authorization_preflight(&route, claim).unwrap(), 0);
    let (before, earlier_claim) = fixture(29);
    assert_eq!(forfeiture_authorization(&before, earlier_claim).unwrap(), None);
}

#[test]
fn gc2_original_source_rejects_conflicting_legacy_rows_and_profile() {
    let (route, claim) = fixture(30);
    for row in [
        key(b"R", claim),
        key(SOURCE_CLOSE, claim),
        intake_key(&read_source(&route, claim).unwrap().unwrap()),
        gc2_protocol_profile::PROFILE_KEY.to_vec(),
    ] {
        let mut bad = route.clone();
        bad.aux.remove(&(TABLE, row));
        assert!(forfeiture_authorization(&bad, claim).is_err());
    }
    let mut bad = route.clone();
    let mut source = read_source(&bad, claim).unwrap().unwrap();
    source.subject.attempt = Hash64::from_u64_word(99);
    bad.aux.insert((TABLE, key(SOURCE_PREFIX, claim)), borsh::to_vec(&source).unwrap());
    assert!(forfeiture_authorization(&bad, claim).is_err());
    let mut bad = route.clone();
    let row = bad.aux.get_mut(&(TABLE, key(SOURCE_PREFIX, claim))).unwrap();
    row.push(0);
    assert!(forfeiture_authorization_preflight(&bad, claim).is_err());
    assert!(validate_snapshot(&bad).is_err());
}

#[test]
fn gc2_retained_original_requires_the_exact_o2_prompt_opening() {
    use crate::palw_gc2::original::{JobTokenOpening, OriginalAnnex};
    let (route, claim) = fixture(30);
    let source = read_source(&route, claim).unwrap().unwrap();
    let body = source.body();
    let signature = [0; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN];
    // This test covers the immutable source/transport boundary; zero test
    // signatures cannot enter the separately verified normal ingress.
    let mut carrier = Qf1OriginalCarrier {
        body: &body,
        signature: &signature,
        gc2: Some(OriginalAnnex {
            binding: source.binding().unwrap(),
            signature: &signature,
            job_tokens: Some(JobTokenOpening::from_tokens(&[7, 8]).unwrap()),
        }),
    };
    source.check_carrier(&carrier).unwrap();
    carrier.gc2.as_mut().unwrap().job_tokens = None;
    assert!(source.check_carrier(&carrier).is_err());
    carrier.gc2.as_mut().unwrap().job_tokens = Some(JobTokenOpening::from_tokens(&[7, 9]).unwrap());
    assert!(source.check_carrier(&carrier).is_err());
    carrier.gc2.as_mut().unwrap().job_tokens = Some(JobTokenOpening::from_tokens(&[7]).unwrap());
    assert!(source.check_carrier(&carrier).is_err());
}

#[test]
fn public_authority_preflight_adds_only_the_actual_bounded_public_row() {
    let (mut route, claim) = fixture(30);
    let legacy = forfeiture_authorization_preflight(&route, claim).unwrap();
    assert_eq!(legacy, 3820);
    assert_eq!(authorization_read_bound(&route).unwrap(), MAX_AUTHORIZATION_READ_BYTES);
    let (_, public) = crate::palw_gc2::public_activation::fixture();
    let raw = borsh::to_vec(&public).unwrap();
    assert!(raw.len() <= crate::palw_gc2::public_activation::MAX_BYTES);
    let bytes = raw.len();
    let key = (TABLE, gc2_protocol_profile::PUBLIC_ACTIVATION_KEY.to_vec());
    route.aux.insert(key.clone(), raw);
    // Resource measurement does not grant public authority to this isolated
    // source; the native profile reader still rejects its unrelated manifest.
    assert!(gc2_protocol_profile::read_public_activation(&route).is_err());
    assert_eq!(authorization_read_bound(&route).unwrap(), MAX_AUTHORIZATION_READ_BYTES + bytes);
    assert_eq!(forfeiture_authorization_preflight(&route, claim).unwrap(), legacy + bytes);
    route.aux.insert(key, vec![0; crate::palw_gc2::public_activation::MAX_BYTES + 1]);
    assert!(authorization_read_bound(&route).is_err());
    assert!(forfeiture_authorization_preflight(&route, claim).is_err());
}

#[test]
fn annex_originals_charge_the_exact_extension_only_on_wire_three_and_keep_the_six_row_cap() {
    let h = Hash64::from_u64_word;
    let profile = crate::palw_gc2::profile::fixture_exec_annex_profile();
    let row_key = (TABLE, gc2_protocol_profile::PROFILE_KEY.to_vec());
    for (i, bytes) in BASE_PROFILE_BYTES.into_iter().enumerate() {
        let mut manifest = *profile.manifest();
        if i == 0 {
            manifest.maturity = None;
        } else if i == 2 {
            manifest.forfeiture = Some(ForfeitureRules { version: 1, from_daa: 30 });
        }
        let plain = IsolatedGc2Manifest { exec_annex: None, ..manifest };
        // Each retained route has one immutable profile and one Original per slot.
        let install = |m: &IsolatedGc2Manifest| {
            let mut route = PalwKernelRouteStateV1::new(
                palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default(),
            );
            let claim = install_funded_fault_source(&mut route, m, h(7), 3, h(81), h(31), h(5), 123);
            let charge = forfeiture_authorization_preflight(&route, claim).unwrap();
            (route, claim, charge)
        };
        let (_, _, old_charge) = install(&plain);
        let (mut route, claim, charge) = install(&manifest);
        assert_eq!(charge, old_charge + ANNEX_BYTES);
        assert!(charge <= MAX_AUTHORIZATION_READ_BYTES);
        assert_eq!(authorization_read_bound(&route).unwrap(), MAX_AUTHORIZATION_READ_BYTES);
        let encoded = route.aux[&row_key].clone();
        assert_eq!(encoded.len(), bytes + ANNEX_BYTES);
        let mut wrong_wire = encoded.clone();
        wrong_wire[2] = 2;
        let mut padded = encoded.clone();
        padded.push(0);
        for malformed in [wrong_wire, padded, encoded[..bytes].to_vec(), encoded[..encoded.len() - 1].to_vec()] {
            route.aux.insert(row_key.clone(), malformed);
            assert!(forfeiture_authorization_preflight(&route, claim).is_err());
        }
        route.aux.insert(row_key.clone(), encoded);
        let restored = borsh::from_slice(&borsh::to_vec(&route).unwrap()).unwrap();
        assert_eq!(read_source(&restored, claim).unwrap().unwrap().work.protocol_profile, manifest.contract_id().unwrap());
    }
}
