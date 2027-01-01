use super::*;
use crate::palw_gc2::profile::Gc2Profile;

#[test]
fn explicit_activation_json_rejects_empty_trailing_unknown_and_incomplete_policies() {
    let (base, value) = fixture();
    value.validate_for_profile(base.manifest()).unwrap();
    let raw = serde_json::to_vec(&value).unwrap();
    assert_eq!(IsolatedMinimalActivationV1::from_json(&raw).unwrap(), value);
    assert!(IsolatedMinimalActivationV1::from_json(b"").is_err());
    assert!(IsolatedMinimalActivationV1::from_json(&vec![b' '; MAX_BYTES + 1]).is_err());
    let mut trailing = raw.clone(); trailing.extend_from_slice(b" {}");
    assert!(IsolatedMinimalActivationV1::from_json(&trailing).is_err());
    let mut unknown: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    unknown["ignoredAuthority"] = true.into();
    assert!(IsolatedMinimalActivationV1::from_json(&serde_json::to_vec(&unknown).unwrap()).is_err());
    let mut unknown: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    unknown["schedule"]["flow_cap"]["ignoredBudget"] = 1.into();
    assert!(IsolatedMinimalActivationV1::from_json(&serde_json::to_vec(&unknown).unwrap()).is_err());
    let mut unknown: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    unknown["schedule"]["carrier_meter"]["block"]["ignoredBudget"] = 1.into();
    assert!(IsolatedMinimalActivationV1::from_json(&serde_json::to_vec(&unknown).unwrap()).is_err());
    let mut incomplete = value; incomplete.profile.review = None;
    assert!(IsolatedMinimalActivationV1::from_json(&serde_json::to_vec(&incomplete).unwrap()).is_err());
    let mut backward = value; backward.adoption_anchor.daa_score = backward.activation_daa;
    assert!(backward.validate().is_err());
    let mut clock = value; clock.schedule.rate_clock = NativeRateClockPolicy::SelectedParentTimestampV1 { origin_ms: value.profile.origin_ms };
    assert!(clock.validate().is_err());
}

#[test]
fn native_descriptor_codec_is_complete_and_legacy_profile_and_capacity_bytes_are_unchanged() {
    let (base, value) = fixture();
    let before = base.manifest().to_bytes().unwrap();
    let configured = base.with_minimal_activation(value).unwrap();
    assert_eq!(configured.id(), base.id());
    assert_eq!(configured.dealer_id(), base.dealer_id());
    assert_eq!(configured.manifest().to_bytes().unwrap(), before);
    assert_eq!(configured.minimal_activation_at(value.activation_daa - 1), None);
    assert_eq!(configured.minimal_activation_at(value.activation_daa), Some(value));
    assert_eq!(configured.without_minimal_activation(), base);
    let raw = borsh::to_vec(&value).unwrap();
    assert_eq!(borsh::from_slice::<IsolatedMinimalActivationV1>(&raw).unwrap(), value);
    assert!(borsh::from_slice::<IsolatedMinimalActivationV1>(&raw[..raw.len()-1]).is_err());
    let mut trailing = raw.clone(); trailing.push(0);
    assert!(borsh::from_slice::<IsolatedMinimalActivationV1>(&trailing).is_err());
    use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1};
    let mut reader = NativeWireReaderV1::new(raw.as_slice(), raw.len() as u64);
    IsolatedMinimalActivationV1::scan_native_wire_v1(&mut reader).unwrap();
    assert_eq!(reader.remaining(), 0);
    let (_, mut capacity) = crate::palw_gc2::capacity_v1::fixture();
    capacity.base_profile_id = base.id();
    let prior = base.with_capacity(capacity).unwrap();
    let configured = prior.with_minimal_activation(value).unwrap();
    assert_eq!(configured.capacity().unwrap().to_bytes().unwrap(), capacity.to_bytes().unwrap());
    assert_eq!(configured.without_minimal_activation(), prior);
    let mut replacement = value; replacement.profile.max_jobs_per_cycle += 1;
    assert!(configured.with_minimal_activation(replacement).is_err());
    let mut wrong = value; wrong.genesis = Hash64::from_u64_word(999);
    assert!(base.with_minimal_activation(wrong).is_err());
}

