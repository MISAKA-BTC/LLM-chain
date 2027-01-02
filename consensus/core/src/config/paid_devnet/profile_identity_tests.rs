//! Pure identity/adoption regressions. These fixtures do not stand in for the
//! independently pinned production manifest loader or its key validation.
use super::*;
use crate::{
    config::params::{DEVNET_PARAMS, Params},
    palw_gc2::profile::{Gc2Profile, IsolatedGc2Manifest, ProfileError, fixture_profile},
};
use std::sync::Arc;

fn params_and_manifest() -> (Params, IsolatedGc2Manifest) {
    let mut params = DEVNET_PARAMS;
    params.net = NETWORK;
    // A zero-filled fixed-width legacy body is enough for this module-private
    // fixture: only the already-authenticated genesis identity is read by adopt.
    // No keys, files, node state, or release manifest are loaded by this test.
    let mut legacy = GenesisManifest::try_from_slice(&vec![0; MANIFEST_SIZE]).unwrap();
    legacy.genesis_hash = params.genesis.hash;
    params.paid_devnet = Some(Arc::new(legacy));
    params.isolated_gc2 = None;
    assert!(params.is_paid_devnet());
    assert!(params.isolated_gc2_dealer_descriptor().is_none());
    let mut manifest = *fixture_profile(Hash64::from_u64_word(42)).manifest();
    manifest.genesis = params.genesis.hash;
    manifest.network = crate::palw_attempt_v2::palw_network_domain_v2_for(
        params.net.to_string().as_bytes(),
        Some(params.genesis.hash),
    );
    manifest.bootstrap.legacy_identity = params.consensus_identity_id();
    manifest.bootstrap.legacy_schedule = params.consensus_schedule_id();
    (params, manifest)
}

fn legacy_ids(params: &Params) -> (crate::Hash, crate::Hash, crate::Hash) {
    (
        params.consensus_params_id(),
        params.consensus_identity_id(),
        params.consensus_schedule_id(),
    )
}

#[test]
fn gc2_profile_installation_preserves_all_three_legacy_fingerprints() {
    let (mut params, manifest) = params_and_manifest();
    let before = legacy_ids(&params);
    let legacy = params.paid_devnet.clone().unwrap();
    params.install_isolated_gc2_profile(manifest).unwrap();
    assert_eq!(legacy_ids(&params), before);
    assert!(Arc::ptr_eq(&legacy, params.paid_devnet.as_ref().unwrap()));
    let adopted = params.isolated_gc2_profile().unwrap();
    assert_eq!(adopted.id(), manifest.contract_id().unwrap());
    assert_eq!(Gc2Profile::adopt(&params, manifest).unwrap(), adopted);
    assert_eq!(adopted.manifest().bootstrap.legacy_identity, before.1);
    assert_eq!(adopted.manifest().bootstrap.legacy_schedule, before.2);
    assert_eq!(
        params.isolated_gc2_dealer_descriptor(),
        Some(&manifest.dealer)
    );
    params.install_isolated_gc2_profile(manifest).unwrap();
    assert_eq!(legacy_ids(&params), before);
}

#[test]
fn gc2_profile_changes_have_a_separate_identity_without_rewriting_old_rules() {
    let (base, first) = params_and_manifest();
    let before = legacy_ids(&base);
    let mut second = first;
    second.history.max_parent_edges += 1;
    let mut one = base.clone();
    let mut two = base;
    one.install_isolated_gc2_profile(first).unwrap();
    two.install_isolated_gc2_profile(second).unwrap();
    assert_eq!(legacy_ids(&one), before);
    assert_eq!(legacy_ids(&two), before);
    let a = one.isolated_gc2_profile().unwrap();
    let b = two.isolated_gc2_profile().unwrap();
    assert_ne!(a.id(), b.id());
    assert_eq!(a.dealer_id(), b.dealer_id());
    assert_eq!(a.manifest().bootstrap, b.manifest().bootstrap);
    assert!(one.install_isolated_gc2_profile(second).is_err());
    assert_eq!(one.isolated_gc2_profile(), Some(a));
}

