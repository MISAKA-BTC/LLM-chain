//! Optional chain-only observer for an adopted, paid isolated P2 lock.
//! In particular this reader never contacts a receiver or opens a journal.
use super::*;
use crate::resident_observation::{admission, check_point, import_epoch};
use kaspa_consensus_core::{api::ConsensusApi, config::params::Params};
use kaspa_rpc_core::delivery_record::isolated::{Check, Query, Read};
use std::io::{self, ErrorKind};

pub type Reader = fn(&dyn ConsensusApi, &Params, Query) -> io::Result<Check>;

impl RpcCoreService {
    pub fn with_isolated_delivery_reader(mut self, reader: Reader) -> Self {
        if self.config.params.is_paid_devnet() {
            self.isolated_delivery_reader = Some(reader);
        }
        self
    }

    pub(super) async fn isolated_delivery_view(&self, key: &str) -> RpcResult<GetPalwFenceScheduleResponse> {
        let reader =
            self.isolated_delivery_reader.ok_or_else(|| RpcError::General("isolated delivery observer unavailable".into()))?;
        let config = self.config.clone();
        let q = Query::decode(key).map_err(|_| RpcError::General("invalid isolated delivery coordinates".into()))?;
        if !config.params.is_paid_devnet() || q.genesis != config.params.genesis.hash {
            return Err(RpcError::General("isolated delivery network mismatch".into()));
        }
        let permit = admission::enter().await?;
        let manager = self.consensus_manager.clone();
        let instance = manager.consensus();
        let session = instance.session().await;
        let before = self.require_gc2_checkpoint(&session)?;
        let (now_daa, view_json) = session
            .clone()
            .spawn_blocking(move |api| {
                let _permit = permit;
                let stable = || -> io::Result<(u64, u64)> {
                    if !manager.is_current_consensus_v1(api) || api.get_sink() != q.tip {
                        return Err(ErrorKind::WouldBlock.into());
                    }
                    Ok((import_epoch(api)?, api.palw_producer_read_generation_v1().ok_or(ErrorKind::WouldBlock)?))
                };
                let (epoch, generation) = stable()?;
                let daa = api.get_header(q.tip).map_err(|_| ErrorKind::WouldBlock)?.daa_score;
                if config.params.market_lock_policy_at(daa).is_none_or(|p| p.id() != q.policy) {
                    return Err(io::Error::from(ErrorKind::Unsupported));
                }
                let result = reader(api, &config.params, q);
                let (epoch_after, after) = stable()?;
                check_point(q.tip, api.get_sink(), epoch, epoch_after)?;
                if after != generation {
                    return Err(ErrorKind::WouldBlock.into());
                }
                let check = match result {
                    Ok(c) => c,
                    Err(e) if e.kind() == ErrorKind::InvalidData => Check::SafetyStop,
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::NotFound | ErrorKind::Unsupported) => Check::Held,
                    Err(e) => return Err(e),
                };
                Ok((daa, Read { query: q, epoch, generation, check }.encode()?))
            })
            .await
            .map_err(|e| moe3_rpc_error(e, q.tip, None))?;
        same_gc2_publication(before, self.require_gc2_checkpoint(&session)?)?;
        Ok(GetPalwFenceScheduleResponse { available: true, found: true, now_daa, view_json })
    }
}