#[test]
fn reopening_historical_original_never_restores_new_activation_authority() {
    let (base, value) = fixture();
    let configured = base.with_minimal_activation(value).unwrap();
    let h = Hash64::from_u64_word;
    let work = crate::palw_gc2::WorkContext {
        network_id: base.manifest().network, genesis_hash: base.manifest().genesis, protocol_profile: base.id(),
        original_contract:h(1),registration_id:h(2),registration_slot_key:h(3),execution_anchor:h(4),
        execution_anchor_state:h(5),execution_anchor_order:h(6),model_artifact:h(7),model_descriptor:h(8),
        rule:h(9),decoder:h(10),runtime_semantics:h(11),input_generator:h(12),prompt:h(13),exec_round:h(14),
        exec_slot:1,exec_entropy_commitment:h(15),ticket_target:[1;33],resource_envelope:h(16),expiry_policy:h(17),
    };
    let signed_scope = borsh::to_vec(&work).unwrap();
    let reopened = Gc2Profile::from_retained_original(*configured.manifest(), &work, None).unwrap();
    assert_eq!(reopened, base);
    assert!(reopened.minimal_activation().is_none());
    assert_eq!(borsh::to_vec(&work).unwrap(), signed_scope);
}

#[cfg(feature = "private-integration-config")]
#[test]
fn first_addition_preserves_legacy_identity_and_rejects_old_pins_or_existing_schedule() {
    // Pure fingerprint fixture; native installation still requires the actual
    // paid-genesis loader and full Params validation, not this synthetic base.
    let (base, mut value) = fixture();
    let mut prior = crate::config::params::DEVNET_PARAMS;
    prior.isolated_gc2 = Some(base);
    prior.genesis.hash = value.genesis;
    value.prior_params_id = prior.consensus_params_id();
    value.prior_schedule_id = prior.consensus_schedule_id();
    value.prior_identity_id = prior.consensus_identity_id();
    value.check_predecessor_fingerprints(&prior).unwrap();
    for field in 0..3 {
        let mut wrong = value;
        match field {
            0 => wrong.prior_params_id = kaspa_hashes::Hash::from_bytes([91;32]),
            1 => wrong.prior_schedule_id = kaspa_hashes::Hash::from_bytes([92;32]),
            _ => wrong.prior_identity_id = kaspa_hashes::Hash::from_bytes([93;32]),
        }
        assert!(wrong.check_predecessor_fingerprints(&prior).is_err());
    }
    let mut existing = prior.clone(); existing.palw_exec_schedule = Some(value.schedule);
    assert!(value.check_predecessor_fingerprints(&existing).is_err());
    let mut changed = prior.clone(); changed.max_block_mass += 1;
    assert!(value.check_predecessor_fingerprints(&changed).is_err());
    let mut current = prior.clone();
    current.isolated_gc2 = Some(base.with_minimal_activation(value).unwrap());
    current.palw_fast_final600 = Some(value.profile);
    current.palw_exec_schedule = Some(value.schedule);
    assert_eq!(current.consensus_identity_id(), prior.consensus_identity_id());
    assert_ne!(current.consensus_params_id(), prior.consensus_params_id());
    assert_ne!(current.consensus_schedule_id(), prior.consensus_schedule_id());
    // Matching local pins do not turn this synthetic fingerprint fixture into
    // a fully validated paid P2 predecessor for durable DB-marker migration.
    assert!(current.validated_isolated_minimal_predecessor_v1().is_err());
    let restored = current.without_isolated_minimal_activation();
    assert_eq!(restored.consensus_params_id(), prior.consensus_params_id());
    assert_eq!(restored.consensus_schedule_id(), prior.consensus_schedule_id());
    assert_eq!(restored.isolated_gc2, prior.isolated_gc2);
    assert_eq!(crate::fork_id_v1::fork_id_v1(&current, value.activation_daa - 1).fired,
        crate::fork_id_v1::fork_id_v1(&prior, value.activation_daa - 1).fired);
    assert_ne!(crate::fork_id_v1::fork_id_v1(&current, value.activation_daa).fired,
        crate::fork_id_v1::fork_id_v1(&prior, value.activation_daa).fired);
}

