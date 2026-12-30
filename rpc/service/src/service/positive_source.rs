//! Own-node accounting. The RPC carries no source material or signature.
use super::{GetPalwFenceScheduleResponse, RpcCoreService, RpcError, RpcResult};
use crate::resident_observation::import_epoch;
use kaspa_consensus_core::palw_positive_source_read_v2::{PositiveSourceReadErrorV2 as E, source_ids, source_result_id};
use kaspa_rpc_core::positive_source::{ACCOUNTING_VIEW, MAX_BYTES, NEXT_VIEW, NextObservation, NextQuery, Observation, Query};

impl RpcCoreService {
    pub(super) async fn positive_source_view(&self, key: &str, view: &str) -> RpcResult<GetPalwFenceScheduleResponse> {
        if !self.config.unsafe_rpc {
            return Err(RpcError::General("Assigned Case source history requires operator RPC".into()));
        }
        let invalid = |_| RpcError::General("invalid selected source query".into());
        let accounting = view == ACCOUNTING_VIEW;
        let (target, exact) = if view == NEXT_VIEW {
            (NextQuery::parse(key).map_err(invalid)?, None)
        } else {
            let q = Query::parse(key).map_err(invalid)?;
            (NextQuery { selected_parent: q.selected_parent, result: q.result }, Some(q))
        };
        let genesis = self.config.params.genesis.hash;
        static READ: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let permit = READ.try_acquire().map_err(|_| RpcError::General("assigned source reader busy".into()))?;
        let manager = self.consensus_manager.clone();
        let instance = manager.consensus();
        let session = instance.session().await;
        let (envelope, encoded) = session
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
                    if api.get_checked_sink_v1().map_err(|_| E::Unavailable)? != target.selected_parent {
                        return Err(E::StaleView);
                    }
                    let observed = if let Some(q) = exact {
                        let (request, result) = source_ids(q.request, q.result);
                        api.palw_positive_source_payment_v2(request, result, q.unit).map(Some)
                    } else {
                        api.palw_positive_next_source_payment_v2(target.selected_parent, source_result_id(target.result))
                    };
                    if import_epoch(api).ok() != Some(before)
                        || api.palw_producer_read_generation_v1() != Some(generation)
                        || !manager.is_current_consensus_v1(api)
                    {
                        return Err(E::StaleView);
                    }
                    let Some((v, p)) = observed? else { return Ok(None) };
                    if v.generation != generation || v.selected_parent != target.selected_parent {
                        return Err(E::StaleView);
                    }
                    Ok(Some((v, p, before)))
                })();
                if let Some(q) = exact {
                    let o = Observation::derive_view(genesis, q, answer.and_then(|a| a.ok_or(E::Missing)), accounting);
                    (o.envelope(), serde_json::to_string(&o))
                } else {
                    let o = NextObservation::derive(genesis, target, answer);
                    (o.envelope(), serde_json::to_string(&o))
                }
            })
            .await;
        let (found, now_daa) = envelope;
        let view_json = encoded.map_err(|_| RpcError::General("source summary unavailable".into()))?;
        if view_json.len() > MAX_BYTES {
            return Err(RpcError::General("source summary too large".into()));
        }
        // A hold has no accepted view clock. Its diagnostic may be read
        // by an updated client, while old readers see found=false.
        Ok(GetPalwFenceScheduleResponse { available: true, found, now_daa, view_json })
    }
}
