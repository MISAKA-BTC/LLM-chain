//! One selected walk for the first complete service batch, its native
//! drains, and any reporter payments. Do not enlarge older wire views.
use super::*;
use kaspa_consensus_core::palw_gc2::court_v3::settlement::history::ServiceBatch;

pub const BATCH_VIEW: &str = "gc2-court-service-batch-v3";
// TB1 context is u16 sized. Each source id occurs in the original
// schedule and all three variants, even before the other source fields.
const MAX_SOURCES: usize = u16::MAX as usize / (4 * 64);

#[derive(Serialize, Deserialize)]
enum Payment {
    Service(Inventory),
    Joint(reporter::Statement),
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireBatch {
    kind: String,
    block: Hash64,
    digest: Hash64,
    paid: Vec<String>,
    payment: Payment,
}

pub struct BatchObservation {
    pub batch: ServiceBatch,
    pub service: InventoryObservation,
    /// The paired inventory is moved out into service above.
    pub reporter: Option<ReporterObservation>,
}

impl BatchObservation {
    pub fn encode(
        genesis: Hash64,
        query: Query,
        generation: u64,
        epoch: u64,
        mut ledger: CourtServiceLedgerV3,
    ) -> io::Result<GetPalwFenceScheduleResponse> {
        let totals = ledger.totals;
        let batch = ledger.failure_batch.take().ok_or_else(bad)?;
        if batch.paid.len() > MAX_SOURCES {
            return Err(bad());
        }
        let payment = if ledger.reporter.is_some() {
            Payment::Joint(ReporterObservation::pack(genesis, query, generation, epoch, ledger)?)
        } else {
            let ids = ledger.inventory.ok_or_else(bad)?;
            Payment::Service(Inventory {
                report: CreditObservation::report(INVENTORY_VIEW, genesis, query, generation, epoch, ledger)?,
                current: ids.current,
                missed: ids.missed.into_iter().collect(),
                locked: ids.locked.into_iter().collect(),
            })
        };
        let wire = WireBatch {
            kind: BATCH_VIEW.into(),
            block: batch.block,
            digest: batch.digest,
            paid: batch.paid.iter().map(u64::to_string).collect(),
            payment,
        };
        let view_json = serde_json::to_string(&wire).map_err(|_| bad())?;
        let reply = GetPalwFenceScheduleResponse { available: true, found: true, now_daa: totals.parent_daa, view_json };
        Self::decode(&reply, genesis, query, totals.committed_root)?;
        Ok(reply)
    }

    pub fn decode(reply: &GetPalwFenceScheduleResponse, genesis: Hash64, query: Query, root: Hash64) -> io::Result<Self> {
        query.key()?;
        if !reply.available
            || !reply.found
            || reply.view_json.len() > BYTES + 4096 + 1024 + 24 * MAX_SOURCES
            || [genesis, root].contains(&Hash64::default())
        {
            return Err(bad());
        }
        let w: WireBatch = serde_json::from_str(&reply.view_json).map_err(|_| bad())?;
        if w.kind != BATCH_VIEW
            || w.digest == Hash64::default()
            || w.block == Hash64::default()
            || w.paid.is_empty()
            || w.paid.len() > MAX_SOURCES
        {
            return Err(bad());
        }
        let (service, reporter) = match w.payment {
            Payment::Service(i) => (InventoryObservation::checked(i, reply.now_daa, genesis, query, root)?, None),
            Payment::Joint(s) => {
                let mut r = ReporterObservation::checked(s, reply.now_daa, genesis, query, root)?;
                (r.service.take().ok_or_else(bad)?, Some(r))
            }
        };
        let history = &service.payments;
        let first = history.missed.as_ref().or(history.locked.as_ref()).ok_or_else(bad)?;
        let paid = w.paid.iter().map(|s| decimal::<u64>(s)).collect::<io::Result<Vec<_>>>()?;
        if first.block != w.block
            || first.sources != paid.len() as u64
            || first.sources != history.current.totals.sources
            || first.paid != paid.iter().map(|&x| u128::from(x)).sum::<u128>()
        {
            return Err(bad());
        }
        Ok(Self { batch: ServiceBatch { block: w.block, digest: w.digest, paid }, service, reporter })
    }
}
