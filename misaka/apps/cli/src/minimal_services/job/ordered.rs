//! Optional resident Job ordering. Both the offer inspection and the prior
//! Final are pinned to the candidate parent. No inference from local files,
//! a prior generation, an elapsed deadline or an award.
use super::{CliError, Hash64, JobOfferV1, MAX_BODY_BYTES, NodeView, Path, Value, decode, fail};
use kaspa_consensus_core::palw_fast_final600::cycle::CycleLeaseV1;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Previous {
    offer: Hash64,
    job: Hash64,
    claim: Hash64,
    final_block: Hash64,
    final_receipt: Hash64,
    assignment: Hash64,
    sequence: u64,
    rounds: [Hash64; 2],
    next_rounds: [Hash64; 2],
}

pub(super) fn open(path: Option<&Path>, pin: Option<Hash64>, next: &JobOfferV1) -> Result<Option<Box<JobOfferV1>>, CliError> {
    let (path, pin) = match (path, pin) {
        (None, None) => return Ok(None),
        (Some(path), Some(id)) => (path, id),
        _ => return Err(fail("ordered Job requires the original offer and its immutable ID")),
    };
    let bytes = crate::natural_target::read_bounded(path, MAX_BODY_BYTES)?;
    let first: Box<JobOfferV1> = Box::new(decode(&bytes)?);
    if first.version != 2
        || first.review.is_none()
        || pin == Hash64::default()
        || first.id() != pin
        || first.network != next.network
        || first.profile != next.profile
        || first.job.id() == next.job.id()
        || first.source_anchor == next.source_anchor
        || first.cycle_sequence >= next.cycle_sequence
    {
        return Err(fail("ordered Jobs require distinct v2 offers and a later cycle on the same network and profile"));
    }
    Ok(Some(first))
}

fn id(value: &Value) -> Result<Hash64, CliError> {
    value
        .as_str()
        .and_then(|raw| raw.parse::<Hash64>().ok())
        .filter(|h| *h != Hash64::default())
        .ok_or_else(|| fail("missing nonzero resident Job identity"))
}

fn pair(value: &Value) -> Result<[Hash64; 2], CliError> {
    let Some([exec, panel]) = value.as_array().map(Vec::as_slice) else { return Err(fail("missing EXEC/PANEL pair")) };
    let ids = [id(exec)?, id(panel)?];
    if ids[0] == ids[1] {
        return Err(fail("reused EXEC and PANEL round"));
    }
    Ok(ids)
}

// The inputs here are SDK-verified responses. accepted() reads the state
// committed by the candidate parent, while intake() checks the next free
// cycle in its selected post-state. Both must name the same import.
fn selected(first: &Value, intake: &Value, tip: Hash64, sequence: u64, next: u64) -> Result<Previous, CliError> {
    let assignment = id(&first["roleAssignment"])?;
    if first["committingBlock"] != tip.to_string()
        || intake["selectedBlock"] != tip.to_string()
        || first["importEpoch"].as_str().is_none()
        || first["importEpoch"] != intake["importEpoch"]
        || first["leaseVersion"] != CycleLeaseV1::RESIDENT
        || intake["leaseVersion"] != CycleLeaseV1::RESIDENT
        || first["roleEpoch"] != "1"
        || intake["roleEpoch"] != "1"
        || id(&intake["roleAssignment"])? != assignment
        || first["sequence"] != sequence.to_string()
        || intake["sequence"] != next.to_string()
        || sequence >= next
        || id(&first["ready"])? == id(&intake["ready"])?
    {
        return Err(fail("different selected parent, import, initial committee or independent Job intake"));
    }
    let rounds = pair(&first["rounds"])?;
    let next_rounds = pair(&intake["rounds"])?;
    if next_rounds.iter().any(|round| rounds.contains(round)) {
        return Err(fail("second Job reuses an earlier EXEC or PANEL round"));
    }
    let phase = &first["phase"];
    let duty = &first["duty"];
    let claim = id(&phase["claim"])?;
    let offer = id(&first["offer"])?;
    let job = id(&first["job"])?;
    if phase["kind"] != "exec-bound"
        || id(&duty["claim"])? != claim
        || id(&duty["offer"])? != offer
        || id(&duty["job"])? != job
        || duty["g14"]["approvalRecorded"] != true
        || duty.get("failure").is_none_or(|v| !v.is_null())
        || duty.get("workFault").is_none_or(|v| !v.is_null())
    {
        return Err(fail("first Job has no matching successful selected G14 duty"));
    }
    id(&duty["g14"]["statement"])?;
    id(&duty["approval"])?;
    Ok(Previous {
        offer,
        job,
        claim,
        final_block: id(&duty["finalBlock"])?,
        final_receipt: id(&phase["historicalFinal"])?,
        assignment,
        sequence,
        rounds,
        next_rounds,
    })
}