#[test]
fn gc2_adoption_still_checks_each_original_pin_after_independent_installation() {
    let (mut params, manifest) = params_and_manifest();
    params.install_isolated_gc2_profile(manifest).unwrap();
    let adopted = params.isolated_gc2_profile().unwrap();
    for changed in [0, 1] {
        let mut wrong = manifest;
        if changed == 0 {
            wrong.bootstrap.legacy_identity = crate::Hash::from_bytes([0x91; 32]);
        } else {
            wrong.bootstrap.legacy_schedule = crate::Hash::from_bytes([0x92; 32]);
        }
        assert_eq!(
            Gc2Profile::adopt(&params, wrong),
            Err(ProfileError::LegacyRules)
        );
        assert!(params.install_isolated_gc2_profile(wrong).is_err());
        assert_eq!(params.isolated_gc2_profile(), Some(adopted));
    }
    let mut wrong_network = manifest;
    wrong_network.network = Hash64::from_u64_word(123);
    assert_eq!(
        Gc2Profile::adopt(&params, wrong_network),
        Err(ProfileError::Network)
    );
    let mut wrong_genesis = manifest;
    wrong_genesis.genesis = Hash64::from_u64_word(124);
    assert_eq!(
        Gc2Profile::adopt(&params, wrong_genesis),
        Err(ProfileError::Network)
    );
}

#[test]
fn paid_falcon_restore_requires_the_same_kernel_network_and_no_public_receipt() {
    use crate::{
        palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
        palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, PalwStateCarriageV2, PalwStateParamsV2},
        pq_accounts::{FalconSchedule, LaunchRules},
    };
    let h = Hash64::from_u64_word;
    let (mut params, manifest) = params_and_manifest();
    params.palw_current_protocol_v1 = Some(crate::config::params::ForkActivation::new(9));
    let timing = FalconSchedule { genesis: params.genesis.hash, generation: 1, suite: 42, register_from: 12, spend_from: 15 };
    params.evm_pq_launch = Some(LaunchRules {
        falcon: Some(timing), activation_daa: 10, contracts: &[], legacy_reserved: &[],
        slh_verify_gas: 100.try_into().unwrap(), recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
        recovery_generation: 1,
    });
    let rules = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
    let restore = |network, receipt| {
        let mut route = PalwKernelRouteStateV1::new(
            palw_kernel_route_policy_v1(network, h(42)), None,
            misaka_palw_kernel::rows::LedgerScalarsV1 { daa: 15, burned: 0 },
        );
        if receipt {
            let key = (crate::palw_state_v2::qf1_terminal_court::TABLE, crate::pq_accounts::T12_RECEIPT.to_vec());
            let row: crate::pq_accounts::Adoption = (network, h(3), 10, h(4), h(5), h(6));
            route.aux.insert(key, borsh::to_vec(&row).unwrap());
        }
        let mut stored = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
        stored.last_point = Some(PalwBlockContextV2 { block: h(7), daa_score: 15, blue_score: 8, subsidy: 0 });
        stored.kernel_route = Some(route);
        stored.into_state(&rules, None).unwrap()
    };
    assert!(params.check_paid_falcon_restore(&restore(manifest.network, false)).is_ok());
    assert!(params.check_paid_falcon_restore(&restore(h(45), false)).is_err());
    assert!(params.check_paid_falcon_restore(&restore(manifest.network, true)).is_err());
    let mut empty = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
    empty.last_point = Some(PalwBlockContextV2 { block: h(7), daa_score: 10, blue_score: 8, subsidy: 0 });
    assert!(params.check_paid_falcon_restore(&empty.into_state(&rules, None).unwrap()).is_err());
    params.evm_activation_daa_score = 11;
    assert!(params.check_paid_falcon_restore(&restore(manifest.network, false)).is_err());
    assert!(crate::pq_accounts::fresh_falcon_profile(&params).is_none());
    params.evm_activation_daa_score = 10;
    assert!(params.check_paid_falcon_restore(&restore(manifest.network, false)).is_ok());
    assert!(crate::pq_accounts::fresh_falcon_profile(&params).is_some());
    params.evm_pq_launch.as_mut().unwrap().falcon.as_mut().unwrap().genesis = h(45);
    assert!(params.check_paid_falcon_restore(&restore(manifest.network, false)).is_err());
}

#[test]
fn paid_pq_trials_require_the_original_occupancy_and_recovery_floors_before_pinning() {
    use crate::config::params::ForkActivation;
    let (mut params, _) = params_and_manifest();
    params.palw_current_protocol_v1 = Some(ForkActivation::new(8));
    Arc::get_mut(params.paid_devnet.as_mut().unwrap()).unwrap().recovery_daa = 12;
    for (evm, first) in [(0, 12), (11, 12), (12, 12), (13, 13)] {
        params.evm_activation_daa_score = evm;
        assert_eq!(params.paid_pq_first_daa(), Ok(first));
        assert!(params.check_paid_native_daa(first - 1).is_err());
        assert!(params.check_paid_native_daa(first).is_ok());
        assert!(params.check_paid_native_daa(u64::MAX).is_err());
    }
    params.evm_activation_daa_score = u64::MAX;
    assert!(params.paid_pq_first_daa().unwrap_err().contains("occupancy"));
    assert!(params.check_paid_native_daa(13).is_err());
    params.evm_activation_daa_score = 0;
    params.palw_current_protocol_v1 = None;
    assert!(params.paid_pq_first_daa().is_err());
    assert!(params.native_pq_launch().is_none());
}

