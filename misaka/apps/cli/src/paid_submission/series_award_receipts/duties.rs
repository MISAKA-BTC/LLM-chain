//! Only called after both signed groups and the selected Original match.
//! A local archive transfer is historical and never a selected Court receipt.
use super::{ArchiveBinding, ArchiveDelivery, CliError, Hash64, Moe2AwardReference, Path, Value, error, json, signing_journal};
use kaspa_consensus_core::{palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1, palw_state_v2::Qf1CourtOutcome};

fn archive_history(directory: &Path, binding: Option<&ArchiveBinding>) -> Result<Option<Value>, CliError> {
    let outcome = binding.map(|saved| {
        let expected = serde_json::to_value(saved).map_err(error)?;
        super::super::archive_outcome(&directory.join("archive-delivery.json"), &expected)
    }).transpose()?.flatten();
    // Selection and body reads can overlap an independent archive worker.
    // Never combine its new local handoff with the earlier binding, or
    // report an absent intent if it appeared during the selected review.
    let current = signing_journal::read::<ArchiveBinding>(&ArchiveDelivery::intent_path(directory), 4096)?;
    if current.as_ref() != binding {
        return Err(error("archive duty changed during reward inspection; repeat the selected review"));
    }
    Ok(outcome.map(|record| record["outcome"].clone()))
}

fn material_required(result: std::io::Result<bool>) -> Result<Option<bool>, CliError> {
    match result {
        Ok(required) => Ok(Some(required)),
        Err(why) if why.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
        Err(why) => Err(error(why)),
    }
}

pub(super) async fn selected(
    node: &crate::wallet::NodeView, publication: &kaspa_rpc_core::market_position::PositionPublication,
    view: &PalwStateCarriageVerifiedV1, job: Moe2AwardReference, original: Hash64, work: Option<Hash64>,
    directory: &Path, archive: Option<&ArchiveBinding>,
) -> Result<Value, CliError> {
    let state = &view.state;
    let claim = job.claim;
    let (_, deadline) = state.qf1_original_receipt(claim).filter(|(block, _)| *block == original)
        .ok_or_else(|| error("claim duties differ from the selected Original"))?;
    let seat = kaspa_consensus_core::palw_user_status_v1::palw_selected_review_unit_v1(state, claim, view.parent).map_err(error)?;
    let notice = state.qf1_first_notice(claim);
    if notice.is_some_and(|(_, daa)| daa > view.parent_daa) {
        return Err(error("Court notice postdates the selected state"));
    }
    let v3 = misaka_palw_sdk::resident_job::selected_court_with_payments_v3(
        &node.client, &node.params, publication, view, job, original, work,
    ).await.map_err(error)?;
    let fast = state.fast_court_window(claim).map_err(error)?;
    let outcome = state.qf1_court_outcome(claim).map(|outcome| match outcome {
        Qf1CourtOutcome::Pending => "pending",
        Qf1CourtOutcome::Unverified => "unverified",
        Qf1CourtOutcome::Refuted => "refuted",
        Qf1CourtOutcome::ReplayVerified => "replayVerified",
    });
    // The deadline of the Original is independent of the later Fast Court
    // clock. Never use a legacy DAA fallback to classify a millisecond window.
    let legacy = |end: Option<u64>| end.filter(|_| fast.is_none()).map(|daa| daa.to_string());
    Ok(json!({
        "claim":claim, "close":job.close, "slot":job.slot, "reservation":job.reservation,
        "reviewSeat":seat, "originalBlock":original, "stateParent":view.parent, "stateDaa":view.parent_daa.to_string(), "stateRoot":view.committed_root,
        "originalDeadlineExclusiveDaa":deadline.to_string(), "courtOutcome":outcome,
        "approvalBlock":state.qf1_panel_approval_block(claim), "decisionBlock":state.qf1_court_deciding_block(claim),
        "firstNoticeBlock":notice.map(|(block, _)|block), "firstNoticeDaa":notice.map(|(_, daa)|daa.to_string()),
        "filingEndExclusiveDaa":legacy(state.qf1_filing_end(claim)),
        "hardEndExclusiveDaa":legacy(state.qf1_hard_end(claim)), "materialEndExclusiveDaa":legacy(state.qf1_retention_end(claim)),
        "courtV3":v3, "clock":fast.map(misaka_palw_sdk::resident_job::selected_court_clock),
        "publicOpen":fast.map(|w| w.public_open()), "filingOpen":fast.map(|w| w.filing_open()), "hardOpen":fast.map(|w| w.hard_open()),
        "panelMaterialPending":state.qf1_panel_material_pending(claim),
        "materialRequired":material_required(state.qf1_material_required_at_tip(claim))?,
        "archiveIntent":archive.map(|_|true), "archiveHistory":archive_history(directory, archive)?
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn material_read_wait_is_not_release_or_a_missing_contract() {
        assert_eq!(material_required(Ok(true)).unwrap(), Some(true));
        assert_eq!(material_required(Ok(false)).unwrap(), Some(false));
        assert_eq!(material_required(Err(std::io::ErrorKind::WouldBlock.into())).unwrap(), None);
        assert!(material_required(Err(std::io::ErrorKind::InvalidData.into())).is_err());
    }

    #[test]
    fn archive_history_is_only_for_the_bound_miner_and_original() {
        let h = Hash64::from_u64_word;
        let dir = tempfile::tempdir().unwrap();
        let mut binding = ArchiveBinding { version:1, genesis:h(1), manifest:h(2),
            assignment:super::super::super::Assignment::Exact(h(3)), provider:"127.0.0.1:5000".parse().unwrap(),
            original_sha256:"aa".repeat(32) };
        let record = json!({"binding":binding, "outcome":"archive_delivered"});
        std::fs::write(dir.path().join("archive-delivery.json"), serde_json::to_vec(&record).unwrap()).unwrap();
        assert_eq!(archive_history(dir.path(), None).unwrap(), None);
        signing_journal::retain(&ArchiveDelivery::intent_path(dir.path()), &binding, 4096).unwrap();
        assert_eq!(archive_history(dir.path(), Some(&binding)).unwrap(), Some(json!("archive_delivered")));
        binding.original_sha256 = "bb".repeat(32);
        assert!(archive_history(dir.path(), Some(&binding)).is_err());
    }

    #[test]
    fn archive_intent_cannot_appear_disappear_or_switch_provider_during_reward_review() {
        let h = Hash64::from_u64_word;
        let dir = tempfile::tempdir().unwrap();
        let binding = ArchiveBinding { version: 1, genesis: h(1), manifest: h(2),
            assignment: super::super::super::Assignment::Exact(h(3)), provider: "127.0.0.1:5000".parse().unwrap(),
            original_sha256: "aa".repeat(32) };
        let path = ArchiveDelivery::intent_path(dir.path());
        assert!(archive_history(dir.path(), Some(&binding)).is_err());
        signing_journal::retain(&path, &binding, 4096).unwrap();
        assert!(archive_history(dir.path(), None).is_err());
        assert_eq!(archive_history(dir.path(), Some(&binding)).unwrap(), None);
        let mut changed = binding;
        changed.provider.set_port(5001);
        assert!(archive_history(dir.path(), Some(&changed)).is_err());
    }
}
