//! Restore only native funded reporter tranches. Never relabel the
//! snapshot's older award counters or add the same amounts to services.
use super::*;
use kaspa_consensus_core::api::CourtReporterV3;
use kaspa_rpc_core::court_payments::{REPORTER_VIEW, ReporterObservation};

fn reconcile(totals: &Value, expected: (Hash64, u128, u128), r: CourtReporterV3) -> Option<()> {
    let n = |name: &str| field::<u128>(&totals[name]).ok();
    let awarded = n("awarded")?;
    let known = n("paid")?.checked_add(n("queued")?)?;
    // Legacy awards with no frozen debt stay in the unknown bucket.
    ((r.basis, r.funded, r.redeemed) == expected
        && r.funded <= awarded
        && r.funded.checked_sub(r.redeemed)? == n("unqueued")?
        && r.paid.checked_add(r.queued)? == r.redeemed
        && r.paid >= n("paid")?
        && r.queued >= n("queued")?
        && r.redeemed.checked_sub(known)?.checked_add(awarded.checked_sub(r.funded)?)? == n("unconfirmed")?)
    .then_some(())
}

pub(super) enum Read {
    Legacy,
    Verified(Value, Option<InventoryObservation>),
}

pub(super) async fn fetch(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    view: &PalwStateCarriageVerifiedV1,
    query: Query,
    expected: (Hash64, u128, u128),
    totals: &Value,
    has_deposits: bool,
    combined: Option<ReporterObservation>,
) -> Option<Read> {
    if !publication.matches_params(params) || publication.selected_block() != query.tip {
        return None;
    }
    let genesis = params.genesis.hash;
    let v = if let Some(v) = combined {
        v
    } else {
        let request = GetPalwFenceScheduleRequest { view: REPORTER_VIEW.into(), key: query.key().ok()? };
        let reply = match client.get_palw_fence_schedule(request).await {
            Ok(r) => r,
            Err(RpcError::General(reason)) if reason.starts_with(&format!("unknown view '{REPORTER_VIEW}' (")) => {
                return Some(Read::Legacy);
            }
            Err(_) => return None,
        };
        ReporterObservation::decode(&reply, genesis, query, view.committed_root).ok()?
    };
    let r = v.reporter;
    reconcile(totals, expected, r)?;
    if v.generation != publication.virtual_generation()?
        || v.epoch != publication.import_epoch()?
        || v.parent_daa != view.parent_daa
        || v.service.is_some() != has_deposits
        || &live_publication(client, params, query.tip).await.ok()? != publication
    {
        return None;
    }
    let body = json!({"genesis":genesis,"tip":query.tip,"claim":query.claim,"parent":query.parent,"committedRoot":view.committed_root,
        "parentDaa":v.parent_daa.to_string(),"virtualGeneration":v.generation.to_string(),"importEpoch":v.epoch.to_string(),
        "basis":r.basis,"history":r.history,"fundedSompi":r.funded.to_string(),"redeemedSompi":r.redeemed.to_string(),
        "tranches":r.tranches.to_string(),"paidSompi":r.paid.to_string(),"queuedSompi":r.queued.to_string()});
    Some(Read::Verified(body, v.service))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn physical_tranches_cannot_reassign_known_cash_or_claim_unbound_legacy_awards() {
        let h = Hash64::from_u64_word;
        let a = CourtReporterV3 { basis: h(1), funded: 25, redeemed: 20, paid: 15, queued: 5, tranches: 3, history: h(2) };
        let totals = json!({"awarded":"30","paid":"10","queued":"5","unqueued":"5","unconfirmed":"10"});
        let check = |r| reconcile(&totals, (h(1), 25, 20), r);
        check(a).unwrap();
        for other in [
            CourtReporterV3 { basis: h(3), ..a },
            CourtReporterV3 { funded: 30, ..a },
            CourtReporterV3 { paid: 16, queued: 4, ..a },
            CourtReporterV3 { paid: 9, queued: 11, ..a },
        ] {
            assert!(check(other).is_none());
        }
    }
}
