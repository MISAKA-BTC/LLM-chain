//! A direct refutation need not have a paid split filing. When both
//! exist, require one observation at the same publication and parent.
use super::*;
use kaspa_consensus_core::api::CourtReporterV3;

pub const REPORTER_VIEW: &str = "gc2-court-reporter-payments-v3";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Statement {
    kind: String,
    genesis: Hash64,
    query: Query,
    root: Hash64,
    daa: String,
    generation: String,
    epoch: String,
    basis: Hash64,
    history: Hash64,
    tranches: String,
    funded: String,
    redeemed: String,
    paid: String,
    queued: String,
    service: Vec<Inventory>,
}

pub struct ReporterObservation {
    pub generation: u64,
    pub epoch: u64,
    pub parent_daa: u64,
    pub reporter: CourtReporterV3,
    pub service: Option<InventoryObservation>,
}

impl ReporterObservation {
    pub fn encode(
        genesis: Hash64,
        query: Query,
        generation: u64,
        epoch: u64,
        ledger: CourtServiceLedgerV3,
    ) -> io::Result<GetPalwFenceScheduleResponse> {
        let totals = ledger.totals;
        let w = Self::pack(genesis, query, generation, epoch, ledger)?;
        let view_json = serde_json::to_string(&w).map_err(|_| bad())?;
        let reply = GetPalwFenceScheduleResponse { available: true, found: true, now_daa: totals.parent_daa, view_json };
        Self::decode(&reply, genesis, query, totals.committed_root)?;
        Ok(reply)
    }

    pub(super) fn pack(
        genesis: Hash64,
        query: Query,
        generation: u64,
        epoch: u64,
        ledger: CourtServiceLedgerV3,
    ) -> io::Result<Statement> {
        let totals = ledger.totals;
        let a = ledger.reporter.ok_or_else(bad)?;
        let service = if totals.sources == 0 {
            if totals.paid != 0
                || totals.queued != 0
                || !ledger.visible.is_empty()
                || ledger.inventory.is_some()
                || ledger.credits.is_some()
                || ledger.at_miss.is_some()
                || ledger.at_lock.is_some()
            {
                return Err(bad());
            }
            vec![]
        } else {
            let ids = ledger.inventory.ok_or_else(bad)?;
            vec![Inventory {
                report: CreditObservation::report(INVENTORY_VIEW, genesis, query, generation, epoch, ledger)?,
                current: ids.current,
                missed: ids.missed.into_iter().collect(),
                locked: ids.locked.into_iter().collect(),
            }]
        };
        let w = Statement {
            kind: REPORTER_VIEW.into(),
            genesis,
            query,
            root: totals.committed_root,
            daa: totals.parent_daa.to_string(),
            generation: generation.to_string(),
            epoch: epoch.to_string(),
            basis: a.basis,
            history: a.history,
            tranches: a.tranches.to_string(),
            funded: a.funded.to_string(),
            redeemed: a.redeemed.to_string(),
            paid: a.paid.to_string(),
            queued: a.queued.to_string(),
            service,
        };
        Ok(w)
    }
    pub fn decode(reply: &GetPalwFenceScheduleResponse, genesis: Hash64, query: Query, root: Hash64) -> io::Result<Self> {
        query.key()?;
        if !reply.available || !reply.found || reply.view_json.len() > BYTES + 4096 {
            return Err(bad());
        }
        let w: Statement = serde_json::from_str(&reply.view_json).map_err(|_| bad())?;
        Self::checked(w, reply.now_daa, genesis, query, root)
    }

    pub(super) fn checked(w: Statement, daa: u64, genesis: Hash64, query: Query, root: Hash64) -> io::Result<Self> {
        let parent_daa = decimal::<u64>(&w.daa)?;
        let generation = decimal::<u64>(&w.generation)?;
        let epoch = decimal::<u64>(&w.epoch)?;
        let reporter = CourtReporterV3 {
            basis: w.basis,
            history: w.history,
            tranches: decimal(&w.tranches)?,
            funded: decimal(&w.funded)?,
            redeemed: decimal(&w.redeemed)?,
            paid: decimal(&w.paid)?,
            queued: decimal(&w.queued)?,
        };
        if [genesis, root, w.basis, w.history].contains(&Hash64::default())
            || w.kind != REPORTER_VIEW
            || w.genesis != genesis
            || w.query != query
            || w.root != root
            || parent_daa != daa
            || reporter.funded == 0
            || reporter.redeemed > reporter.funded
            || reporter.paid.checked_add(reporter.queued) != Some(reporter.redeemed)
            || (reporter.tranches == 0) != (w.history == w.basis)
            || !(u128::from(reporter.tranches)..=u128::from(reporter.tranches) * u128::from(u64::MAX)).contains(&reporter.redeemed)
            || reporter.tranches == 1 && reporter.paid != 0 && reporter.queued != 0
        {
            return Err(bad());
        }
        let service = single(w.service)?.map(|s| InventoryObservation::checked(s, parent_daa, genesis, query, root)).transpose()?;
        if let Some(s) = &service {
            let position = s.payments.current.totals;
            if (position.generation, position.import_epoch) != (generation, epoch) {
                return Err(bad());
            }
        }
        Ok(Self { generation, epoch, parent_daa, reporter, service })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_direct_refutation_has_no_synthetic_service_deposit_or_second_payment() {
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(1), parent: h(2), claim: h(3) };
        let a = CourtReporterV3 { basis: h(9), history: h(8), funded: 19, redeemed: 15, paid: 10, queued: 5, tranches: 2 };
        let ledger = CourtServiceLedgerV3 {
            booked_services: None,
            failure_batch: None,
            reporter: Some(a),
            inventory: None,
            credits: None,
            totals: CourtServicePaymentsV3 { committed_root: h(4), parent_daa: 9, sources: 0, paid: 0, queued: 0 },
            at_lock: None,
            at_miss: None,
            visible: vec![],
        };
        let encode = |l| ReporterObservation::encode(h(7), q, 1, 2, l);
        let reply = encode(ledger.clone()).unwrap();
        let read = ReporterObservation::decode(&reply, h(7), q, h(4)).unwrap();
        assert!(read.service.is_none());
        assert_eq!(read.reporter, a);
        assert!(ReporterObservation::decode(&reply, h(7), q, h(5)).is_err());
        assert!(InventoryObservation::decode(&reply, h(7), q, h(4)).is_err());
        for bad in [
            CourtReporterV3 { tranches: 1, ..a },
            CourtReporterV3 { history: a.basis, ..a },
            CourtReporterV3 { paid: 15, ..a },
            CourtReporterV3 { funded: 14, ..a },
        ] {
            assert!(encode(CourtServiceLedgerV3 { reporter: Some(bad), ..ledger.clone() }).is_err());
        }
    }
}
