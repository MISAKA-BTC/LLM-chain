//! Review the selected model committee and genesis markets before preparing an admission carrier.
use crate::paid_hex64::read;
use kaspa_consensus_core::{Hash64, config::params::Params, palw_state_v2::PalwChainStateV2};
use serde::Deserialize;
use std::{error::Error, path::Path};

pub struct EnrollmentReview {
    pub report: serde_json::Value,
    pub payload: Vec<u8>,
    pub enrollment_ready: bool,
}

pub fn review(
    params: &Params, state: &PalwChainStateV2, manifest: &Path, review_class: Option<Hash64>,
) -> Result<EnrollmentReview, Box<dyn Error>> {
    let daa = state.last_point().ok_or("missing selected parent")?.daa_score;
    review_at(params, state, daa, manifest, review_class)
}

fn genesis_market_review(
    params: &Params, state: &PalwChainStateV2, intake_daa: u64,
) -> Result<(bool, Vec<serde_json::Value>), Box<dyn Error>> {
    let mut genesis_rows = Vec::new();
    let common_active = params.palw_common_admission_active_at(intake_daa);
    let migrate = params.palw_current_protocol_active_at(intake_daa);
    let mut ready = state.mad2_admission_authority().is_none() && common_active && migrate;
    if common_active {
        use kaspa_consensus_core::{palw_mode_v2::PalwConsensusMode, palw_state_v2::PalwConsensusObjectV2 as Object};
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err("missing genesis manifest".into()); };
        for object in &bundle.genesis_objects {
            match object {
                Object::ClassRegistered { class_id, artifact_root, .. }
                | Object::ClassRegisteredTirV1 { class_id, artifact_root, .. }
                | Object::ClassRegisteredGenV1 { class_id, artifact_root, .. } => {
                    let eligibility = state.check_admission_genesis_market(*class_id, *artifact_root, migrate);
                    ready &= eligibility.is_ok();
                    genesis_rows.push(serde_json::json!({
                        "model":class_id, "artifact":artifact_root, "wholeMarket":state.model_market(class_id),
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

/// Reopen the signed enrollment against the same chain rules used before funding.
pub fn check_signed_enrollment(
    params: &Params, state: &PalwChainStateV2, daa: u64, transactions: &[kaspa_consensus_core::tx::Transaction],
) -> Result<(), Box<dyn Error>> {
    let plan = params.palw_mad2_plan_at(daa).ok_or("MAD2 plan is inactive")?;
    let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
        params.net.to_string().as_bytes(), Some(params.genesis.hash),
    );
    if transactions.len() != 1 || !genesis_market_review(params, state, daa)?.0 {
        return Err("committee enrollment requires eligible genesis markets and an unregistered authority".into());
    }
    kaspa_consensus_core::palw_tb1::mad2_authority::assigned_enrollment(transactions, plan, network.as_bytes())
        .ok_or("signed MAD2 enrollment differs from the selected plan")?;
    Ok(())
}

pub fn review_at(
    params: &Params, state: &PalwChainStateV2, intake_daa: u64, manifest: &Path, review_class: Option<Hash64>,
) -> Result<EnrollmentReview, Box<dyn Error>> {
    use kaspa_consensus_core::{palw_attempt_v2::palw_network_domain_v2_for, palw_tb1::mad2_authority};
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct PublicCommittee {
        network: String,
        plan_id: Hash64,
        mad2_enrollment_payload_hex: String,
    }

    let point = state.last_point().ok_or("missing selected parent")?;
    let plan = params.palw_mad2_plan_at(intake_daa).ok_or("MAD2 plan is inactive")?;
    let authority = state.mad2_admission_authority();
    let enrolled = authority.is_some();
    let common_active = params.palw_common_admission_active_at(intake_daa);
    let migrate = params.palw_current_protocol_active_at(intake_daa);
    let (ready, genesis_rows) = genesis_market_review(params, state, intake_daa)?;
    let manifest: PublicCommittee = serde_json::from_slice(&read(manifest, 256 << 10)?)?;
    if manifest.network != "testnet-12" || manifest.plan_id != plan {
        return Err("public committee manifest differs from selected testnet-12 plan".into());
    }
    let encoded = manifest.mad2_enrollment_payload_hex.as_bytes();
    if !encoded.len().is_multiple_of(2) { return Err("invalid enrollment hex length".into()); }
    let mut payload = vec![0; encoded.len() / 2];
    faster_hex::hex_decode(encoded, &mut payload)?;
    let domain = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let (marker, policy, version) = mad2_authority::assigned_payload(&payload, plan, domain.as_bytes())
        .ok_or("MAD2 assignment differs from the committed plan")?;
    let binding = review_class.map(|id| -> Result<_, &'static str> {
        let registered = state.class(&id).ok_or("requested binding class is not registered")?;
        state.tir_class_v1(&id).ok_or("requested binding class has no TIR record")?;
        let bound = kaspa_consensus_core::palw_tir_container_v1::palw_tir_bound_container_v1(state, id);
        let signer = kaspa_consensus_core::palw_tir_container_v1::palw_tir_container_registrant_v1(state, &id)?
            .map(|(key, bond)| {
                let payload = kaspa_hashes::blake2b_512_address_payload(&bond.pubkey);
                let address = kaspa_addresses::Address::new(params.prefix(), kaspa_addresses::Version::PubKeyHashMlDsa87, &payload.as_bytes());
                serde_json::json!({"outpoint":format!("{}:{}", key.0.transaction_id, key.0.index), "address":address.to_string()})
            });
        let vote_market = state.check_registered_hex64_market(id);
        Ok(serde_json::json!({"registeredHex64MarketEligible":vote_market.is_ok(),
            "registeredHex64MarketError":vote_market.err().map(|e| format!("{e:?}")),
            "legacyMarketRow":state.model_market(&id).is_some(),
            "migrationPending":state.moe3_legacy_market_pending(id), "moe3Exists":state.moe3_market(id).is_some(),
            "class":id,"inventory":registered.artifact_root,"container":bound.map(|row| row.container_root),
            "activeRegistrant":signer}))
    }).transpose()?;
    let report = serde_json::json!({"selectedParent":point.block, "daa":point.daa_score, "reviewDaa":intake_daa, "plan":plan,
        "policy":policy, "version":version, "rosterMarker":Hash64::from_bytes(marker), "authorityEnrolled":enrolled,
        "enrolledAuthorityMatchesManifest":authority.as_ref().is_some_and(|a| a.marker == marker && a.policy == policy && a.version == version),
        "consensusParamsId":params.consensus_params_id().to_string(), "consensusScheduleId":params.consensus_schedule_id().to_string(),
        "genesisHash":params.genesis.hash, "bindingReview":binding, "marketAndAuthorityPreflightPassed":ready, "migrationActivationDaa":params.palw_current_protocol_cut(),
        "commonRolesActivationDaa":params.palw_tb1_common_roles_cut(), "initialRecoveryActivationDaa":params.palw_t12_initial_recovery_cut(),
        "commonAdmissionActive":common_active, "marketMigrationActive":migrate,
        "coinbaseSpendMaturityDaa":params.coinbase_spend_maturity(), "genesisMarkets":genesis_rows, "payloadBytes":payload.len()});
    Ok(EnrollmentReview { report, payload, enrollment_ready: ready })
}
