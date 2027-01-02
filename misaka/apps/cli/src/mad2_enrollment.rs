//! Review the selected model committee and genesis markets before preparing an admission carrier.
pub mod service;
use crate::paid_hex64::read;
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{mad2_first::enrollment_profile, mad2_profile::ModelGovernanceProfile},
};
use serde::Deserialize;
use std::{error::Error, path::Path};

pub struct EnrollmentReview {
    pub report: serde_json::Value,
    pub payload: Vec<u8>,
    pub enrollment_ready: bool,
    pub bond_consent: Option<kaspa_rpc_core::RpcTransaction>,
}

pub fn review(
    params: &Params,
    state: &PalwChainStateV2,
    manifest: &Path,
    review_class: Option<Hash64>,
) -> Result<EnrollmentReview, Box<dyn Error>> {
    let daa = state.last_point().ok_or("missing selected parent")?.daa_score;
    review_at(params, state, daa, manifest, review_class)
}

fn genesis_market_review(
    params: &Params,
    state: &PalwChainStateV2,
    intake_daa: u64,
) -> Result<(bool, Vec<serde_json::Value>), Box<dyn Error>> {
    let mut genesis_rows = Vec::new();
    let common_active = params.palw_common_admission_active_at(intake_daa);
    let migrate = params.palw_current_protocol_active_at(intake_daa);
    let mut ready = state.mad2_admission_authority().is_none() && common_active && migrate;
    if common_active {
        use kaspa_consensus_core::{palw_mode_v2::PalwConsensusMode, palw_state_v2::PalwConsensusObjectV2 as Object};
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            return Err("missing genesis manifest".into());
        };
        for object in &bundle.genesis_objects {
            match object {
                Object::ClassRegistered { class_id, artifact_root, .. }
                | Object::ClassRegisteredTirV1 { class_id, artifact_root, .. }
                | Object::ClassRegisteredGenV1 { class_id, artifact_root, .. } => {
                    let installed = params.bondless_model_registration() && params.isolated_genesis_model(*class_id).is_some();
                    let eligibility = if installed {
                        if !state.genesis_market_matches(*class_id, *artifact_root) || state.moe3_market(*class_id).is_none() {
                            return Err("missing initial Genesis market at service enrollment".into());
                        }
                        Ok(())
                    } else { state.check_admission_genesis_market(*class_id, *artifact_root, migrate) };
                    let deferred = params.paid_devnet_deferred_listing() == Some((*class_id, *artifact_root));
                    ready &= eligibility.is_ok() && (!deferred || state.model_market(class_id).is_none());
                    genesis_rows.push(serde_json::json!({
                        "model":class_id, "artifact":artifact_root, "wholeMarket":state.model_market(class_id),
                        "deferredUntilFirstYes":deferred,
                        "migrationPending":state.moe3_legacy_market_pending(*class_id),
                        "migrationWaitingClaim":state.moe3_migration_waiting_claim(*class_id),
                        "migrationCompleted":state.moe3_legacy_market_migrated(*class_id),
                        "moe3Exists":state.moe3_market(*class_id).is_some(),
                        "marketEligibleUnderMigrationRules":state.check_admission_genesis_market(*class_id, *artifact_root, true).is_ok(),
                        "enrollmentMarketError":eligibility.err().map(|e| format!("{e:?}")),
                    }));
                }
                _ => {}
            }
        }
    }
    ready &= !genesis_rows.is_empty();
    Ok((ready, genesis_rows))
}

/// CLI carriage authenticates the selected parent's state. At the boundary block,
/// wait until a selected child commits the boundary row before preparing a pinned packet.
pub fn reviewed_enrollment_profile(
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
) -> Result<Option<ModelGovernanceProfile>, &'static str> {
    let profile = enrollment_profile(params, state, daa)?;
    if params.palw_mad2_first.is_some_and(|first| {
        daa >= first.activation_daa && state.last_point().is_some_and(|point| point.daa_score < first.activation_daa)
    }) {
        return Err("MAD2 first enrollment awaits a selected header committing the boundary");
    }
    Ok(profile)
}