#[test]
fn no_minimal_descriptor_does_not_offer_a_marker_predecessor() {
    assert!(crate::config::params::DEVNET_PARAMS.validated_isolated_minimal_predecessor_v1().unwrap().is_none());
}

#[test]
fn tx_profile_envelope_binds_every_comparison_and_keeps_v1_readable() {
    use crate::palw_state_v2::moe3_order::provisional::MarketLimitsV1;
    use crate::palw_tx_profile::RecoveryPolicy;
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy_id;
    let (_, mut value) = fixture();
    assert_eq!(parse_policy(&serde_json::to_vec(&value).unwrap()).unwrap(), (value, None));
    let mut ids = std::collections::BTreeSet::new();
    for permits in [100, 200, 300, 600] {
        for provisional in [false, true] {
            let tx = TxProfile {
                t13_market_1: None, external_lock: None, external_payout: None,
                activation_daa: value.activation_daa, permits, provisional,
                recovery: RecoveryPolicy { idle_ms: 3000, interval_ms: 2000, burst_limit: 2, cooldown_ms: 7000, max_inactivity_ms: 9000 },
                market: MarketLimitsV1 {
                    max_blocks: 100, max_orders: 500, max_cash_flows: 100, max_account_orders: 50, max_model_orders: 100,
                    max_delta_bytes: 1 << 24, max_changed_keys: 4096, max_ram_bytes: 1 << 24, max_disk_bytes: 1 << 26,
                    max_io_bytes: 1 << 27, max_replay_ops: 10000, max_replay_millis: 1000,
                    reserve_bytes_per_order: 1024, reserve_keys_per_order: 16,
                },
            };
            assert!(ids.insert(tx.id()));
            value.schedule.allocation_policy = tx_policy_id(permits, provisional).unwrap();
            value.schedule.purpose_domain = tx.id();
            value.profile.carrier_policy = Params::fast_final600_schedule_id(&value.schedule);
            value.profile.review.as_mut().unwrap().clock_policy = value.profile.carrier_policy;
            value.profile.retarget.as_mut().unwrap().clock_policy = value.profile.carrier_policy;
            let mut file = TxEnvelope { version: 2, minimal: value, tx };
            assert!(parse_policy(&serde_json::to_vec(&value).unwrap()).is_err());
            assert_eq!(parse_policy(&serde_json::to_vec(&file).unwrap()).unwrap(), (value, Some(tx)));
            let h = Hash64::from_u64_word;
            let mut isolated = TxEnvelope { version: 2, minimal: value, tx };
            isolated.tx.external_lock = Some(crate::market_external_v1::LockPolicy {
                network: value.network, genesis: value.genesis, tx_profile: tx.base_id(),
                activation_daa: value.activation_daa, service: h(5101), asset: h(5102),
                destination: h(5103), escrow: h(5104), max_amount: 100, max_pending: 4, max_rows: 8, max_bytes: 65536,
            });
            assert_ne!(tx.id(), isolated.tx.id());
            assert!(parse_policy(&serde_json::to_vec(&isolated).unwrap()).is_err());
            let bind = |f: &mut TxEnvelope| {
                f.minimal.schedule.purpose_domain = f.tx.id();
                let clock = Params::fast_final600_schedule_id(&f.minimal.schedule);
                f.minimal.profile.carrier_policy = clock;
                f.minimal.profile.review.as_mut().unwrap().clock_policy = clock;
                f.minimal.profile.retarget.as_mut().unwrap().clock_policy = clock;
            };
            bind(&mut isolated);
            assert_eq!(parse_policy(&serde_json::to_vec(&isolated).unwrap()).unwrap(), (isolated.minimal,Some(isolated.tx)));
            for legacy in [tx, isolated.tx] {
                let old = borsh::to_vec(&(legacy.activation_daa, legacy.permits, legacy.provisional, legacy.market,
                    legacy.recovery, legacy.external_lock)).unwrap();
                assert_eq!(borsh::to_vec(&legacy).unwrap(), old);
                assert_eq!(borsh::from_slice::<TxProfile>(&old).unwrap(), legacy);
            }
            let mut payout = TxEnvelope { version: 3, minimal: value, tx };
            payout.tx.external_payout = Some(crate::market_external_v2::PayoutPolicy {
                network: value.network, genesis: value.genesis, tx_profile: tx.base_id(),
                activation_daa: value.activation_daa, service: h(5101), asset: h(5102),
                destination: h(5103), escrow: h(5104), owner: h(5106), max_amount: 100, max_lock_fee: 2,
                max_payout_fee: 3, max_pending: 4, max_rows: 8, max_bytes: 65536,
            });
            bind(&mut payout);
            assert_ne!(payout.tx.id(), isolated.tx.id());
            assert_eq!(parse_policy(&serde_json::to_vec(&payout).unwrap()).unwrap(), (payout.minimal, Some(payout.tx)));
            assert_eq!(borsh::from_slice::<TxProfile>(&borsh::to_vec(&payout.tx).unwrap()).unwrap(), payout.tx);
            payout.version = 2;
            assert!(parse_policy(&serde_json::to_vec(&payout).unwrap()).is_err());
            payout.version = 3;
            payout.tx.external_lock = isolated.tx.external_lock;
            assert!(borsh::to_vec(&payout.tx).is_err());
            assert!(parse_policy(&serde_json::to_vec(&payout).unwrap()).is_err());
            payout.tx.external_lock = None;
            payout.tx.external_payout.as_mut().unwrap().genesis = h(5105);
            bind(&mut payout);
            assert!(parse_policy(&serde_json::to_vec(&payout).unwrap()).is_err());
            isolated.tx.external_lock.as_mut().unwrap().genesis = h(5105);
            bind(&mut isolated);
            assert!(parse_policy(&serde_json::to_vec(&isolated).unwrap()).is_err());
            file.tx.market.max_orders += 1;
            assert!(parse_policy(&serde_json::to_vec(&file).unwrap()).is_err());
            file.tx = tx;
            file.tx.recovery.idle_ms += 1;
            assert!(parse_policy(&serde_json::to_vec(&file).unwrap()).is_err());
        }
    }
}

