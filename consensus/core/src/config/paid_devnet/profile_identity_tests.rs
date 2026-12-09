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
