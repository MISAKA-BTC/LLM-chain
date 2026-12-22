//! An admission is local to one candidate. Never serialize it into a
//! signing journal or reuse it after a change of parent or either clock.
use super::*;
use kaspa_consensus_core::palw_tb1::common_role::handover::generation::{edge_contract::anchor::paid_close::ExecEdge, receipt};
use kaspa_rpc_core::api::rpc::RpcApi;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Admission(Option<ExecEdge>);

impl Admission {
    pub fn selected(&self) -> bool {
        self.0.is_some()
    }

    pub(super) fn check(
        &self,
        state: &PalwChainStateV2,
        preparation: Hash64,
        rounds: &QualifiedExecPanel,
        tip: Hash64,
        blue: u64,
        daa: u64,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let epoch = state.tb1_common_prepared_epoch(preparation)?;
        let selected = epoch.as_ref().is_some_and(|e| e.has_selected_joint());
        let r = rounds.exec();
        let valid = match self.0 {
            Some(edge) => {
                selected
                    && edge.due
                    && edge.tip == tip
                    && edge.preparation == preparation
                    && state.last_point().is_some_and(|point| point.block == edge.source)
                    && edge.assignment.as_bytes() == r.schedule_id
                    && edge.qualification.as_bytes() == rounds.commitment()
                    && (edge.blue, edge.daa) == (blue, daa)
                    && blue >= r.close_blue_score
                    && daa < r.release_from_daa
                    && r.release_from_daa < r.deadline_exclusive_daa
            }
            None => !selected && r.accepts_exec_close_at(blue, daa),
        };
        if !valid {
            return Err("EXEC candidate differs from its original admission".into());
        }
        Ok(())
    }
}

pub fn registration_open(
    state: &PalwChainStateV2,
    preparation: Hash64,
    rounds: &QualifiedExecPanel,
    blue: u64,
    daa: u64,
) -> Result<bool, Box<dyn std::error::Error>> {
    if state.tb1_common_prepared_epoch(preparation)?.is_some_and(|e| e.has_selected_joint()) {
        return Ok(daa < rounds.exec().release_from_daa);
    }
    Ok(rounds.exec().registration_open_at(blue, daa))
}

pub async fn review(
    client: &kaspa_wrpc_client::KaspaRpcClient,
    params: &Params,
    state: &PalwChainStateV2,
    preparation: Hash64,
    rounds: &QualifiedExecPanel,
    tip: &kaspa_rpc_core::RpcHeader,
    blue: u64,
    daa: u64,
) -> Result<Option<Admission>, Box<dyn std::error::Error>> {
    let Some(epoch) = state.tb1_common_prepared_epoch(preparation)?.filter(|e| e.has_selected_joint()) else {
        return Ok(rounds.exec().accepts_exec_close_at(blue, daa).then_some(Admission(None)));
    };
    if !receipt::edge_active(params, state, epoch.assignment)? || blue <= tip.blue_score || daa < tip.daa_score {
        return Err("EXEC selected profile or candidate clock differs".into());
    }
    if blue < rounds.exec().close_blue_score || daa >= rounds.exec().release_from_daa {
        return Ok(None);
    }
    let response = client
        .get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
            view: "tb1-selected-exec-clock".into(),
            key: format!("{}/{preparation}", tip.hash),
        })
        .await?;
    if !response.available || !response.found || response.now_daa != tip.daa_score {
        return Err("EXEC selected parent unavailable".into());
    }
    let edge: ExecEdge = serde_json::from_str(&response.view_json)?;
    let point = state.last_point().ok_or("missing EXEC source parent")?;
    if edge.tip != tip.hash
        || edge.source != point.block
        || edge.preparation != preparation
        || edge.tip_daa != tip.daa_score
        || edge.assignment != epoch.assignment
        || edge.qualification.as_bytes() != rounds.commitment()
        || state.tb1_prepared_mining_pair(preparation, point.block)?.is_none_or(|pair| pair.commitment() != rounds.commitment())
    {
        return Err("EXEC review differs from locally committed preparation".into());
    }
    if !edge.due || (edge.blue, edge.daa) != (blue, daa) {
        return Ok(None);
    }
    let admission = Admission(Some(edge));
    admission.check(state, preparation, rounds, tip.hash, blue, daa)?;
    Ok(Some(admission))
}

pub(super) fn fixed() -> Admission {
    Admission(None)
}