#[test]
fn portable_import_is_distinct_from_peer_replay_and_public_activation() {
    let (_, value) = fixture();
    let view = value.view().unwrap();
    assert_eq!(view["publicDeployment"], false);
    assert_eq!(view["archivalRequired"], false);
    assert_eq!(view["prunedImportSupported"], true);
    assert_eq!(view["acceptsPostActivationSnapshot"], true);
    assert_eq!(view["preActivationReplay"]["acceptsPostActivationSnapshot"], false);
    let post = &view["postActivationRecovery"];
    assert_eq!(post["inventoryVersion"], 3);
    assert_eq!(post["acceptsPeerCheckpoint"], false);
    for field in ["requiresIndependentPin","requiresFreshAdoption","requiresLocalFourDbAudit","requiresFullSuffix"] {
        assert_eq!(post[field], true);
    }
}

#[test]
fn listing_v7_rejects_legacy_wrapper_missing_annex_and_rebound_book() {
    use crate::palw_state_v2::moe3_order::{batch::mdc::Trial, fixture_market_stage, provisional::MarketLimitsV1};
    use crate::palw_tx_profile::RecoveryPolicy;
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy_id;
    let (base, mut minimal) = fixture();
    let mut market = fixture_market_stage().market.unwrap().book;
    market.activation_daa = minimal.activation_daa;
    market.mdc = Some(Trial::MAINNET_V4);
    let tx = TxProfile {
        activation_daa: minimal.activation_daa,
        permits: 600,
        provisional: true,
        t13_market_1: Some(TxProfile::market_1_book_id(minimal.network, minimal.genesis, &market)),
        external_lock: None,
        external_payout: None,
        market: MarketLimitsV1::T13_MARKET_1,
        recovery: RecoveryPolicy::T13_MARKET_1,
    };
    minimal.version = T13_MARKET_1_VERSION;
    minimal.schedule.purpose_domain = tx.id();
    minimal.schedule.allocation_policy = tx_policy_id(600, true).unwrap();
    minimal.schedule.credit_lifetime_daa = 720;
    minimal.schedule.permit_lifetime_slots = 63;
    minimal.schedule.publication_lead_slots = 2;
    minimal.schedule.exec_slot_mask = TxProfile::MARKET_1_EXEC_MASK;
    let clock = Params::fast_final600_schedule_id(&minimal.schedule);
    minimal.profile.carrier_policy = clock;
    minimal.profile.review.as_mut().unwrap().clock_policy = clock;
    minimal.profile.retarget.as_mut().unwrap().clock_policy = clock;
    let mut file = MarketTrialFile { version: 7, release: TxEnvelope { version: 2, minimal, tx }, market };
    let raw = serde_json::to_vec(&file.release).unwrap();
    assert_eq!(parse_policy(&raw).unwrap(), (minimal, Some(tx)));
    assert!(base.manifest().exec_annex.is_none());
    assert!(minimal.validate_for_profile(base.manifest()).is_err());
    file.check_listing_version().unwrap();
    let legacy = minimal.id().unwrap();
    file.version = WALLET_POSITION_VERSION;
    assert!(file.check_listing_version().is_err());
    file.release.minimal.version = WALLET_POSITION_VERSION;
    file.check_listing_version().unwrap();
    assert_ne!(legacy, file.release.minimal.id().unwrap());
    assert!(file.release.minimal.credits_miner_wallet());
    assert!(!minimal.wallet_at_acceptance(u64::MAX));
    let h = minimal.activation_daa;
    assert!(!file.release.minimal.wallet_at_acceptance(h - 1));
    assert!(file.release.minimal.wallet_at_acceptance(h));
    assert!(file.release.minimal.wallet_at_acceptance(h + 1));
    file.version = T13_MARKET_1_VERSION;
    assert!(file.check_listing_version().is_err());
    file.release.minimal = minimal;
    file.version = 6;
    assert!(file.check_listing_version().is_err());
    file.version = 7;
    file.market.max_lots -= 1;
    assert!(file.check_listing_version().is_err());
    file.market = market;
    file.release.minimal.version = VERSION;
    assert!(file.check_listing_version().is_err());
    assert!(parse_policy(&serde_json::to_vec(&file.release).unwrap()).is_err());
}