/// Validate the enrollment and its owner consents against the selected chain.
/// Fee signature verification belongs to the native transaction path.
pub fn check_signed_enrollment(
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
    transactions: &[kaspa_consensus_core::tx::Transaction],
    unspent: impl FnMut(&kaspa_consensus_core::tx::TransactionOutpoint) -> Option<u64>,
) -> Result<(), Box<dyn Error>> {
    let profile = reviewed_enrollment_profile(params, state, daa)?;
    let plan = profile.map(|p| p.admission_plan).or_else(|| params.palw_mad2_plan_at(daa)).ok_or("MAD2 plan is inactive")?;
    let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
        params.net.to_string().as_bytes(),
        Some(params.genesis.hash),
    );
    if transactions.len() != 1 + usize::from(profile.is_some()) || !genesis_market_review(params, state, daa)?.0 {
        return Err("committee enrollment requires eligible genesis markets and an unregistered authority".into());
    }
    use kaspa_consensus_core::palw_tb1::mad2_authority;
    let mut spent = std::collections::HashSet::new();
    if transactions.iter().flat_map(|tx| &tx.inputs).any(|input| !spent.insert(input.previous_outpoint)) {
        return Err("committee carrier fee inputs overlap".into());
    }
    let (marker, policy, version) = mad2_authority::assigned_enrollment(transactions, plan, network.as_bytes())
        .ok_or("signed MAD2 enrollment differs from the selected plan")?;
    if let Some(profile) = profile {
        // The accepting block ID is assigned by the fold. It is not a bond owner's signing input.
        let receipt = mad2_authority::AdmissionAuthorityReceipt { block: Hash64::default(), policy, version, marker };
        mad2_authority::funded_roster(transactions, profile, network.as_bytes(), receipt, state, daa, unspent)
            .ok_or("invalid committee bond consents, selected collateral or role assignments")?;
    }
    Ok(())
}

