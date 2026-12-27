//! The selected parent can change after an offline opening was generated.
//! Recheck before spending the ordinary lifecycle fee, including journal retries.
use crate::{CliError, wallet::NodeView};
use kaspa_consensus_core::{Hash64, palw_state_v2::PalwConsensusObjectV2 as Object};
use kaspa_rpc_core::api::rpc::RpcApi;

type Clock = (Hash64, u64);

fn error(why: impl std::fmt::Display) -> CliError {
    CliError::generic(why.to_string())
}

pub(super) async fn current(node: &NodeView, clock: Option<Clock>) -> Result<(), CliError> {
    if let Some(expected) = clock {
        let dag = node.client.get_block_dag_info().await.map_err(error)?;
        if expected != (dag.sink, dag.virtual_daa_score) {
            return Err(error("reporter inclusion clock changed before submission"));
        }
    }
    Ok(())
}

pub(super) async fn review<'a>(
    node: &NodeView,
    objects: impl IntoIterator<Item = &'a Object>,
    pin: Option<Hash64>,
) -> Result<Option<Clock>, CliError> {
    let objects: Vec<_> =
        objects.into_iter().filter(|o| matches!(o, Object::ReporterCommitted { .. } | Object::ReporterRevealed { .. })).collect();
    if objects.is_empty() || node.params.palw_tb1_panel_policy_at(node.virtual_daa).is_none() {
        return Ok(None);
    }
    let dag = node.client.get_block_dag_info().await.map_err(error)?;
    if pin.is_some_and(|expected| expected != dag.sink) {
        return Err(error("reporter reviewed tip is no longer selected"));
    }
    let (view, _) = crate::paid_submission::selected_carriage(node, dag.sink).await?;
    let mut seen = std::collections::HashSet::new();
    for object in objects {
        let id = match object {
            Object::ReporterCommitted { commitment, reporter, .. } => {
                (false, kaspa_consensus_core::palw_state_v2::palw_reporter_commit_slot_v1(commitment, reporter))
            }
            Object::ReporterRevealed { offence_key, .. } => (true, *offence_key),
            _ => unreachable!(),
        };
        if !seen.insert(id) {
            return Err(error("duplicate Court reward object in one fee batch"));
        }
        misaka_palw_sdk::paid_court::reporter::preflight_object(&node.params, &view.state, dag.virtual_daa_score, object)
            .map_err(error)?;
    }
    let clock = Some((dag.sink, dag.virtual_daa_score));
    current(node, clock).await?;
    Ok(clock)
}
