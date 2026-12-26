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
                    && matches_candidate(
                        edge,
                        tip,
                        state.last_point().map(|p| p.block),
                        preparation,
                        r.schedule_id,
                        rounds.commitment(),
                        (blue, daa),
                        (r.close_blue_score, r.release_from_daa, r.deadline_exclusive_daa),
                    )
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

#[allow(clippy::too_many_arguments)]
fn matches_candidate(
    edge: ExecEdge,
    tip: Hash64,
    source: Option<Hash64>,
    preparation: Hash64,
    assignment: [u8; 64],
    qualification: [u8; 64],
    clock: (u64, u64),
    calendar: (u64, u64, u64),
) -> bool {
    let (floor, release, end) = calendar;
    edge.due
        && edge.tip == tip
        && Some(edge.source) == source
        && edge.preparation == preparation
        && edge.assignment.as_bytes() == assignment
        && edge.qualification.as_bytes() == qualification
        && (edge.blue, edge.daa) == clock
        && edge.blue >= floor
        && edge.tip_daa <= edge.daa
        && edge.daa < release
        && release < end
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn observed_exec_is_pinned_to_one_candidate_and_preparation() {
        let id = Hash64::from_u64_word;
        let e = ExecEdge {
            tip: id(1),
            source: id(2),
            preparation: id(3),
            assignment: id(4),
            qualification: id(5),
            tip_daa: 20,
            blue: 700,
            daa: 21,
            due: true,
        };
        let matches =
            |v| matches_candidate(v, id(1), Some(id(2)), id(3), id(4).as_bytes(), id(5).as_bytes(), (700, 21), (200, 22, 25));
        assert!(matches(e));
        for other in [
            ExecEdge { tip: id(9), ..e },
            ExecEdge { source: id(9), ..e },
            ExecEdge { preparation: id(9), ..e },
            ExecEdge { assignment: id(9), ..e },
            ExecEdge { qualification: id(9), ..e },
            ExecEdge { due: false, ..e },
            ExecEdge { blue: 701, ..e },
            ExecEdge { daa: 20, ..e },
            ExecEdge { tip_daa: 22, ..e },
        ] {
            assert!(!matches(other));
        }
    }
    #[test]
    fn selected_exec_keeps_original_deadlines_and_blue_floor() {
        let id = Hash64::from_u64_word;
        let e = ExecEdge {
            tip: id(1),
            source: id(2),
            preparation: id(3),
            assignment: id(4),
            qualification: id(5),
            tip_daa: 20,
            blue: 200,
            daa: 20,
            due: true,
        };
        let check =
            |calendar| matches_candidate(e, id(1), Some(id(2)), id(3), id(4).as_bytes(), id(5).as_bytes(), (200, 20), calendar);
        assert!(check((200, 21, 22)));
        assert!(!check((201, 21, 22)));
        assert!(!check((200, 20, 22)));
        assert!(!check((200, 21, 21)));
    }
}
