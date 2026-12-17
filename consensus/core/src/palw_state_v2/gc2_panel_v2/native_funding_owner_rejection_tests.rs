//! Draft regression cases for the exact native funding-owner predicate.
//! These do not replace the required strict producer/accepted-carrier tests.
use super::{is_panel_funding_owner_rejection_v2, pending, verify_panel_funding_owner_v2, PanelFundingOwnerRejectionV2};
use crate::{
    mldsa87_primitives::{mldsa87_key_id, p2pkh_mldsa87_spk},
    tx::{ScriptPublicKey, ScriptVec, UtxoEntry},
};
use libcrux_ml_dsa::ml_dsa_87;
use std::io;

fn key(seed: u8) -> Vec<u8> {
    ml_dsa_87::generate_key_pair([seed; 32]).verification_key.as_slice().to_vec()
}
fn held_for(owner: &[u8]) -> UtxoEntry {
    UtxoEntry::new(
        93_906_321_001_040,
        p2pkh_mldsa87_spk(&kaspa_hashes::blake2b_512_address_payload(owner).as_bytes()),
        0,
        false,
    )
}

#[test]
fn canonical_owner_controlled_native_output_passes() {
    let owner = key(81);
    verify_panel_funding_owner_v2(&owner, &held_for(&owner)).unwrap();
}

#[test]
fn treasury_custody_does_not_authorize_a_different_registered_bond_owner() {
    let owner = key(81);
    let treasury = key(82);
    assert_ne!(owner, treasury);
    let held = held_for(&treasury);
    assert_eq!(held.amount, 93_906_321_001_040);
    assert!(!held.is_coinbase);
    let refusal = verify_panel_funding_owner_v2(&owner, &held).unwrap_err();
    assert!(is_panel_funding_owner_rejection_v2(&refusal));
}

#[test]
fn legacy_unkeyed_key_id_is_not_a_native_owner_address() {
    let owner = key(81);
    let mut held = held_for(&owner);
    held.script_public_key = p2pkh_mldsa87_spk(&mldsa87_key_id(&owner).as_bytes());
    let refusal = verify_panel_funding_owner_v2(&owner, &held).unwrap_err();
    assert!(is_panel_funding_owner_rejection_v2(&refusal));
}

#[test]
fn noncanonical_script_does_not_authorize_the_owner_payload() {
    let owner = key(81);
    let canonical = held_for(&owner);
    let mut wrong_version = canonical.clone();
    wrong_version.script_public_key =
        ScriptPublicKey::new(1, ScriptVec::from_slice(canonical.script_public_key.script()));
    let mut wrong_opcode = canonical.clone();
    let mut raw = canonical.script_public_key.script().to_vec();
    raw[68] ^= 1;
    wrong_opcode.script_public_key = ScriptPublicKey::new(0, ScriptVec::from_slice(&raw));
    for held in [wrong_version, wrong_opcode] {
        assert!(is_panel_funding_owner_rejection_v2(
            &verify_panel_funding_owner_v2(&owner, &held).unwrap_err()
        ));
    }
}

#[test]
fn malformed_registered_owner_is_not_classified_as_a_carrier_custody_refusal() {
    let owner = key(81);
    let refusal = verify_panel_funding_owner_v2(&owner[..owner.len() - 1], &held_for(&owner)).unwrap_err();
    assert_eq!(refusal.kind(), io::ErrorKind::InvalidData);
    assert!(!is_panel_funding_owner_rejection_v2(&refusal));
}

#[test]
fn missing_history_resources_and_lookalike_errors_remain_fail_closed() {
    let same_text = "P2 actual native funding source differs";
    let errors = [
        pending("selected history is unavailable"),
        pending("native workspace is unavailable"),
        io::Error::new(io::ErrorKind::NotFound, "responsibility outpoint unavailable"),
        io::Error::new(io::ErrorKind::InvalidData, same_text),
        io::Error::new(io::ErrorKind::InvalidInput, same_text),
        io::Error::new(io::ErrorKind::Other, PanelFundingOwnerRejectionV2),
    ];
    for error in errors {
        assert!(!is_panel_funding_owner_rejection_v2(&error), "{error:?}");
    }
}
