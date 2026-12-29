//! Single operator observation. The IDs include hidden rows, while the
//! monetary response keeps the same bounded visible prefixes as before.
use super::*;
use kaspa_consensus_core::api::CourtInventoryV3;

mod batch;
pub use batch::{BATCH_VIEW, BOOKED_VIEW, BatchObservation, BookedObservation};
mod reporter;
pub use reporter::{REPORTER_VIEW, ReporterObservation};

pub const INVENTORY_VIEW: &str = "gc2-court-service-inventory-v3";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    report: Report,
    current: Hash64,
    missed: Vec<Hash64>,
    locked: Vec<Hash64>,
}

pub struct InventoryObservation {
    pub records: CourtInventoryV3,
    pub payments: CreditObservation,
}

impl InventoryObservation {
    pub fn encode(
        genesis: Hash64,
        query: Query,
        generation: u64,
        epoch: u64,
        ledger: CourtServiceLedgerV3,
    ) -> io::Result<GetPalwFenceScheduleResponse> {
        let ids = ledger.inventory.ok_or_else(bad)?;
        let totals = ledger.totals;
        let w = Inventory {
            report: CreditObservation::report(INVENTORY_VIEW, genesis, query, generation, epoch, ledger)?,
            current: ids.current,
            missed: ids.missed.into_iter().collect(),
            locked: ids.locked.into_iter().collect(),
        };
        let view_json = serde_json::to_string(&w).map_err(|_| bad())?;
        let reply = GetPalwFenceScheduleResponse { available: true, found: true, now_daa: totals.parent_daa, view_json };
        Self::decode(&reply, genesis, query, totals.committed_root)?;
        Ok(reply)
    }

    pub fn decode(reply: &GetPalwFenceScheduleResponse, genesis: Hash64, query: Query, root: Hash64) -> io::Result<Self> {
        query.key()?;
        if !reply.available || !reply.found || reply.view_json.len() > BYTES + 512 || [genesis, root].contains(&Hash64::default()) {
            return Err(bad());
        }
        let w: Inventory = serde_json::from_str(&reply.view_json).map_err(|_| bad())?;
        Self::checked(w, reply.now_daa, genesis, query, root)
    }

    fn checked(w: Inventory, daa: u64, genesis: Hash64, query: Query, root: Hash64) -> io::Result<Self> {
        let payments = CreditObservation::checked(w.report, INVENTORY_VIEW, daa, genesis, query, root)?;
        let records = CourtInventoryV3 { current: w.current, missed: single(w.missed)?, locked: single(w.locked)? };
        if records.current == Hash64::default()
            || records.missed == Some(Hash64::default())
            || records.missed.is_some() != payments.missed.is_some()
            || records.locked != payments.locked.as_ref().map(|_| records.current)
            || payments
                .missed
                .as_ref()
                .zip(payments.locked.as_ref())
                .is_some_and(|(a, b)| a.block == b.block && records.missed != records.locked)
        {
            return Err(bad());
        }
        Ok(Self { records, payments })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_batch(plain: &CourtServiceLedgerV3, joint: &CourtServiceLedgerV3) {
        use kaspa_consensus_core::palw_gc2::court_v3::settlement::history::ServiceBatch;
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(1), parent: h(2), claim: h(3) };
        for original in [plain, joint] {
            let encode = |row| BatchObservation::encode(h(6), q, 4, 5, row);
            assert!(encode(original.clone()).is_err());
            let mut row = original.clone();
            let batch = ServiceBatch { block: h(21), digest: h(50), paid: vec![0] };
            row.failure_batch = Some(batch.clone());
            let mut reply = encode(row).unwrap();
            let decode = |r: &GetPalwFenceScheduleResponse| BatchObservation::decode(r, h(6), q, h(4));
            let out = decode(&reply).unwrap();
            assert_eq!(out.batch, batch);
            assert_eq!(out.reporter.is_some(), original.reporter.is_some());
            assert!(InventoryObservation::decode(&reply, h(6), q, h(4)).is_err());
            let body: serde_json::Value = serde_json::from_str(&reply.view_json).unwrap();
            for (field, value) in [
                ("block", serde_json::json!(h(99))),
                ("paid", serde_json::json!(["1"])),
                ("paid", serde_json::json!(["00"])),
                ("paid", serde_json::json!(["0", "0"])),
                ("digest", serde_json::json!(Hash64::default())),
            ] {
                let mut wrong = body.clone();
                wrong[field] = value;
                reply.view_json = wrong.to_string();
                assert!(decode(&reply).is_err());
            }
        }
    }

