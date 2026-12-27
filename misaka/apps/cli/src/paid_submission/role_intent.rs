use super::*;
use kaspa_consensus_core::{
    config::Config,
    palw_state_v2::PalwBondKeyV2,
    palw_tb1::common_role::intent::{self, Statement},
};
use misaka_cli::paid_hex64;
use misaka_palw_remote::tb1_exposure::common_keys::intent as signers;
use std::io::Write;

fn report(s: &Statement) -> serde_json::Value {
    serde_json::json!({"intent":s.id(),"network":s.network,"round":s.round,"policy":s.terms.policy_root(),
        "rule":s.terms.next_schedule,"bond":s.participant.bond,"operator":s.participant.operator,"keys":s.keys,
        "serviceFromDaa":s.terms.service_from_daa,"serviceUntilExclusive":s.terms.service_until_exclusive,
        "evidenceUntilExclusive":s.terms.evidence_until_exclusive,"exposureSompi":s.terms.exposure_sompi,
        "maxCandidates":s.terms.max_candidates})
}

fn request(path: &Path) -> Result<Vec<u8>, CliError> {
    paid_hex64::read(path, intent::REQUEST_LEN).map_err(error)
}

pub async fn status(ctx: &Ctx, pinned: Hash64, round: Hash64) -> CliResult {
    let node = wallet::connect(ctx).await?;
    let (view, _) = selected_carriage(&node, pinned).await?;
    let status = intent::status(&view.state, round).map_err(error)?;
    println!("{}", serde_json::json!({"pinnedBlock":pinned,"status":status}));
    Ok(())
}