pub(super) async fn observe(
    node: &NodeView,
    previous: Option<&JobOfferV1>,
    next: &JobOfferV1,
    observation: &Value,
) -> Result<Option<Previous>, CliError> {
    let Some(first) = previous else { return Ok(None) };
    let intake = observation.get("residentIntake").ok_or_else(|| fail("ordered Job requires a live resident intake"))?;
    let tip = next.source_anchor;
    let receipt = misaka_palw_sdk::resident_job::accepted(&node.client, &node.params, tip, first).await.map_err(fail)?;
    let result = selected(&receipt, intake, tip, first.cycle_sequence, next.cycle_sequence)?;
    if result.offer != first.id()
        || result.job != first.job.id()
        || id(&receipt["lease"])? != first.lease
        || id(&intake["lease"])? != next.lease
    {
        return Err(fail("selected Job was substituted after review"));
    }
    Ok(Some(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    #[test]
    fn ordering_is_opt_in_and_needs_both_an_offer_and_its_pin() {
        use clap::Parser;
        let tip = h(1).to_string();
        let pin = h(2).to_string();
        let args = [
            "misaka",
            "palw",
            "sign-review-job",
            "--pinned-block",
            &tip,
            "--offer",
            "next",
            "--owner-key-file",
            "owner",
            "--reward-key-file",
            "reward",
            "--payer-key-file",
            "payer",
            "--fee-input",
            "point",
            "--max-fee",
            "1",
            "--out",
            "packet",
        ];
        let accepts = |extra: &[&str]| crate::Cli::try_parse_from(args.iter().copied().chain(extra.iter().copied())).is_ok();
        assert!(accepts(&[]));
        assert!(accepts(&["--after-selected-offer", "first", "--after-selected-id", &pin]));
        assert!(!accepts(&["--after-selected-offer", "first"]));
        assert!(!accepts(&["--after-selected-id", &pin]));
    }

    fn evidence() -> (Value, Value) {
        let first = json!({
            "committingBlock":h(1), "importEpoch":"0", "roleAssignment":h(2), "roleEpoch":"1",
            "leaseVersion":CycleLeaseV1::RESIDENT, "sequence":"4", "ready":h(3), "rounds":[h(4),h(5)],
            "offer":h(6), "job":h(7), "phase":{"kind":"exec-bound","claim":h(8),"historicalFinal":h(9)},
            "duty":{"offer":h(6),"job":h(7),"claim":h(8),"finalBlock":h(10),"approval":h(11),
                    "g14":{"approvalRecorded":true,"statement":h(12)},"failure":null,"workFault":null,
                    "waitReason":"public-window"}
        });
        let intake = json!({
            "selectedBlock":h(1),"importEpoch":"0","roleAssignment":h(2),"roleEpoch":"1",
            "leaseVersion":CycleLeaseV1::RESIDENT,"sequence":"7","ready":h(13),"rounds":[h(14),h(15)]
        });
        (first, intake)
    }

    #[test]
    fn same_term_admits_later_ready_without_waiting_for_award_or_next_committee() {
        let (first, intake) = evidence();
        let prior = selected(&first, &intake, h(1), 4, 7).unwrap();
        assert_eq!(prior.final_block, h(10));
        assert_eq!(prior.rounds, [h(4), h(5)]);
        assert_eq!(prior.next_rounds, [h(14), h(15)]);
        assert!(selected(&first, &intake, h(9), 4, 7).is_err());
        assert!(selected(&first, &intake, h(1), 4, 4).is_err());
        for (key, value) in [
            ("selectedBlock", json!(h(50))),
            ("roleEpoch", json!("2")),
            ("importEpoch", json!("1")),
            ("roleAssignment", json!(h(42))),
            ("ready", json!(h(3))),
            ("sequence", json!("8")),
            ("leaseVersion", json!(CycleLeaseV1::CERTIFIED_SUCCESSOR)),
            ("rounds", json!([h(5), h(16)])),
            ("rounds", json!([h(17), h(4)])),
            ("rounds", json!([h(18), h(18)])),
            ("rounds", json!([h(18)])),
        ] {
            let mut other = intake.clone();
            other[key] = value;
            assert!(selected(&first, &other, h(1), 4, 7).is_err(), "{key}");
        }
    }

    #[test]
    fn reservation_or_missing_or_conflicting_final_never_admits_a_second_job() {
        let (first, intake) = evidence();
        for (pointer, value) in [
            ("/phase/kind", json!("queued")),
            ("/phase/claim", json!(h(99))),
            ("/phase/historicalFinal", Value::Null),
            ("/duty/claim", json!(h(1))),
            ("/duty/job", json!(h(99))),
            ("/duty/offer", json!(h(99))),
            ("/duty/finalBlock", Value::Null),
            ("/duty/approval", Value::Null),
            ("/duty/failure", json!(h(99))),
            ("/duty/workFault", json!(h(99))),
            ("/duty/g14/statement", json!(h(0))),
            ("/duty/g14/approvalRecorded", json!(false)),
            ("/roleEpoch", json!("2")),
            ("/ready", Value::Null),
            ("/importEpoch", Value::Null),
        ] {
            let mut other = first.clone();
            *other.pointer_mut(pointer).unwrap() = value;
            assert!(selected(&other, &intake, h(1), 4, 7).is_err(), "{pointer}");
        }
    }

    #[test]
    fn retained_binding_cannot_drop_ordering_or_change_the_reviewed_round() {
        use super::super::FundingTerms;
        let (first, intake) = evidence();
        let prior = selected(&first, &intake, h(1), 4, 7).unwrap();
        let binding = |previous| {
            serde_json::to_vec(&FundingTerms::Ordered { terms: 7_u64, after_selected: previous, reinvestment: None }).unwrap()
        };
        let ordered = binding(prior);
        assert_ne!(ordered, serde_json::to_vec(&FundingTerms::Ordinary(7_u64)).unwrap());
        let mut changed = prior;
        changed.next_rounds[1] = h(65);
        assert_ne!(ordered, binding(changed));
        changed = prior;
        changed.claim = h(88);
        assert_ne!(ordered, binding(changed));
    }
}