    fn check_booked(ledger: &CourtServiceLedgerV3) {
        use kaspa_consensus_core::palw_gc2::court_v3::settlement::history::{BookedServices, ServiceBatch};
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(1), parent: h(2), claim: h(3) };
        let mut row = ledger.clone();
        let b = BookedServices { signed: 3, block: h(21), digest: h(90), paid: vec![0] };
        row.booked_services = Some(b.clone());
        let encode = |l| BookedObservation::encode(h(6), q, 4, 5, l);
        let decode = |r: &GetPalwFenceScheduleResponse| BookedObservation::decode(r, h(6), q, h(4));
        let mut reply = encode(row.clone()).unwrap();
        let observed = decode(&reply).unwrap();
        assert_eq!(observed.deposits, b);
        assert_eq!(observed.reporter.is_some(), row.reporter.is_some());
        assert!(BatchObservation::decode(&reply, h(6), q, h(4)).is_err());
        row.failure_batch = Some(ServiceBatch { block: h(21), digest: h(70), paid: vec![0] });
        assert!(BatchObservation::encode(h(6), q, 4, 5, row.clone()).is_err());
        assert!(encode(row).is_err());
        let body: serde_json::Value = serde_json::from_str(&reply.view_json).unwrap();
        for (path, v) in [("/signed", "1"), ("/signed", "03"), ("/deposits/kind", BATCH_VIEW), ("/deposits/paid/0", "1")] {
            let mut wrong = body.clone();
            *wrong.pointer_mut(path).unwrap() = serde_json::json!(v);
            reply.view_json = wrong.to_string();
            assert!(decode(&reply).is_err());
        }
    }

    #[test]
    fn inventory_requires_exact_cut_presence_and_never_relabels_a_legacy_credit_report() {
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(1), parent: h(2), claim: h(3) };
        let line = CourtSourcePaymentV3 { source: h(5), paid: 0, queued: 5 };
        let credit = ServiceCredit { source: h(5), block: h(7), recipient: h(8), purpose: ServicePurpose::Delivery(0), amount: 5 };
        let cut = CourtServiceCutV3 { block: h(21), sources: 1, paid: 0, queued: 5, visible: vec![line] };
        let ids = CourtInventoryV3 { current: h(22), missed: Some(h(22)), locked: Some(h(22)) };
        let mut ledger = CourtServiceLedgerV3 {
            booked_services: None,
            failure_batch: None,
            reporter: None,
            totals: CourtServicePaymentsV3 { committed_root: h(4), parent_daa: 12, sources: 1, paid: 0, queued: 5 },
            inventory: Some(ids),
            visible: vec![line],
            at_miss: Some(cut.clone()),
            at_lock: Some(cut),
            credits: Some(CourtCreditsV3 {
                count: 1,
                paid: [0; 3],
                queued: [5, 0, 0],
                visible: vec![CourtLegV3 { credit, drain: None }],
            }),
        };
        let encode = |l| InventoryObservation::encode(h(6), q, 4, 5, l);
        let decode = |r: &GetPalwFenceScheduleResponse| InventoryObservation::decode(r, h(6), q, h(4));
        let mut joint = ledger.clone();
        joint.reporter = Some(kaspa_consensus_core::api::CourtReporterV3 {
            funded: 19,
            redeemed: 6,
            tranches: 1,
            paid: 6,
            queued: 0,
            basis: h(31),
            history: h(32),
        });
        check_batch(&ledger, &joint);
        check_booked(&ledger);
        check_booked(&joint);
        let combined = ReporterObservation::encode(h(6), q, 4, 5, joint).unwrap();
        let observation = ReporterObservation::decode(&combined, h(6), q, h(4)).unwrap();
        assert_eq!(observation.service.unwrap().records, ids);
        let mut body: serde_json::Value = serde_json::from_str(&combined.view_json).unwrap();
        body["epoch"] = serde_json::json!("6");
        let stale = GetPalwFenceScheduleResponse { view_json: body.to_string(), ..combined };
        assert!(ReporterObservation::decode(&stale, h(6), q, h(4)).is_err());
        let reply = encode(ledger.clone()).unwrap();
        assert_eq!(decode(&reply).unwrap().records, ids);
        assert!(CreditObservation::decode(&reply, h(6), q, h(4)).is_err());
        assert!(decode(&CreditObservation::encode(h(6), q, 4, 5, ledger.clone()).unwrap()).is_err());
        for wrong in [
            None,
            Some(CourtInventoryV3 { missed: None, ..ids }),
            Some(CourtInventoryV3 { missed: Some(h(23)), ..ids }),
            Some(CourtInventoryV3 { locked: Some(h(24)), ..ids }),
        ] {
            ledger.inventory = wrong;
            assert!(encode(ledger.clone()).is_err());
        }
        ledger.at_miss.as_mut().unwrap().block = h(19);
        ledger.inventory = Some(CourtInventoryV3 { missed: Some(h(25)), ..ids });
        encode(ledger).unwrap();
    }
}
