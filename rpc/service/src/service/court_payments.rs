//! A bounded operator report for one Claim. Never send the retained
//! material, raw deltas or signature packages to the client.
use super::{GetPalwFenceScheduleResponse, RpcCoreService, RpcError, RpcResult};
use crate::resident_observation::import_epoch;
use kaspa_rpc_core::court_payments::{
    BATCH_VIEW, BatchObservation, BOOKED_VIEW, BookedObservation, NATIVE_VIEW, NativeObservation, MATERIAL_VIEW, MaterialObservation, CREDITS_VIEW, CUT_VIEW, CreditObservation, CutObservation, INVENTORY_VIEW, InventoryObservation, LOCK_VIEW, LedgerObservation,
    LockObservation, Observation, Query, REPORTER_VIEW, ReporterObservation, SOURCE_VIEW,
};

impl RpcCoreService {
    pub(super) async fn court_payments_view(&self, key: &str, view: &str) -> RpcResult<GetPalwFenceScheduleResponse> {
        if !self.config.unsafe_rpc {
            return Err(RpcError::General("Court payment history requires operator RPC".into()));
        }
        let booked_view = view == BOOKED_VIEW;
        let batch_view = view == BATCH_VIEW;
        let native_view = view == NATIVE_VIEW;
        let material_view = view == MATERIAL_VIEW;
        let source_view = view == SOURCE_VIEW;
        let cut_view = view == CUT_VIEW;
        let lock_view = view == LOCK_VIEW;
        let credit_view = view == CREDITS_VIEW;
        let reporter_view = view == REPORTER_VIEW;
        let inventory_view = view == INVENTORY_VIEW;
        let q = Query::parse(key).map_err(|_| RpcError::General("invalid Court payment query".into()))?;
        static READ: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let permit = READ.try_acquire().map_err(|_| RpcError::General("Court payment history reader busy".into()))?;
        let genesis = self.config.params.genesis.hash;
        let manager = self.consensus_manager.clone();
        let instance = manager.consensus();
        let session = instance.session().await;
        let result = session
            .spawn_blocking(move |api| {
                // Keep the permit until replay ends even after a disconnect.
                let _permit = permit;
                let stamp = || {
                    let epoch = import_epoch(api).ok()?;
                    let generation = api.palw_producer_read_generation_v1()?;
                    if api.get_checked_sink_v1().ok()? != q.tip
                        || api.palw_producer_read_generation_v1()? != generation
                        || import_epoch(api).ok()? != epoch
                        || !manager.is_current_consensus_v1(api)
                    {
                        return None;
                    }
                    Some((generation, epoch))
                };
                let (generation, epoch) = stamp().ok_or("Court payment publication unavailable")?;
                let cut = if native_view {
                    api.gc2_court_native_fees_v3(q.tip, q.parent, q.claim)
                        .map(|fees| NativeObservation::encode(genesis, q, generation, epoch, fees))
                } else if material_view {
                    api.gc2_court_material_fees_v3(q.tip, q.parent, q.claim)
                        .map(|fees| MaterialObservation::encode(genesis, q, generation, epoch, fees))
                } else if booked_view || batch_view || reporter_view || inventory_view || source_view || cut_view || lock_view || credit_view {
                    api.gc2_court_service_ledger_v3(q.tip, q.parent, q.claim).map(|ledger| {
                        if booked_view {
                            BookedObservation::encode(genesis, q, generation, epoch, ledger)
                        } else if batch_view {
                            BatchObservation::encode(genesis, q, generation, epoch, ledger)
                        } else if reporter_view {
                            ReporterObservation::encode(genesis, q, generation, epoch, ledger)
                        } else if inventory_view {
                            InventoryObservation::encode(genesis, q, generation, epoch, ledger)
                        } else if credit_view {
                            CreditObservation::encode(genesis, q, generation, epoch, ledger)
                        } else if lock_view {
                            LockObservation::encode(genesis, q, generation, epoch, ledger)
                        } else if cut_view {
                            CutObservation::encode(genesis, q, generation, epoch, ledger)
                        } else {
                            LedgerObservation::encode(genesis, q, generation, epoch, ledger)
                        }
                    })
                } else {
                    api.gc2_court_service_payments_v3(q.tip, q.parent, q.claim)
                        .map(|summary| Observation::encode(genesis, q, generation, epoch, summary))
                };
                if stamp() != Some((generation, epoch)) {
                    return Err("Court payment publication changed during replay");
                }
                let cut = cut.map_err(|e| match e.kind() {
                    std::io::ErrorKind::InvalidData => "Court payment records disagree with the selected history",
                    _ => "Court payment history incomplete or unavailable",
                })?;
                cut.map_err(|_| "invalid Court payment observation")
            })
            .await;
        result.map_err(|why| RpcError::General(why.into()))
    }
}
