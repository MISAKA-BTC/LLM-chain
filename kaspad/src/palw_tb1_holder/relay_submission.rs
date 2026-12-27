//! A preflight result may be stale by the time the admission worker runs.
//! Check durable state outside the mempool lock. Under the write lock only
//! compare the consensus instance, selected sink and virtual generation.
use super::*;
use kaspa_consensus_core::tx::Transaction;
use kaspa_mining::manager::LocalTransactionSubmissionGuard;

impl HolderService {
    pub(super) fn relay_guard(&self, tx: Transaction, notice: reconnect::Notice) -> LocalTransactionSubmissionGuard {
        let holder = self.holder.clone();
        let manager = self.manager.clone();
        let flow = self.flow.clone();
        let deadline = Instant::now() + Duration::from_secs(2);
        Box::new(move |api| {
            if Instant::now() >= deadline
                || !flow.hub().has_peers()
                || !flow.is_consensus_participation_allowed()
                || !manager.is_current_consensus_v1(api)
                || !notice.current(api)
                || !notice.matches(&tx)
            {
                return Err("KEY relay lost its selected view or connection".into());
            }
            let holder = holder.lock().map_err(|_| "KEY relay journal unavailable".to_string())?;
            let Worker::KeyRelay(relay) = &holder.worker else { return Err("KEY relay role changed".into()) };
            let (_, candidate) = api.palw_tb1_candidate_clock(api.get_sink()).map_err(|e| e.to_string())?;
            if !relay.authorized(&tx, api.get_virtual_daa_score()).map_err(|e| e.to_string())?
                || !relay.authorized(&tx, candidate).map_err(|e| e.to_string())?
                || !notice.current(api)
            {
                return Err("KEY relay permission changed during submission".into());
            }
            let manager = manager.clone();
            Ok(Box::new(move |api| {
                if Instant::now() >= deadline || !manager.is_current_consensus_v1(api) || !notice.same_view(api) {
                    return Err("stale KEY relay before mempool insertion".into());
                }
                Ok(())
            }))
        })
    }
}