#[test]
fn initial_lease_preview_binds_p2_and_reports_class_and_review_without_installing() {
    let (base, mut value) = fixture();
    let (fault, failure, _) = crate::palw_state_v2::minimal_review::protected_court_row_sizes().unwrap();
    let expected = fault + failure;
    value.profile.review.as_mut().unwrap().max_retained_bytes = expected - 1;
    let original = value;
    let preview = value.initial_lease_preview(base.manifest()).unwrap();
    assert_eq!(value, original);
    assert_eq!(preview["usesAdmittedClasses"], false);
    assert_eq!(preview["selectedParentChecked"], false);
    assert_eq!(preview["activationChecked"], false);
    assert_eq!(preview["reviewShortfallBeforePreparationBytes"], 1);
    value.profile.job_class = serde_json::from_value(preview["admittedClassesPolicyId"].clone()).unwrap();
    assert_eq!(value.initial_lease_preview(base.manifest()).unwrap()["usesAdmittedClasses"], true);
    value.profile.review.as_mut().unwrap().max_retained_bytes = expected;
    let changed = value.initial_lease_preview(base.manifest()).unwrap();
    assert_eq!(changed["usesAdmittedClasses"], false);
    assert_eq!(changed["reviewShortfallBeforePreparationBytes"], 0);
    assert_ne!(changed["admittedClassesPolicyId"], preview["admittedClassesPolicyId"]);
    value.base_profile_id = Hash64::from_u64_word(999);
    assert!(value.initial_lease_preview(base.manifest()).is_err());
}

#[test]
fn minimal_activation_never_supplies_a_conventional_court_release() {
    use crate::palw_gc2::court_v3::registration;
    let (base, value) = fixture();
    let configured = base.with_minimal_activation(value).unwrap();
    assert!(configured.minimal_activation_at(value.activation_daa).is_some());
    for daa in [value.activation_daa - 1, value.activation_daa, u64::MAX] {
        assert!(registration::release(configured, daa).unwrap().is_none());
    }
    assert!(registration::notice_frame_contract(configured).is_none());
}
