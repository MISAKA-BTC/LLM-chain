//! A checked direct service spend may nominate a Job outside the local
//! series. Read that exact offer from the already verified award parent.
//! Never infer a later phase from payment acceptance or another pooled share.
use super::{CliError, CliResult, Hash64, Value, error, json};
use kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1;

fn same_import(report: &Value, tip: Hash64, epoch: u64, generation: u64) -> bool {
    // A malformed spelling of the same tip must not take the descendant
    // path and bypass the publication comparison.
    let Some(block) = report["selectedBlock"].as_str().and_then(|raw| raw.parse::<Hash64>().ok())
        .filter(|block| *block != Hash64::default() && report["selectedBlock"] == json!(block)) else { return false };
    let Some(version) = report["virtualGeneration"].as_str().and_then(|raw| raw.parse::<u64>().ok())
        .filter(|value| report["virtualGeneration"] == value.to_string()) else { return false };
    report["status"] == "observed"
        && report["importEpoch"] == epoch.to_string()
        && (block != tip || version == generation)
}

fn match_offer(spend: &Value, terms: &Value, class: Hash64, observation: &Value) -> CliResult {
    if spend["successorTerms"] != *terms
        || terms["offer"] != spend["offer"] || terms["job"] != spend["job"]
        || terms["reservation"] != spend["rewardReservation"] || spend["class"] != json!(class)
        || observation["offer"] != spend["offer"] || observation["job"] != terms["staticJobId"]
        || observation["rewardReservation"] != spend["rewardReservation"]
        || observation["acceptedBlock"] != spend["carrierBlock"] || observation["acceptedDaa"] != spend["carrierDaa"]
        || observation["originalDeadlineDaa"] != terms["originalDeadlineDaa"]
        || observation["originalDeadlineMs"] != terms["originalDeadlineMs"]
    {
        return Err(error("service successor differs from the committed Job or its original terms"));
    }
    Ok(())
}

pub(super) fn attach(
    report: &mut Value, view: &PalwStateCarriageVerifiedV1, tip: Hash64,
    import: Option<u64>, generation: Option<u64>,
) -> CliResult {
    let cut = import.zip(generation).filter(|&(epoch, generation)| same_import(report, tip, epoch, generation));
    let Some(payments) = report["verifiedPayments"].as_array_mut() else { return Ok(()) };
    for payment in payments {
        let spend = &mut payment["directSpend"];
        if spend.is_null() { continue; }
        spend["successorObservation"] = Value::Null;
        let Some((epoch, generation)) = cut else { continue };
        let offer = spend["offer"].as_str().and_then(|raw| raw.parse::<Hash64>().ok())
            .ok_or_else(|| error("missing verified successor offer"))?;
        // Payment history may be a descendant of the committed parent.
        // A missing offer there is not evidence of withdrawal or failure.
        let Some(row) = view.state.fast_cycle_offer(offer).map_err(error)? else { continue };
        let terms = kaspa_rpc_core::service_income::progress::successor_terms(&row.offer).map_err(error)?;
        let mut observation = misaka_palw_sdk::resident_job::accepted_in_carriage(
            view, tip, &row.offer, Some(epoch),
        ).map_err(error)?;
        match_offer(spend, &terms, row.offer.job.class_id, &observation)?;
        observation["virtualGeneration"] = json!(generation.to_string());
        spend["successorObservation"] = observation;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u64) -> Hash64 { Hash64::from_u64_word(n) }

    #[test]
    fn malformed_payment_publication_never_qualifies_as_another_selected_tip() {
        let report = json!({"status":"observed", "selectedBlock":h(10), "importEpoch":"2", "virtualGeneration":"3"});
        for (field, value) in [
            ("selectedBlock", json!(h(10).to_string().to_uppercase())),
            ("selectedBlock", json!(Hash64::default())), ("selectedBlock", json!("unknown")),
            ("virtualGeneration", json!("03")), ("virtualGeneration", json!("18446744073709551616")),
            ("virtualGeneration", json!(3)), ("virtualGeneration", Value::Null),
        ] {
            let mut changed = report.clone();
            changed[field] = value;
            assert!(!same_import(&changed, h(10), 2, 4));
            assert!(!same_import(&changed, h(1), 2, 3));
        }
    }

    #[test]
    fn carrier_and_static_job_are_distinct_from_payment_acceptance_and_payload() {
        let terms = json!({"offer":h(1),"job":h(2),"staticJobId":h(3),"reservation":h(4),
            "originalDeadlineDaa":"9007199254740993","originalDeadlineMs":"9007199254740994"});
        let spend = json!({"offer":h(1),"job":h(2),"class":h(5),"rewardReservation":h(4),
            "carrierBlock":h(6),"carrierDaa":"9","acceptingBlock":h(7),"acceptingDaa":"10","successorTerms":terms});
        let observed = json!({"offer":h(1),"job":h(3),"rewardReservation":h(4),"acceptedBlock":h(6),
            "acceptedDaa":"9","originalDeadlineDaa":"9007199254740993","originalDeadlineMs":"9007199254740994",
            "phase":{"kind":"exec-bound","reservation":h(8)}});
        match_offer(&spend, &terms, h(5), &observed).unwrap();
        for (key, wrong) in [("offer", json!(h(2))), ("job",json!(h(2))), ("acceptedBlock", json!(h(7))),
            ("acceptedDaa",json!("10")), ("rewardReservation",json!(h(8))),
            ("originalDeadlineDaa",json!("9007199254740992")), ("originalDeadlineMs",json!("9007199254740995"))] {
            let mut changed = observed.clone();
            changed[key] = wrong;
            assert!(match_offer(&spend, &terms, h(5), &changed).is_err(), "{key}");
        }
        assert!(match_offer(&spend, &terms, h(9), &observed).is_err());
        let mut other = terms.clone();
        other["candidateSnapshot"] = json!(h(11));
        assert!(match_offer(&spend, &other, h(5), &observed).is_err());
    }

    #[test]
    fn successor_never_inherits_a_replaced_generation_or_a_previous_original() {
        let mut report = json!({"status":"observed","selectedBlock":h(1),"importEpoch":"2",
            "virtualGeneration":"9007199254740993","verifiedPayments":[
                {"directSpend":{"offer":h(4),"successorObservation":{"phase":{"claim":h(5)}}}},
                {"directSpend":null}]});
        let generation = 9_007_199_254_740_993;
        assert!(same_import(&report, h(1), 2, generation));
        assert!(!same_import(&report, h(1), 2, generation - 1));
        assert!(!same_import(&report, h(1), 3, generation));
        assert!(same_import(&report, h(9), 2, generation - 1));
        let view = PalwStateCarriageVerifiedV1 {
            state: kaspa_consensus_core::palw_state_v2::PalwChainStateV2::genesis(),
            carriage:vec![], state_root:h(6), committed_root:h(7), parent:h(8), parent_daa:9,
        };
        for (epoch, version) in [(Some(2), Some(generation)), (Some(2),None), (None,None)] {
            let direct = &mut report["verifiedPayments"][0]["directSpend"];
            direct["successorObservation"] = json!({"phase":{"claim":h(5)}});
            attach(&mut report, &view, h(1), epoch, version).unwrap();
            let direct = &report["verifiedPayments"][0]["directSpend"];
            assert!(direct["successorObservation"].is_null());
            assert_eq!(direct["offer"], json!(h(4)));
            assert!(report["verifiedPayments"][1]["directSpend"].is_null());
        }
    }
}