#[test]
fn paid_native_restore_requires_its_own_network_and_activation_before_accepting_accounts() {
    use crate::{
        config::params::{ForkActivation, pq_fence::NativePqV1},
        palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
        palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, PalwStateCarriageV2, PalwStateParamsV2, qf1_terminal_court::TABLE},
        pq_accounts::{PREFIX, internal_address},
    };

    let h = Hash64::from_u64_word;
    let (mut params, manifest) = params_and_manifest();
    params.palw_current_protocol_v1 = Some(ForkActivation::new(9));
    params.native_pq_v1 = Some(NativePqV1 {
        activation_daa: 10,
        recovery_generation: 1,
        recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
    });
    let rules = PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
    let snapshot = |network: Option<Hash64>, daa: u64, account: bool| {
        let mut stored = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
        stored.last_point = Some(PalwBlockContextV2 { block: h(7), daa_score: daa, blue_score: 8, subsidy: 0 });
        stored.kernel_route = network.map(|domain| {
            let mut route = PalwKernelRouteStateV1::new(
                palw_kernel_route_policy_v1(domain, h(42)), None,
                misaka_palw_kernel::rows::LedgerScalarsV1 { daa, burned: 0 },
            );
            if account {
                let owner = h(8);
                let address = internal_address(domain, owner);
                let key = (TABLE, [PREFIX, address.as_slice()].concat());
                route.aux.insert(key, borsh::to_vec(&(owner, 0u64, h(5), true)).unwrap());
            }
            route
        });
        stored.into_state(&rules, None).unwrap()
    };
    let restore = |network, daa, account| params.check_paid_falcon_restore(&snapshot(network, daa, account));
    let history = crate::pq_accounts::FreshPqHistory::from_params(&params).unwrap();
    assert_eq!(history.activation_daa(), 10);
    assert!(crate::pq_accounts::fresh_falcon_profile(&params).is_none());
    let mut invalid = params.clone();
    invalid.evm_activation_daa_score = u64::MAX;
    assert!(crate::pq_accounts::FreshPqHistory::from_params(&invalid).is_none());
    invalid = params.clone();
    invalid.native_pq_v1 = None;
    let registered = snapshot(Some(manifest.network), 10, true);
    assert!(invalid.check_paid_falcon_restore(&registered).is_err());
    assert!(invalid.check_paid_falcon_restore(&snapshot(Some(manifest.network), 10, false)).is_ok());
    invalid.evm_pq_launch = params.native_pq_launch();
    assert!(invalid.check_paid_falcon_restore(&registered).is_ok());
    assert!(crate::pq_accounts::FreshPqHistory::from_params(&invalid).is_none());
    let network = Some(manifest.network);
    assert!(restore(None, 9, false).is_ok());
    assert!(restore(None, 10, false).is_err());
    assert!(restore(network, 9, false).is_ok());
    assert!(restore(network, 9, true).is_err());
    assert!(restore(network, 10, true).is_ok());
    assert!(restore(Some(h(45)), 11, true).is_err());
}

#[test]
fn paid_calendar_keeps_legacy_allocation_and_arms_equal_weight_for_new_genesis() {
    for (magic, equal) in [(b"MSKPDV09", false), (b"MSKPDW09", true)] {
        // The fence setters require an assembled ConsensusV2 registry.
        let mut p = crate::config::params::palw_t12_shipped_params();
        let mut raw = vec![0; MANIFEST_SIZE];
        raw[..8].copy_from_slice(magic);
        raw[12..20].copy_from_slice(&16u64.to_le_bytes());
        let manifest = GenesisManifest::try_from_slice(&raw).unwrap();
        assert_eq!(manifest.calendar_magic(), FIRST_LISTING_MAGIC);
        assert_eq!(manifest.magic, *magic);
        manifest.set_activation_heights(&mut p);
        p.validate_palw_model_bond_allocation_v1().unwrap();
        let a = p.palw_model_bond_allocation_v1.unwrap();
        assert_eq!(a.activation.daa_score(), 12);
        assert_eq!(a.policy.equal_weights(), equal);
        assert_eq!(a.policy.average.is_none(), equal);
        a.policy.validate().unwrap();
    }
}