pub fn review_at(
    params: &Params,
    state: &PalwChainStateV2,
    intake_daa: u64,
    manifest: &Path,
    review_class: Option<Hash64>,
) -> Result<EnrollmentReview, Box<dyn Error>> {
    use kaspa_consensus_core::{palw_attempt_v2::palw_network_domain_v2_for, palw_tb1::mad2_authority};
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct PublicCommittee {
        network: String,
        plan_id: Hash64,
        mad2_enrollment_payload_hex: String,
        bond_consent_transaction: Option<kaspa_rpc_core::RpcTransaction>,
    }

    let point = state.last_point().ok_or("missing selected parent")?;
    let selection = reviewed_enrollment_profile(params, state, intake_daa);
    let profile = selection.ok().flatten();
    let eligibility_error = selection.err();
    let plan = profile
        .map(|p| p.admission_plan)
        .or_else(|| params.palw_mad2_plan_at(intake_daa))
        .ok_or(eligibility_error.unwrap_or("MAD2 plan is inactive"))?;
    let authority = state.mad2_admission_authority();
    let enrolled = authority.is_some();
    let common_active = params.palw_common_admission_active_at(intake_daa);
    let migrate = params.palw_current_protocol_active_at(intake_daa);
    let (ready, genesis_rows) = genesis_market_review(params, state, intake_daa)?;
    let manifest: PublicCommittee = serde_json::from_slice(&read(manifest, 256 << 10)?)?;
    if manifest.network != params.net.to_string() || manifest.plan_id != plan {
        return Err("public committee manifest differs from the selected network or plan".into());
    }
    let encoded = manifest.mad2_enrollment_payload_hex.as_bytes();
    if !encoded.len().is_multiple_of(2) {
        return Err("invalid enrollment hex length".into());
    }
    let mut payload = vec![0; encoded.len() / 2];
    faster_hex::hex_decode(encoded, &mut payload)?;
    let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let (marker, policy, version) = mad2_authority::assigned_payload(&payload, plan, domain.as_bytes())
        .ok_or("MAD2 assignment differs from the committed plan")?;
    let consent = manifest.bond_consent_transaction;
    if consent.is_some() && matches!(selection, Ok(None)) {
        return Err("committee bond consents outside the funded profile".into());
    }
    if let Some(tx) = &consent {
        let native = kaspa_consensus_core::tx::Transaction::try_from(tx.clone())?;
        if native.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
            || native.inputs.is_empty()
            || mad2_authority::consent_outpoints(&native.payload).is_none()
        {
            return Err("invalid committee bond consent transaction".into());
        }
    }
    let ready = ready
        && selection.is_ok()
        && profile.is_none_or(|p| p.policy_id == policy && intake_daa < p.service_until_exclusive && consent.is_some());
    let binding = review_class
        .map(|id| -> Result<_, &'static str> {
            let registered = state.class(&id).ok_or("requested binding class is not registered")?;
            state.tir_class_v1(&id).ok_or("requested binding class has no TIR record")?;
            let bound = kaspa_consensus_core::palw_tir_container_v1::palw_tir_bound_container_v1(state, id);
            let signer =
                kaspa_consensus_core::palw_tir_container_v1::palw_tir_container_registrant_v1(state, &id)?.map(|(key, bond)| {
                    let payload = kaspa_hashes::blake2b_512_address_payload(&bond.pubkey);
                    let address = kaspa_addresses::Address::new(
                        params.prefix(),
                        kaspa_addresses::Version::PubKeyHashMlDsa87,
                        &payload.as_bytes(),
                    );
                    serde_json::json!({"outpoint":format!("{}:{}", key.0.transaction_id, key.0.index), "address":address.to_string()})
                });
            let vote_market = state.check_registered_hex64_market(id);
            Ok(serde_json::json!({"registeredHex64MarketEligible":vote_market.is_ok(),
            "registeredHex64MarketError":vote_market.err().map(|e| format!("{e:?}")),
            "legacyMarketRow":state.model_market(&id).is_some(),
            "migrationPending":state.moe3_legacy_market_pending(id), "moe3Exists":state.moe3_market(id).is_some(),
            "class":id,"inventory":registered.artifact_root,"container":bound.map(|row| row.container_root),
            "activeRegistrant":signer}))
        })
        .transpose()?;
    let report = serde_json::json!({"selectedParent":point.block, "daa":point.daa_score, "reviewDaa":intake_daa, "plan":plan,
        "policy":policy, "version":version, "rosterMarker":Hash64::from_bytes(marker), "authorityEnrolled":enrolled,
        "enrolledAuthorityMatchesManifest":authority.as_ref().is_some_and(|a| a.marker == marker && a.policy == policy && a.version == version),
        "consensusParamsId":params.consensus_params_id().to_string(), "consensusScheduleId":params.consensus_schedule_id().to_string(),
        "genesisHash":params.genesis.hash, "bindingReview":binding, "marketAndAuthorityPreflightPassed":ready, "migrationActivationDaa":params.palw_current_protocol_cut(),
        "commonRolesActivationDaa":params.palw_tb1_common_roles_cut(), "initialRecoveryActivationDaa":params.palw_t12_initial_recovery_cut(),
        "fundedGovernanceActive":profile.is_some(), "committeeConsentTransactionPresent":consent.is_some(),
        "enrollmentEligibilityError":eligibility_error,
        "serviceUntilExclusive":profile.map(|p| p.service_until_exclusive), "evidenceWindowDaa":profile.map(|p| p.evidence_window_daa),
        "commonAdmissionActive":common_active, "marketMigrationActive":migrate,
        "coinbaseSpendMaturityDaa":params.coinbase_spend_maturity(), "genesisMarkets":genesis_rows, "payloadBytes":payload.len()});
    Ok(EnrollmentReview { report, payload, enrollment_ready: ready, bond_consent: consent })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        config::params::{OverrideParams, palw_t12_shipped_params},
        palw_gc2::capacity_v1::CapacityAnchorV1,
        palw_tb1::mad2_first::FirstEnrollmentV1,
    };

    #[test]
    fn first_enrollment_requires_selected_history_before_packet_or_consent_preparation() {
        let overrides: OverrideParams =
            serde_json::from_slice(include_bytes!("../tests/fixtures/testnet12-paid-review-only.json")).unwrap();
        let prior = palw_t12_shipped_params().override_params(overrides).unwrap();
        let old_end = prior.public_model_profile_at(100_000).unwrap().service_until_exclusive;
        let activation = old_end + 100;
        let anchor = CapacityAnchorV1 {
            block: Hash64::from_u64_word(1),
            daa_score: activation - 1,
            blue_score: activation - 2,
            palw_state: Hash64::from_u64_word(2),
        };
        let first = FirstEnrollmentV1::new(&prior, activation, anchor).unwrap();
        let mut params = prior;
        params.install_mad2_first_activation(first).unwrap();

        let state = PalwChainStateV2::genesis();
        let missing_manifest = Path::new("unused-committee-manifest.json");
        let before = service::review(&params, &state, activation - 1, missing_manifest).unwrap_err();
        assert_eq!(before.to_string(), "committee already enrolled or service term expired");

        let expected = enrollment_profile(&params, &state, activation).unwrap_err();
        let signed = check_signed_enrollment(&params, &state, activation, &[], |_| {
            panic!("an unverified enrollment boundary must prevent collateral reads")
        });
        assert_eq!(signed.unwrap_err().to_string(), expected);
        assert_eq!(service::review(&params, &state, activation, missing_manifest).unwrap_err().to_string(), expected);
        let payload = service::payload(&params, &state, activation, missing_manifest, missing_manifest);
        assert_eq!(payload.unwrap_err().to_string(), expected);
        let signature = service::sign(&params, &state, activation, missing_manifest, 0, Hash64::default(), missing_manifest);
        assert_eq!(signature.err().unwrap().to_string(), expected);
    }
}
