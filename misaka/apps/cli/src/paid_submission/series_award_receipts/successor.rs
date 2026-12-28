//! A checked direct service spend may nominate a Job outside the local
//! series. Read that exact offer at the payment tip's committed parent.
//! Never infer a later phase from payment acceptance or another pooled share.
use super::{CliError, CliResult, Hash64, Value, error, json, selected_carriage, wallet};
use kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1;

// Clear any earlier projection before checking the current payment. A
// missing op243 parent cannot withdraw an independently verified spend.
fn prepare(report: &mut Value) -> Option<Hash64> {
    if report["status"] != "observed" { return None; }
    report["successorCut"] = Value::Null;
    let mut direct = false;
    for payment in report["verifiedPayments"].as_array_mut()? {
        let spend = &mut payment["directSpend"];
        if !spend.is_null() {
            spend["successorObservation"] = Value::Null;
            direct = true;
        }
    }
    let block = report["selectedBlock"].as_str()?.parse::<Hash64>().ok()?;
    (direct && block != Hash64::default() && report["selectedBlock"] == json!(block)).then_some(block)
}

fn same_cut(report: &Value, tip: Hash64, epoch: u64, generation: u64, daa: u64) -> bool {
    report["status"] == "observed" && tip != Hash64::default()
        && super::payments::same_cut(report, tip, Some(epoch), Some(generation), Some(daa))
}