#[test]
fn split_genesis_preserves_premine_and_arms_the_grouped_calendar_only_on_w14() {
    let mut legacy = GenesisManifest::try_from_slice(&vec![0; MANIFEST_SIZE]).unwrap();
    legacy.magic = *b"MSKPDW13";
    legacy.full_daa = 9;
    legacy.recovery_daa = 10;
    assert!(!legacy.valid_opening());
    legacy.full_daa = 15;
    legacy.recovery_daa = 16;
    assert!(legacy.valid_opening());
    let before = legacy.utxos();
    legacy.magic = SPLIT_GENESIS;
    assert!(!legacy.valid_opening());
    legacy.full_daa = 9;
    legacy.recovery_daa = 10;
    assert!(!legacy.valid_opening()); // neither direct seats nor reserved carriage
    let after = legacy.utxos();
    assert_eq!(after.len(), before.len() + 4);
    assert_eq!(before.values().map(|v| v.amount).sum::<u64>(), after.values().map(|v| v.amount).sum::<u64>());
    for (point, mut entry) in before {
        if (41..=44).contains(&point.index) {
            entry.amount /= 2;
            assert_eq!(after[&TransactionOutpoint::new(point.transaction_id, point.index + 8)], entry);
        }
        assert_eq!(after[&point], entry);
    }
    let mut p = crate::config::params::palw_t12_shipped_params();
    legacy.set_activation_heights(&mut p);
    p.validate_palw_model_bond_allocation_v1().unwrap();
    assert_eq!(p.palw_model_bond_allocation_v1.as_ref().unwrap().activation.daa_score(), 5);
    assert_eq!(p.palw_full_protocol_v1.unwrap().daa_score(), 9);
}

// Exercise the same key, manifest and economics checks as a node. Only
// public bytes from a newly generated, pinned, offline devnet-1 are read.
#[test]
#[ignore = "requires an independently generated W14 public manifest and its SHA256"]
fn assemble_split_genesis_from_pinned_manifest() {
    let path = std::env::var("W14_PUBLIC_MANIFEST").unwrap();
    let digest = std::env::var("W14_PUBLIC_SHA256").unwrap();
    let manifest = GenesisManifest::load_pinned("devnet-1", Path::new(&path), &digest).unwrap();
    assert!(manifest.split_genesis());
    let initial = manifest.initial_catalog();
    let native = manifest.native_market_only();
    assert_eq!(manifest.utxos().len(), 21 + manifest.initial.iter().map(|item| item.funds.len()).sum::<usize>());
    assert_eq!(manifest.deferred_listing().is_none(), initial);
    let first = manifest.initial.first().map(|item| item.model);
    assert_eq!(manifest.summary().unwrap()["splitGenesis"], true);
    let profile = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../misaka/apps/dnsseeder/tests/t12-24618.json");
    let params = manifest.assemble(&profile).unwrap();
    assert_eq!(params.net, NETWORK);
    assert_eq!(params.palw_model_bond_allocation_v1.as_ref().unwrap().activation.daa_score(), 5);
    assert_eq!(params.palw_full_protocol_v1.unwrap().daa_score(), 9);
    assert_eq!(DirectConfig::selected(&params).unwrap().open_daa, 10);
    assert_eq!(params.uses_initial_paid_models(), initial);
    assert_eq!(params.native_market_only(), native);
    assert_eq!(params.is_evm_active(0), !native);
    if native {
        for at in [0, 9, 10, u64::MAX] {
            assert!(!params.is_evm_active(at));
            assert!(!params.palw_model_evm_active_at(at));
            assert!(!params.is_evm_gas_pool_v2_active(at));
        }
        let mut changed = params.clone();
        changed.evm_bridge_ledger_activation_daa_score = 100;
        assert!(changed.validate_palw_v2().is_err());
        assert_ne!(changed.consensus_params_id(), params.consensus_params_id());
    }
    if let Some(id) = first {
        let terms = params.isolated_genesis_model(id).unwrap();
        assert_eq!(params.isolated_model_by_reference(terms.accepted).unwrap().model, id);
        assert!(params.isolated_model_by_reference(terms.registration).is_none());
        assert!(params.isolated_genesis_model(Hash64::default()).is_none());
        assert!(params.paid_devnet_deferred_listing().is_none());
    }
}