pub fn review(path: &Path) -> CliResult {
    let s = Statement::request(&request(path)?).map_err(error)?;
    println!("{}", report(&s));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn prove(
    ctx: &Ctx,
    pinned: Hash64,
    round: Hash64,
    terms: &Path,
    bond: &Path,
    operator: &Path,
    custody: &Path,
    output: &Path,
) -> CliResult {
    let node = wallet::connect(ctx).await?;
    let (view, head) = selected_carriage(&node, pinned).await?;
    let terms = serde_json::from_slice(&paid_hex64::read(terms, 4096).map_err(error)?).map_err(error)?;
    let bond = serde_json::from_slice(&paid_hex64::read(bond, 1024).map_err(error)?).map_err(error)?;
    if worker_sink(&node).await? != pinned {
        return Err(error("ROLE intent tip changed"));
    }
    let bytes = signers::request(&node.params, &view.state, (head.blue_score, head.daa_score), round, terms, bond, operator, custody)
        .map_err(error)?;
    if worker_sink(&node).await? != pinned {
        return Err(error("ROLE intent tip changed"));
    }
    persist_new(output, |file| file.write_all(&bytes).map_err(error))?;
    review(output)
}

#[allow(clippy::too_many_arguments)]
pub async fn fund(
    ctx: &Ctx,
    pinned: Hash64,
    path: &Path,
    approved: Hash64,
    withdraw: bool,
    owner: &Path,
    journal: &Path,
    funding: &Path,
    output: &Path,
) -> CliResult {
    let bytes = request(path)?;
    let s = Statement::request(&bytes).map_err(error)?;
    if s.id() != approved {
        return Err(error("ROLE intent differs from approved request"));
    }
    let node = wallet::connect(ctx).await?;
    let (view, head) = selected_carriage(&node, pinned).await?;
    let input = spendable_fee_input(&node, funding).await?;
    if view.state.bond(&PalwBondKeyV2(input.point)).is_some() {
        return Err(error("bond cannot fund ROLE intent"));
    }
    let clock = paid_hex64::candidate_clock(&node.client, &node.params, &head, &input).await.map_err(error)?;
    s.review(&node.params, &view.state, clock.0, clock.1, withdraw).map_err(error)?;
    let mut sizing = s.message(withdraw);
    sizing.resize(if withdraw { intent::WITHDRAW_LEN } else { intent::JOIN_LEN }, 0);
    let (prepared, _) = input.prepare_holder_payment_with_quote(&Config::new(node.params.clone()), sizing).map_err(error)?;
    let entry = kaspa_consensus_core::tx::UtxoEntry::new(
        input.output.value,
        input.output.script_public_key.clone(),
        input.accepting_daa,
        false,
    );
    kaspa_consensus_core::palw_tb1::common_role::funded::check_payment(
        &node.params,
        clock.1,
        prepared.unsigned_transaction(),
        &entry,
        false,
    )
    .map_err(error)?;
    if worker_sink(&node).await? != pinned {
        return Err(error("ROLE intent tip changed before owner signature"));
    }
    let payload = signers::authorize(&node.params, &view.state, clock, &bytes, approved, withdraw, owner, journal).map_err(error)?;
    let mut data = report(&s);
    data["withdraw"] = serde_json::json!(withdraw);
    save_tb1_control(&node, &view, pinned, data, payload, input, Some((&head, clock)), output).await
}

/// Local setup only. The native worker rechecks elected history and both
/// existing mandates before committing each individual paid application.
pub fn enrollment(path: &Path, duty_path: &Path, sign: Option<(Hash64, &str, &Path, &Path)>) -> CliResult {
    use libcrux_ml_dsa::ml_dsa_87;
    use misaka_palw_remote::tb1_exposure::{
        common_keys::read_operator_seed,
        resident_authority::{duty_keys::SignedDutyKeyPolicyV1, enrollment::Mandate},
    };
    let grant: Mandate = serde_json::from_slice(&paid_hex64::read(path, 65536).map_err(error)?).map_err(error)?;
    let duty: SignedDutyKeyPolicyV1 = serde_json::from_slice(&paid_hex64::read(duty_path, 65536).map_err(error)?).map_err(error)?;
    duty.verify().map_err(error)?;
    grant.scope(&duty.terms).map_err(error)?;
    let id = grant.id().map_err(error)?;
    if let Some((approved, role, seed, output)) = sign {
        if approved != id {
            return Err(error("reviewed ROLE enrollment changed before approval"));
        }
        let pair = ml_dsa_87::generate_key_pair(read_operator_seed(seed).map_err(error)?);
        let bytes = grant.approve(approved, role, &pair).map_err(error)?;
        grant.verify(role, &bytes).map_err(error)?;
        persist_new(output, |file| file.write_all(&bytes).map_err(error))?;
        println!("{}", serde_json::json!({"approval":id,"role":role,"output":output}));
    } else {
        let count = u64::from(grant.last_successor - grant.first_successor + 1);
        println!(
            "{}",
            serde_json::json!({"approval":id,"mandate":grant,"duty":duty.terms,
            "maximumJoinFeesSompi":count*grant.maximum_fee_per_join_sompi,
            "keyInputsReservedForPolicyLifetime":true,"fundingChecked":false,
            "localStandby":{"argument":format!("--palw-tb1-standby={id}@<absolute-original-directory>"),
                "requiresExistingExclusiveLease":true,"sameLocalCustodyOnly":true,"resumesAllHolderDuties":true,
                "inhibitBeforeTakeover":"holder-standby.stop","operatorReplacement":false},
            "signedKeyRelayEnabled":grant.relay_key_fee_cap_sompi.is_some(),
            "signedKeyRelay":grant.relay_key_fee_cap_sompi.map(|cap|serde_json::json!({
                "recoverFromAcceptedPool":grant.recover_pooled_key,
                "requiresOutboxDelivery":!grant.recover_pooled_key,
                "maximumFeePerKeySompi":cap,"primaryAttempts":3,"relayAttempts":2,
                "modeFile":"role-key-relay-v1.json","mode":{"approval":id},"separateRelayJournal":true
            }))})
        );
    }
    Ok(())
}
