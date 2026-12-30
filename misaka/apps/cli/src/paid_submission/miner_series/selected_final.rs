//! An optional ordering constraint on two pre-authorized jobs. Never sign or
//! reconstruct an Original here. Use the retained packet from the first job.
use super::{Assignment, Series, SeriesAssignment, error, signing_journal};
use crate::{CliError, wallet};
use kaspa_consensus_core::{
    Hash64, palw_model_market_v1::moe2::award_reference::Moe2AwardReference, palw_state_v2::PalwChainStateV2, tx::Transaction,
};
use std::path::{Path, PathBuf};

pub(crate) struct Previous {
    output: PathBuf,
    assignment: Hash64,
    authority: Hash64,
}

pub(super) fn sequence(series: &Series, root: &Path) -> Result<Previous, CliError> {
    let [first, next] = series.assignments.as_slice() else { return Err(error("ordered mining requires two authorized Jobs")) };
    let (
        SeriesAssignment::Selected(Assignment::Exact(assignment)),
        SeriesAssignment::Selected(Assignment::Successor { successor_of }),
    ) = (first.assignment, next.assignment)
    else {
        return Err(error("ordered mining requires a selected assignment and its authorized successor"));
    };
    if series.follow_on.is_some()
        || first.shared_exec
        || next.shared_exec
        || assignment == Hash64::default()
        || successor_of == Hash64::default()
    {
        return Err(error("ordered mining requires individual assignment authorizations"));
    }
    Ok(Previous { output: root.join(first.assignment.directory_name()).join("original.json"), assignment, authority: successor_of })
}

impl Previous {
    pub(crate) async fn selected(&self, node: &wallet::NodeView, state: &PalwChainStateV2, slot: u64) -> Result<bool, CliError> {
        let Some(saved) = signing_journal::read::<super::super::SignedStage>(&self.output, 64 << 20)? else {
            return Ok(false);
        };
        let group = saved.transactions.into_iter().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
        let job = Moe2AwardReference::from_transactions(&group).map_err(|why| error(why.reason()))?;
        if saved.genesis != node.params.genesis.hash || job.slot != slot {
            return Err(error("previous Original differs from the authorized genesis or slot"));
        }
        let Some((original, _)) = state.qf1_original_receipt(job.claim) else { return Ok(false) };
        let Some(marker) = state.qf1_final_attempt_owner_for(job).map_err(error)? else { return Ok(false) };
        let receipt = state.fow1_public_final_receipt(&marker.as_bytes()).ok_or_else(|| error("missing selected Final receipt"))?;
        let close = state.tb1_exec_close_receipt(job.close).ok_or_else(|| error("missing previous EXEC close"))?;
        if receipt.claim != job.claim
            || state.tb1_common_preparation_assignment(close.preparation) != Some(self.assignment)
            || state.tb1_cohort_authority(self.assignment).map_err(error)? != Some(self.authority)
        {
            return Err(error("previous selected Final differs from the authorized assignment or Claim"));
        }
        let body = super::super::qf1_source_body(node, state, original).await?;
        if !super::super::contains_signed_group(&body.transactions, &group)
            || Moe2AwardReference::from_transactions(body.transactions.iter()).ok() != Some(job)
        {
            return Err(error("previous selected Original differs from the retained signed packet"));
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_exact_to_selected_successor_may_wait_for_final() {
        let id = Hash64::from_u64_word;
        let job = |assignment| json!({"assignment":assignment,"request":"open","mine_request":"mine"});
        let first = job(json!(id(2)));
        let second = job(json!({"successor_of":id(3)}));
        let valid = |assignments| {
            let series: Series = serde_json::from_value(json!({"genesis":id(1),"assignments":assignments})).unwrap();
            sequence(&series, Path::new("outbox"))
        };
        let prior = valid(json!([first, second])).unwrap();
        assert_eq!(prior.assignment, id(2));
        assert_eq!(prior.authority, id(3));
        assert_eq!(prior.output, Path::new("outbox").join(id(2).to_string()).join("original.json"));
        for invalid in [
            json!([first]),
            json!([second, first]),
            json!([first, first]),
            json!([first, second, second]),
            json!([first, job(json!({"successor_of":Hash64::default()}))]),
        ] {
            assert!(valid(invalid).is_err());
        }
    }
}