// Use at most one extra committed state for the entire batch. The award
// cut is reusable only if it is the very same payment publication. The
// caller rechecks the selected award header and live payment afterwards.
pub(super) async fn attach(
    node: &wallet::NodeView, report: &mut Value, award: &PalwStateCarriageVerifiedV1,
    tip: Hash64, tip_daa: u64, import: Option<u64>, generation: Option<u64>,
) -> CliResult {
    let Some(block) = prepare(report) else { return Ok(()) };
    let Some((epoch, version)) = import.zip(generation) else { return Ok(()) };
    if block == tip {
        return project(report, award, tip, epoch, version, tip_daa);
    }
    let Ok(now) = misaka_palw_sdk::resident_job::live_publication(&node.client, &node.params, block).await else {
        return Ok(());
    };
    let Some((generation, daa)) = now.virtual_generation().zip(now.selected_daa()) else { return Ok(()) };
    if now.import_epoch() != Some(epoch) || daa < tip_daa || !same_cut(report, block, epoch, generation, daa) {
        return Ok(());
    }
    let Ok((view, header)) = selected_carriage(node, block).await else { return Ok(()) };
    // The parent of a later selected child cannot predate the award
    // child itself, including when the two cuts are adjacent.
    if header.daa_score != daa || view.parent_daa < tip_daa {
        return Ok(());
    }
    project(report, &view, block, epoch, generation, daa)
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

fn project(
    report: &mut Value, view: &PalwStateCarriageVerifiedV1, tip: Hash64,
    epoch: u64, generation: u64, daa: u64,
) -> CliResult {
    if !same_cut(report, tip, epoch, generation, daa) || view.parent_daa > daa {
        return Ok(());
    }
    // Do not conflate this authenticated parent root with the UTXO
    // publication's nativePostStateRoot, even if their child is the same.
    report["successorCut"] = json!({
        "committingBlock":tip,"selectedDaa":daa.to_string(),
        "observedParent":view.parent,"observedParentDaa":view.parent_daa.to_string(),
        "committedRoot":view.committed_root,"stateRoot":view.state_root,
        "importEpoch":epoch.to_string(),"virtualGeneration":generation.to_string(),
    });
    let Some(payments) = report["verifiedPayments"].as_array_mut() else { return Ok(()) };
    for payment in payments {
        let spend = &mut payment["directSpend"];
        if spend.is_null() { continue; }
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
        let report = json!({"status":"observed", "selectedBlock":h(10), "selectedDaa":"11", "importEpoch":"2", "virtualGeneration":"3"});
        for (field, value) in [
            ("selectedBlock", json!(h(10).to_string().to_uppercase())),
            ("selectedBlock", json!(Hash64::default())), ("selectedBlock", json!("unknown")),
            ("virtualGeneration", json!("03")), ("virtualGeneration", json!("18446744073709551616")),
            ("selectedDaa", json!("011")), ("selectedDaa", Value::Null),
            ("virtualGeneration", json!(3)), ("virtualGeneration", Value::Null),
        ] {
            let mut changed = report.clone();
            changed[field] = value;
            assert!(!same_cut(&changed, h(10), 2, 3, 11));
            assert!(!same_cut(&changed, h(1), 2, 3, 11));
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
        let mut report = json!({"status":"observed","selectedBlock":h(1),"selectedDaa":"10","importEpoch":"2",
            "virtualGeneration":"9007199254740993","verifiedPayments":[
                {"directSpend":{"offer":h(4),"successorObservation":{"phase":{"claim":h(5)}}}},
                {"directSpend":null}]});
        let generation = 9_007_199_254_740_993;
        assert!(same_cut(&report, h(1), 2, generation, 10));
        assert!(!same_cut(&report, h(1), 2, generation - 1, 10));
        assert!(!same_cut(&report, h(1), 3, generation, 10));
        assert!(!same_cut(&report, h(9), 2, generation, 10));
        assert!(!same_cut(&report, h(1), 2, generation, 9));
        let view = PalwStateCarriageVerifiedV1 {
            state: kaspa_consensus_core::palw_state_v2::PalwChainStateV2::genesis(),
            carriage:vec![], state_root:h(6), committed_root:h(7), parent:h(8), parent_daa:9,
        };
        for (epoch, version) in [(Some(2), Some(generation)), (Some(2),None), (None,None)] {
            let direct = &mut report["verifiedPayments"][0]["directSpend"];
            direct["successorObservation"] = json!({"phase":{"claim":h(5)}});
            assert_eq!(prepare(&mut report), Some(h(1)));
            if let Some((epoch, version)) = epoch.zip(version) {
                project(&mut report, &view, h(1), epoch, version, 10).unwrap();
            }
            assert_eq!(report["successorCut"].is_null(), version.is_none());
            let direct = &report["verifiedPayments"][0]["directSpend"];
            assert!(direct["successorObservation"].is_null());
            assert_eq!(direct["offer"], json!(h(4)));
            assert!(report["verifiedPayments"][1]["directSpend"].is_null());
        }
    }

    #[test]
    fn newer_payment_uses_only_its_own_committed_parent_even_without_a_visible_offer() {
        let view = PalwStateCarriageVerifiedV1 {
            state: kaspa_consensus_core::palw_state_v2::PalwChainStateV2::genesis(),
            carriage:vec![], state_root:h(6), committed_root:h(7), parent:h(8), parent_daa:9,
        };
        let mut report = json!({"status":"observed","selectedBlock":h(2),"selectedDaa":"10","importEpoch":"3",
            "virtualGeneration":"4","nativePostStateRoot":h(11),
            "verifiedPayments":[{"directSpend":{"offer":h(4)}},{"directSpend":{"offer":h(5)}}]});
        assert_eq!(prepare(&mut report), Some(h(2)));
        for (tip, epoch, generation, daa) in [(h(1),3,4,10),(h(2),2,4,10),(h(2),3,5,10),(h(2),3,4,9)] {
            project(&mut report, &view, tip, epoch, generation, daa).unwrap();
            assert!(report["successorCut"].is_null());
        }
        project(&mut report, &view, h(2), 3, 4, 10).unwrap();
        assert_eq!(report["successorCut"], json!({"committingBlock":h(2),"selectedDaa":"10",
            "observedParent":h(8),"observedParentDaa":"9","committedRoot":h(7),"stateRoot":h(6),
            "importEpoch":"3","virtualGeneration":"4"}));
        assert_eq!(report["nativePostStateRoot"], json!(h(11)));
        for payment in report["verifiedPayments"].as_array().unwrap() {
            assert_eq!(payment["directSpend"].get("successorObservation"), Some(&Value::Null));
        }
        report["selectedBlock"] = Value::Null;
        assert_eq!(prepare(&mut report), None);
        assert!(report["successorCut"].is_null());
        report["selectedBlock"] = json!(h(2));
        report["verifiedPayments"] = json!([{"directSpend":null}]);
        assert_eq!(prepare(&mut report), None);
    }
}
