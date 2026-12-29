//! A separate read for individually funded material requests. A charge
//! can predate every paid filing, including when no filing ever arrives.
use super::*;
use kaspa_rpc_core::court_payments::{MATERIAL_VIEW, MaterialObservation, NATIVE_VIEW, NativeObservation};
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

fn ordinary_report(report: &Value, v: NativeObservation) -> Option<Value> {
    let fees = v.ordinary;
    let basis = &report["ordinaryBasis"];
    let counts = fees.basis.counts.map(|n| n.to_string());
    if basis["id"] != json!(fees.basis.id)
        || basis["counts"] != json!(counts)
        || report["materialBasis"].is_null() != v.material.is_none()
    {
        return None;
    }
    let mut hash = Sha512::new();
    hash.update(b"GC2CRT03/ordinary-summary/v1");
    hash.update(fees.basis.id.to_string().as_bytes());
    for (n, paid) in fees.basis.counts.into_iter().zip(fees.amounts) {
        hash.update(n.to_le_bytes());
        hash.update(paid.to_le_bytes());
    }
    Some(json!({"basis":fees.basis.id,"counts":counts,"amounts":fees.amounts.map(|n|n.to_string()),
        "paidSompi":fees.total().ok()?.to_string(),"summary":format!("{:x}",hash.finalize())}))
}

// A combined reader avoids a second history scan when both purposes
// exist. Only a genuinely older endpoint may fall back to materials.
pub(super) async fn fetch(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    view: &PalwStateCarriageVerifiedV1,
    query: Query,
    report: &Value,
) -> Option<(Option<Value>, Option<Value>)> {
    if !publication.matches_params(params) || publication.selected_block() != query.tip {
        return None;
    }
    let genesis = params.genesis.hash;
    let generation = publication.virtual_generation()?;
    let epoch = publication.import_epoch()?;
    let request = |name: &str| Some(GetPalwFenceScheduleRequest { view: name.into(), key: query.key().ok()? });
    let stamp = |mut data: Value| {
        data["genesis"] = json!(genesis);
        data["tip"] = json!(query.tip);
        data["parent"] = json!(query.parent);
        data["claim"] = json!(query.claim);
        data["committedRoot"] = json!(view.committed_root);
        data["parentDaa"] = json!(view.parent_daa.to_string());
        data["virtualGeneration"] = json!(generation.to_string());
        data["importEpoch"] = json!(epoch.to_string());
        data
    };
    let mut ordinary = None;
    let mut combined = None;
    if !report["ordinaryBasis"].is_null() {
        match client.get_palw_fence_schedule(request(NATIVE_VIEW)?).await {
            Ok(reply) => {
                let v = NativeObservation::decode(&reply, genesis, query, view.committed_root).ok()?;
                if (v.generation, v.epoch, v.parent_daa) != (generation, epoch, view.parent_daa) {
                    return None;
                }
                ordinary = Some(stamp(ordinary_report(report, v)?));
                combined = v.material.map(|fees| MaterialObservation { fees, generation, epoch, parent_daa: v.parent_daa });
            }
            Err(RpcError::General(reason)) if reason.starts_with(&format!("unknown view '{NATIVE_VIEW}' (")) => {}
            Err(_) => return None,
        }
    }
    if report["materialBasis"].is_null() {
        return Some((ordinary, None));
    }
    let v = if let Some(v) = combined {
        v
    } else {
        let reply = client.get_palw_fence_schedule(request(MATERIAL_VIEW)?).await.ok()?;
        MaterialObservation::decode(&reply, genesis, query, view.committed_root).ok()?
    };
    let display = reconcile(report, v)?;
    if (v.generation, v.epoch, v.parent_daa) != (generation, epoch, view.parent_daa) {
        return None;
    }
    let material = stamp(json!({"basis":v.fees.basis,"visible":display,
        "count":v.fees.count.to_string(),"paidSompi":v.fees.total.to_string()}));
    Some((ordinary, Some(material)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_gc2::court_v3::MaterialFees;
    #[test]
    fn combined_fees_require_the_same_hidden_suffix_and_the_original_material_presence() {
        use kaspa_consensus_core::palw_gc2::court_v3::accepted::{OrdinaryBasis, OrdinaryFees};
        let h = |n| Hash64::from_bytes([n; 64]);
        let fees = OrdinaryFees { basis: OrdinaryBasis { id: h(60), counts: [2, 1, 0] }, amounts: [1u128 << 64, 7, 0] };
        let view = NativeObservation { generation: 5, epoch: 6, parent_daa: 8, ordinary: fees, material: None };
        let report = json!({"ordinaryBasis":{"id":h(60),"counts":["2","1","0"]},"materialBasis":null});
        let body = ordinary_report(&report, view).unwrap();
        assert_eq!(body["paidSompi"], "18446744073709551623");
        assert_eq!(
            body["summary"],
            "ca9c80cf9670848462eebe92fc248359146473fe40860084b24dd1ae13d7e875a91380e83ececfaef7df5f0adf01ef9a157d383524021479fb4881e31c50d035"
        );
        for (field, value) in
            [("/ordinaryBasis/id", json!(h(61))), ("/ordinaryBasis/counts/1", json!("2")), ("/materialBasis", json!(h(62)))]
        {
            let mut other = report.clone();
            *other.pointer_mut(field).unwrap() = value;
            assert!(ordinary_report(&other, view).is_none());
        }
        let material = Some(MaterialFees { basis: h(1), count: 3, total: 7 });
        assert!(ordinary_report(&report, NativeObservation { material, ..view }).is_none());
    }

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
