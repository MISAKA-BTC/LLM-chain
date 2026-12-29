//! Own-node accounting. The RPC carries no source material or signature.
use super::{GetPalwFenceScheduleResponse, RpcCoreService, RpcError, RpcResult};
use crate::resident_observation::import_epoch;
use kaspa_consensus_core::palw_positive_source_read_v2::{PositiveSourceReadErrorV2 as E, source_ids};
use kaspa_rpc_core::positive_source::{MAX_BYTES, Observation, Query};

impl RpcCoreService {
    pub(super) async fn positive_source_view(&self, key: &str, accounting: bool) -> RpcResult<GetPalwFenceScheduleResponse> {
        if !self.config.unsafe_rpc {
            return Err(RpcError::General("Assigned Case source history requires operator RPC".into()));
        }
        let q = Query::parse(key).map_err(|_| RpcError::General("invalid selected source query".into()))?;
        let genesis = self.config.params.genesis.hash;
        static READ: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let permit = READ.try_acquire().map_err(|_| RpcError::General("assigned source reader busy".into()))?;
        let manager = self.consensus_manager.clone();
        let instance = manager.consensus();
        let session = instance.session().await;
        let observation = session
            .spawn_blocking(move |api| {
                // Keep the permit until the native replay has returned, even
                // if the operator disconnects during a cold archive read.
                let _permit = permit;
                let answer = (|| {
                    if !manager.is_current_consensus_v1(api) {
                        return Err(E::StaleView);
                    }
                    let before = import_epoch(api).map_err(|_| E::Unavailable)?;
                    let generation = api.palw_producer_read_generation_v1().ok_or(E::Unavailable)?;
                    if api.get_checked_sink_v1().map_err(|_| E::Unavailable)? != q.selected_parent {
                        return Err(E::StaleView);
                    }
                    let (request, result) = source_ids(q.request, q.result);
                    let observed = api.palw_positive_source_payment_v2(request, result, q.unit);
                    if import_epoch(api).ok() != Some(before)
                        || api.palw_producer_read_generation_v1() != Some(generation)
                        || !manager.is_current_consensus_v1(api)
                    {
                        return Err(E::StaleView);
                    }
                    let (v, p) = observed?;
                    if v.generation != generation {
                        return Err(E::StaleView);
                    }
                    Ok((v, p, before))
                })();
                Observation::derive_view(genesis, q, answer, accounting)
            })
            .await;
        let (found, now_daa) = observation.envelope();
        let view_json = serde_json::to_string(&observation).map_err(|_| RpcError::General("source summary unavailable".into()))?;
        if view_json.len() > MAX_BYTES {
            return Err(RpcError::General("source summary too large".into()));
        }
        // A hold has no accepted view clock. Its diagnostic may be read
        // by an updated client, while old readers see found=false.
        Ok(GetPalwFenceScheduleResponse { available: true, found, now_daa, view_json })
    }
}
