//! One operator history read for one selected Claim. The existing
//! publication brackets the carriage, including the GC2 protection
//! sample. A missing or changing sample leaves the obligations intact.
use super::*;
use crate::resident_job::{Params, PositionPublication, RpcApi, field, live_publication};
use kaspa_consensus_core::{
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference, palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
};
use kaspa_rpc_core::{
    GetPalwFenceScheduleRequest,
    court_payments::{Observation, Query, VIEW},
};

#[derive(Clone, Copy)]
struct Expected {
    sources: u64,
    credits: u128,
    daa: u64,
    generation: u64,
    epoch: u64,
}

impl Expected {
    fn new(filings: &Value, daa: u64, generation: Option<u64>, epoch: Option<u64>) -> Option<Self> {
        let sources: u64 = field(&filings["caseCount"]).ok()?;
        let totals = &filings["totals"];
        if sources == 0 || totals["settlement"] != "payoutHistoryRequired" {
            return None;
        }
        let sum = |keys: [&str; 3]| keys.into_iter().try_fold(0u128, |n, k| n.checked_add(field::<u128>(&totals[k]).ok()?));
        let credits = sum(["deliverySompi", "adjudicationSompi", "refundSompi"])?;
        let excluded = sum(["heldSompi", "reservedSompi", "burnSompi"])?;
        if credits.checked_add(excluded)? != field::<u128>(&totals["depositSompi"]).ok()? {
            return None;
        }
        Some(Self { sources, credits, daa, generation: generation?, epoch: epoch? })
    }

    fn matches(&self, sources: u64, paid: u128, queued: u128, daa: u64, generation: u64, epoch: u64) -> bool {
        (sources, daa, generation, epoch) == (self.sources, self.daa, self.generation, self.epoch)
            && paid.checked_add(queued) == Some(self.credits)
    }
}

async fn read(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    query: Query,
    root: Hash64,
    expected: Expected,
) -> Option<Value> {
    if !publication.matches_params(params) || publication.selected_block() != query.tip {
        return None;
    }
    let request = GetPalwFenceScheduleRequest { view: VIEW.into(), key: query.key().ok()? };
    let reply = client.get_palw_fence_schedule(request).await.ok()?;
    let genesis = params.genesis.hash;
    let o = Observation::decode(&reply, genesis, query, root).ok()?;
    if !expected.matches(o.sources, o.paid, o.queued, o.parent_daa, o.generation, o.import_epoch)
        || &live_publication(client, params, query.tip).await.ok()? != publication
    {
        return None;
    }
    Some(json!({
        "genesis":genesis,"tip":query.tip,"claim":query.claim,"parent":query.parent,"committedRoot":root,
        "parentDaa":o.parent_daa.to_string(),"sourceCount":o.sources.to_string(),
        "paidSompi":o.paid.to_string(),"queuedSompi":o.queued.to_string(),
        "virtualGeneration":o.generation.to_string(),"importEpoch":o.import_epoch.to_string()
    }))
}

/// Attach a history observation only to fresh, verified bookkeeping.
/// The caller retains the same read-session and pinned-header checks as
/// for the rest of the inspection. Never carry a prior observation forward.
pub async fn selected_court_with_payments_v3(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    view: &PalwStateCarriageVerifiedV1,
    job: Moe2AwardReference,
    original: Hash64,
    work: Option<Hash64>,
) -> io::Result<Option<Value>> {
    let Some(mut report) = selected_court_v3(&view.state, job.claim, job.reservation, original, work)? else { return Ok(None) };
    if let Some(filings) = report.pointer_mut("/publication/filings")
        && let Some(expected) = Expected::new(filings, view.parent_daa, publication.virtual_generation(), publication.import_epoch())
    {
        let q = Query { tip: publication.selected_block(), parent: view.parent, claim: job.claim };
        if let Some(history) = read(client, params, publication, q, view.committed_root, expected).await {
            filings["totals"]["settlement"] = json!("selectedHistory");
            filings["totals"]["history"] = history;
        }
    }
    Ok(Some(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_exact_parent_queue_and_paid_partition_can_complete_the_service_read() {
        let mut f = json!({"caseCount":"33","totals":{"settlement":"payoutHistoryRequired",
            "deliverySompi":"18446744073709551615","adjudicationSompi":"4","refundSompi":"3","burnSompi":"5",
            "reservedSompi":"8","heldSompi":"1","depositSompi":"18446744073709551636"}});
        let amount = u128::from(u64::MAX);
        let t = Expected::new(&f, 17, Some(3), Some(4)).unwrap();
        assert!(t.matches(33, amount, 7, 17, 3, 4));
        assert!(t.matches(33, 0, amount + 7, 17, 3, 4));
        assert!(!t.matches(33, amount, 15, 17, 3, 4));
        assert!(!t.matches(32, amount, 7, 17, 3, 4));
        assert!(!t.matches(33, amount, 7, 18, 3, 4));
        assert!(!t.matches(33, amount, 7, 17, 2, 4));
        assert!(!t.matches(33, amount, 7, 17, 3, 5));
        assert!(!t.matches(33, u128::MAX, amount + 8, 17, 3, 4));
        assert!(Expected::new(&f, 17, None, Some(4)).is_none());
        assert!(Expected::new(&f, 17, Some(3), None).is_none());
        f["caseCount"] = json!("0");
        assert!(Expected::new(&f, 17, Some(3), Some(4)).is_none());
        f["caseCount"] = json!("33");
        f["totals"]["settlement"] = json!("selectedHistory");
        assert!(Expected::new(&f, 17, Some(3), Some(4)).is_none());
    }
}
