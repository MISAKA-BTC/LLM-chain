//! A separate read for individually funded material requests. A charge
//! can predate every paid filing, including when no filing ever arrives.
use super::*;
use kaspa_rpc_core::court_payments::{MATERIAL_VIEW, MaterialObservation};
use sha2::{Digest, Sha512};

// Studio checks that the bounded prefix presented with the full basis
// is still the prefix supplied by this SDK, even for partial reports.
fn visible(basis: &str, charges: &Value) -> Option<String> {
    let mut sum = Sha512::new();
    sum.update(b"GC2CRT03/visible-material/v1");
    sum.update(basis.as_bytes());
    for row in charges.as_array()? {
        for v in [&row["transactionId"], &row["block"], &row["input"]["transactionId"], &row["payer"]] {
            let value = v.as_str()?;
            if value.len() != 128 {
                return None;
            }
            sum.update(value.as_bytes());
        }
        sum.update(u32::try_from(row["input"]["index"].as_u64()?).ok()?.to_le_bytes());
        sum.update(field::<u64>(&row["amountSompi"]).ok()?.to_le_bytes());
        sum.update([u8::from(row["response"].as_bool()?), u8::from(row["reference"].as_bool()?)]);
    }
    Some(format!("{:x}", sum.finalize()))
}

fn reconcile(report: &Value, observation: MaterialObservation) -> Option<String> {
    let fees = observation.fees;
    let basis = report["materialBasis"].as_str()?;
    if basis != fees.basis.to_string()
        || field::<u64>(&report["chargeCount"]).ok()? != fees.count
        || field::<u64>(&report["paidSompi"]).ok()? != fees.total
        || report["charges"].as_array()?.len() as u64 != fees.count.min(DISPLAY as u64)
    {
        return None;
    }
    visible(basis, &report["charges"])
}

pub(super) async fn fetch(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    view: &PalwStateCarriageVerifiedV1,
    query: Query,
    report: &Value,
) -> Option<Value> {
    if !publication.matches_params(params) || publication.selected_block() != query.tip || report["materialBasis"].is_null() {
        return None;
    }
    let request = GetPalwFenceScheduleRequest { view: MATERIAL_VIEW.into(), key: query.key().ok()? };
    let reply = client.get_palw_fence_schedule(request).await.ok()?;
    let genesis = params.genesis.hash;
    let v = MaterialObservation::decode(&reply, genesis, query, view.committed_root).ok()?;
    let display = reconcile(report, v)?;
    if v.generation != publication.virtual_generation()? || v.epoch != publication.import_epoch()? || v.parent_daa != view.parent_daa {
        return None;
    }
    Some(json!({"genesis":genesis,"tip":query.tip,"claim":query.claim,"parent":query.parent,"committedRoot":view.committed_root,
        "parentDaa":v.parent_daa.to_string(),"virtualGeneration":v.generation.to_string(),"importEpoch":v.epoch.to_string(),
        "basis":v.fees.basis,"visible":display,"count":v.fees.count.to_string(),"paidSompi":v.fees.total.to_string()}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_gc2::court_v3::MaterialFees;
    #[test]
    fn material_history_matches_the_full_account_and_the_exact_studio_prefix() {
        let h = |n| Hash64::from_bytes([n; 64]);
        let report = json!({"materialBasis":h(60),"chargeCount":"1","paidSompi":"9007199254740993",
            "charges":[{"transactionId":h(35),"block":h(34),"input":{"transactionId":h(36),"index":0},"payer":h(37),
            "amountSompi":"9007199254740993","response":false,"reference":false}]});
        let fees = MaterialFees { basis: h(60), count: 1, total: 9007199254740993 };
        let read = |fees| reconcile(&report, MaterialObservation { fees, parent_daa: 10, generation: 1, epoch: 2 });
        assert_eq!(
            read(fees).unwrap(),
            "f29c9ed7f8623990e416d4be7476a28eaf571ea7e7418b94108ad16ced77cd6462fab24831d89a4e41179da2cfd2172b193c8e6e1dfbc07d8c2e3ad5bcd041a6"
        );
        for bad in
            [MaterialFees { basis: h(61), ..fees }, MaterialFees { count: 2, ..fees }, MaterialFees { total: fees.total - 1, ..fees }]
        {
            assert!(read(bad).is_none());
        }
    }
}
