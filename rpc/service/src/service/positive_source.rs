//! Own-node accounting. Only an opt-in relay or Open view returns selected
//! signed registration and Open originals to an operator. No key material.
use super::{GetPalwFenceScheduleResponse, RpcCoreService, RpcError, RpcResult};
use crate::resident_observation::import_epoch;
use kaspa_consensus_core::palw_positive_source_read_v2::{PositiveSourceReadErrorV2 as E, source_ids, source_result_id};
use kaspa_rpc_core::positive_source::{
    ACCOUNTING_VIEW, MAX_BYTES, NEXT_VIEW, NextObservation, NextQuery, Observation, Query,
    fee::{self, FeeQuery, VIEW_FEE},
    open::{self, OpenQuery, VIEW_OPEN},
    relay::{self, RelayQuery, VIEW_RELAY},
};

impl RpcCoreService {
    pub(super) async fn positive_source_view(&self, key: &str, view: &str) -> RpcResult<GetPalwFenceScheduleResponse> {
        if !self.config.unsafe_rpc {
            return Err(RpcError::General("Assigned Case source history requires operator RPC".into()));
        }
        let invalid = |_| RpcError::General("invalid selected source query".into());
        let relay = (view == VIEW_RELAY).then(|| RelayQuery::parse(key)).transpose().map_err(invalid)?;
        let fee_query = (view == VIEW_FEE).then(|| FeeQuery::parse(key)).transpose().map_err(invalid)?;
        let accounting = view == ACCOUNTING_VIEW || relay.is_some() || fee_query.is_some();
        enum Read {
            Open(OpenQuery),
            Source(NextQuery, Option<Query>),
        }
        let read = if view == VIEW_OPEN {
            Read::Open(OpenQuery::parse(key).map_err(invalid)?)
        } else if view == NEXT_VIEW {
            Read::Source(NextQuery::parse(key).map_err(invalid)?, None)
        } else {
            let q = if let Some(r) = relay {
                r.source
            } else if let Some(f) = fee_query {
                f.source
            } else {
                Query::parse(key).map_err(invalid)?
            };
            Read::Source(NextQuery { selected_parent: q.selected_parent, result: q.result }, Some(q))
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
                let (target, exact) = match read {
                    Read::Source(target, exact) => (target, exact),
                    Read::Open(q) => {
                        let check = || {
                            if !manager.is_current_consensus_v1(api)
                                || api.get_checked_sink_v1().map_err(|_| E::Unavailable)? != q.selected_parent
                                || api.palw_producer_read_generation_v1() != Some(q.generation)
                                || import_epoch(api).map_err(|_| E::Unavailable)? != q.import_epoch
                            {
                                return Err(E::StaleView);
                            }
                            Ok(())
                        };
                        let answer = (|| {
                            check()?;
                            let page = api.palw_assignment_open_page_v2(
                                q.selected_parent,
                                q.generation,
                                q.import_epoch,
                                q.assignment,
                                q.frame,
                                q.offset,
                            );
                            check()?;
                            page
                        })();
                        return open::encode(genesis, q, answer);
                    }
                };
                let mut coin = None;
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
                        if let Some(r) = relay {
                            api.palw_positive_source_relay_page_v2(
                                target.selected_parent,
                                request,
                                result,
                                q.unit,
                                r.pending,
                                r.offset,
                            )
                            .map(|(v, p, page)| Some((v, p, Some(page))))
                        } else if let Some(f) = fee_query {
                            api.palw_positive_source_fee_coin_v2(target.selected_parent, request, result, q.unit, f.point).map(
                                |(v, p, entry)| {
                                    coin = entry;
                                    Some((v, p, None))
                                },
                            )
                        } else {
                            api.palw_positive_source_payment_v2(request, result, q.unit).map(|(v, p)| Some((v, p, None)))
                        }
                    } else {
                        api.palw_positive_next_source_payment_v2(target.selected_parent, source_result_id(target.result))
                            .map(|a| a.map(|(v, p)| (v, p, None)))
                    };
                    if import_epoch(api).ok() != Some(before)
                        || api.palw_producer_read_generation_v1() != Some(generation)
                        || !manager.is_current_consensus_v1(api)
                    {
                        return Err(E::StaleView);
                    }
                    let Some((v, p, page)) = observed? else { return Ok(None) };
                    if v.generation != generation || v.selected_parent != target.selected_parent {
                        return Err(E::StaleView);
                    }
                    Ok(Some((v, p, before, page)))
                })();
                let mut page = None;
                let answer = answer.map(|a| {
                    a.map(|(v, p, epoch, originals)| {
                        page = originals;
                        (v, p, epoch)
                    })
                });
                if let Some(q) = exact {
                    let o = Observation::derive_view(genesis, q, answer.and_then(|a| a.ok_or(E::Missing)), accounting);
                    let envelope = o.envelope();
                    let encoded = if let Some(r) = relay {
                        relay::encode(r, o, page.as_ref())
                    } else if let Some(f) = fee_query {
                        fee::encode(f, o, coin)
                    } else {
                        serde_json::to_string(&o)
                    };
                    (envelope, encoded)
                } else {
                    let o = NextObservation::derive(genesis, target, answer);
                    (o.envelope(), serde_json::to_string(&o))
                }
            })
            .await;
        let (found, now_daa) = envelope;
        let view_json = encoded.map_err(|_| RpcError::General("source summary unavailable".into()))?;
        if view_json.len()
            > if relay.is_some() || view == VIEW_OPEN {
                relay::MAX_RELAY_JSON
            } else if fee_query.is_some() {
                fee::MAX_FEE_JSON
            } else {
                MAX_BYTES
            }
        {
            return Err(RpcError::General("source summary too large".into()));
        }
        // A hold has no accepted view clock. Its diagnostic may be read
        // by an updated client, while old readers see found=false.
        Ok(GetPalwFenceScheduleResponse { available: true, found, now_daa, view_json })
    }
}
