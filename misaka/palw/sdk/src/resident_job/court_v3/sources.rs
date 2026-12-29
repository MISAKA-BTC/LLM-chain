//! Signed source inventory at the selected failure cut. A later lock
//! can resolve more duties, but cannot reclassify the original sources.
use super::*;
use kaspa_consensus_core::palw_gc2::court_v3::{
    FailureRecord,
    settlement::{Asset, Plan, Source},
};
use std::collections::BTreeSet;

pub(super) fn project(
    plan: &Plan,
    original: &[Source],
    failure: FailureRecord,
    booked: Option<&BTreeSet<Hash64>>,
) -> io::Result<Value> {
    if failure.lock == Some(failure.fixed)
        && (failure.pending_at_cut != failure.inconclusive_at_lock || failure.native_fees_after_cut != 0)
    {
        return Err(bad("simultaneous Court cuts differ on unresolved duties or subsequent fees"));
    }
    let mut rows = Vec::new();
    let mut counts = [0usize; 6];
    let mut total = 0;
    for s in plan.pending_sources(original, failure.terminal, booked)? {
        let (index, kind) = match s.asset {
            Asset::Principal => (0, "principal"),
            Asset::Assignment => (1, "assignment"),
            Asset::Service => (2, "service"),
            Asset::IssuedSuccess => (3, "issuedSuccess"),
            Asset::Unissued => (4, "unissued"),
            Asset::Bond => (5, "bond"),
        };
        counts[index] += 1;
        total += 1usize;
        if rows.len() < DISPLAY {
            rows.push(json!({"source":s.id,"owner":s.owner,"currency":s.currency,"kind":kind,
                "opening":s.opening.to_string(),"cap":s.cap.to_string(),
                "recipient":s.recipient,"refund":s.refund,"burn":s.burn}));
        }
    }
    let reason = match failure.terminal {
        Failure::NotCertified => "notCertified",
        Failure::CertifiedUnsettled => "certifiedUnsettled",
        Failure::Inconclusive => "inconclusive",
    };
    let [principal, assignment, service, issued, unissued, bond] = counts.map(|n| n.to_string());
    Ok(json!({"reason":reason,"fixed":point(failure.fixed),
        "pendingAtCut":failure.pending_at_cut.to_string(),
        "nativeFeesAtCutSompi":failure.native_fees_at_cut.to_string(),
        "nativeFeesAfterCutSompi":failure.native_fees_after_cut.to_string(),
        "sourceCount":original.len().to_string(),"bookedCount":booked.map_or(0,BTreeSet::len).to_string(),
        "pendingCount":total.to_string(),"counts":{"principal":principal,"assignment":assignment,
        "service":service,"issuedSuccess":issued,"unissued":unissued,"bond":bond},"sources":rows}))
}

// The pending projection removes today's booked rows. Preserve the
// original interleaving independently of the optional payout query.
pub(super) fn original_order(
    original: &[Source],
    booked: Option<&BTreeSet<Hash64>>,
    earlier: &BTreeSet<Hash64>,
    locked: bool,
) -> io::Result<Value> {
    let mut rows = Vec::new();
    let mut at = 0usize;
    let mut later = 0usize;
    for source in original {
        let status = if booked.is_some_and(|b| b.contains(&source.id)) {
            if source.asset != Asset::Service {
                return Err(bad("non-service Court deposit"));
            }
            if earlier.contains(&source.id) {
                at += 1;
                "deposited"
            } else {
                later += 1;
                "laterDeposit"
            }
        } else {
            "pending"
        };
        if rows.len() < DISPLAY {
            rows.push(json!({"source":source.id,"status":status}));
        }
    }
    if at != earlier.len() || at + later != booked.map_or(0, BTreeSet::len) || locked && later != 0 {
        return Err(bad("Court source positions disagree with the first failure"));
    }
    Ok(json!({"deposited":at.to_string(),"laterDeposits":later.to_string(),"rows":rows}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_deposits_stay_separate_from_allowances_even_beyond_the_visible_prefix() {
        let h = |n| Hash64::from_bytes([n; 64]);
        let mut original: Vec<_> = (1..=34)
            .map(|n| Source {
                id: h(n),
                owner: h(50),
                currency: h(n),
                asset: Asset::Principal,
                opening: u64::MAX,
                recipient: h(51),
                refund: h(52),
                burn: h(53),
                cap: u64::MAX,
            })
            .collect();
        original[0].asset = Asset::Service;
        original[33].asset = Asset::Unissued;
        original[1].asset = Asset::Service;
        let used = BTreeSet::from([h(1), h(2)]);
        let first = BTreeSet::from([h(2)]);
        let split = original_order(&original, Some(&used), &first, false).unwrap();
        assert_eq!(split["rows"][0]["status"], "laterDeposit");
        assert_eq!(split["rows"][1]["status"], "deposited");
        assert_eq!(split["rows"][2]["status"], "pending");
        assert_eq!(split["rows"].as_array().unwrap().len(), DISPLAY);
        assert!(original_order(&original, Some(&used), &first, true).is_err());
        assert!(original_order(&original, Some(&first), &used, false).is_err());
        original[1].asset = Asset::Principal;
        let plan = Plan { variants: std::array::from_fn(|_| original.clone()) };
        let failure = FailureRecord {
            fixed: CourtPointV3 { block: h(54), daa: 21, ms: 100 },
            terminal: Failure::NotCertified,
            lock: None,
            native_fees_at_cut: 1,
            native_fees_after_cut: 2,
            pending_at_cut: 2,
            inconclusive_at_lock: 0,
            adverse_after_cut: false,
        };
        let v = project(&plan, &original, failure, Some(&BTreeSet::from([h(1)]))).unwrap();
        assert_eq!(v["sources"].as_array().unwrap().len(), DISPLAY);
        assert_eq!(v["sources"][0]["currency"], json!(h(2)));
        assert_eq!(v["sources"][0]["opening"], json!(u64::MAX.to_string()));
        assert_eq!(v["counts"]["unissued"], "1");
        assert_eq!(v["pendingCount"], "33");
        assert_eq!(v["pendingAtCut"], "2");
        assert_eq!(v["bookedCount"], "1");
        let mut simultaneous = FailureRecord { lock: Some(failure.fixed), native_fees_after_cut: 0, ..failure };
        assert!(project(&plan, &original, simultaneous, None).is_err());
        simultaneous.inconclusive_at_lock = simultaneous.pending_at_cut;
        assert!(project(&plan, &original, simultaneous, None).is_ok());
        simultaneous.native_fees_after_cut = 1;
        assert!(project(&plan, &original, simultaneous, None).is_err());
        for wrong in [h(34), h(35)] {
            assert!(project(&plan, &original, failure, Some(&BTreeSet::from([wrong]))).is_err());
        }
        original[33].currency = h(33);
        assert!(project(&plan, &original, failure, None).is_err());
    }
}
