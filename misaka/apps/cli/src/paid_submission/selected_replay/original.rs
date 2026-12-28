//! Recovery of a signed Original. A live receipt and a dispatch grant
//! have different evidence requirements, even for the same Claim.
use super::{CliError, Hash64, Moe2AwardReference, SignedStage, Transaction, error, read_with_transport_retry, wallet, worker_sink};
use super::super::{CarrierScan, checked_carrier_header, replace_review_child};
use kaspa_consensus_core::palw_tb1::qf1_original_carrier;
use kaspa_rpc_core::api::rpc::RpcApi;

pub(in crate::paid_submission) fn signed_deadline(
    chain: &[u8; 64], group: &[Transaction], job: Moe2AwardReference,
) -> Result<Option<u64>, CliError> {
    use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource;
    let source = Moe2AwardSource::from_transactions(group).map_err(|e| error(e.reason()))?;
    if source.reference != job { return Err(error("Original differs from its retained Job")); }
    // Historical references without a signed registration cannot replace
    // the operator's original review. Keep them on the pinned path.
    let Some(context) = source.registration_context() else { return Ok(None) };
    if !(3..=4).contains(&group.len()) { return Ok(None); }
    let registration = kaspa_consensus_core::palw_tb1::exec_registration::ExecRegistration::inspect_context(context)
        .map_err(|_| error("invalid Original EXEC context"))?;
    if !registration.ticket_qualified_panel { return Ok(None); }
    let (claim, deadline) = qf1_original_carrier::winner_packet_terms(chain, group).map_err(error)?;
    if claim != job.claim || deadline == 0 { return Err(error("invalid signed Original deadline or Claim")); }
    Ok(Some(deadline))
}

pub(in crate::paid_submission) fn review_deadline(signed: Option<u64>, registered: Option<u64>) -> Result<Option<u64>, CliError> {
    if signed.zip(registered).is_some_and(|(a, b)| a != b) || signed.or(registered) == Some(0) {
        return Err(error("Original deadline differs from the selected registration or is zero"));
    }
    Ok(signed.or(registered))
}

pub(in crate::paid_submission) fn check_context(
    retained: Option<&[u8]>, selected: &[u8], signed_deadline: Option<u64>, selected_deadline: u64,
) -> Result<(), CliError> {
    if retained.is_some_and(|context| context != selected)
        || signed_deadline.is_some_and(|deadline| deadline != selected_deadline || retained.is_none()) {
        return Err(error("selected EXEC registration differs from the signed Original context or deadline"));
    }
    Ok(())
}

// The registration follower has already validated the selected certificate.
// A standalone watcher can instead authenticate its signed winner context.
// Without either source, require the exact historical carriage as before.
pub(in crate::paid_submission) async fn initial_review(
    ctx: &crate::node::Ctx, node: &mut wallet::NodeView, stage: &SignedStage, job: Moe2AwardReference,
    certified: Option<Hash64>, deadline: Option<u64>, mut turn: Option<&mut super::super::registration_resume::SignedTurn>,
) -> Result<Option<kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1>, CliError> {
    use super::super::{detached_original_exec, registration_resume, selected_carriage};
    if certified.is_none() && deadline.is_none() {
        let (historical, _) = selected_carriage(node, stage.pinned_block).await?;
        if historical.parent != stage.source_parent { return Err(error("Original review parent changed")); }
        return Ok(Some(historical));
    }
    let mut reported = None;
    loop {
        let read = async {
            let tip = worker_sink(node).await?;
            super::Review::open(node, tip).await
        }.await;
        let review = match read {
            Ok(Some(review)) => review,
            Ok(None) => {
                if registration_resume::idle(node, turn.as_deref_mut(), 500).await { return Ok(None); }
                continue;
            }
            Err(e) if e.code == crate::exit::CONNECTION => {
                if turn.as_ref().is_some_and(|turn| turn.has_peer)
                    && registration_resume::idle(node, turn.as_deref_mut(), 500).await { return Ok(None); }
                *node = super::reconnect_follower(ctx, node).await?;
                continue;
            }
            Err(e) => return Err(e),
        };
        let tip = review.tip;
        let (view, header) = match selected_carriage(node, tip).await {
            Ok(pair) => pair,
            Err(e) => {
                if !review.current(node).await? {
                    if registration_resume::idle(node, turn.as_deref_mut(), 500).await { return Ok(None); }
                    continue;
                }
                return Err(e);
            }
        };
        if !review.matches_header(&header) || (tip == stage.pinned_block && view.parent != stage.source_parent) {
            return Err(error("Original review differs from the selected header or retained parent"));
        }
        if !review.current(node).await? {
            if registration_resume::idle(node, turn.as_deref_mut(), 500).await { return Ok(None); }
            continue;
        }
        let Err(cause) = view.state.read_certified_exec(view.parent, job.close) else { return Ok(Some(view)) };
        let Some((deadline, reason)) = deadline.and_then(|end|
            detached_original_exec(&cause, job.close, view.parent, view.parent_daa, end).map(|reason| (end, reason))
        ) else {
            return Err(error(format!("Original initial EXEC review stopped: {cause}; retain signed packet and attempt guards")));
        };
        if reported != Some((tip, reason)) {
            eprintln!("{}", serde_json::json!({"outcome":"original_reconciliation_pending","reason":reason,
                "claim":job.claim,"slot":job.slot,"execClose":job.close,"certificate":certified,
                "reviewBlock":stage.pinned_block,"reviewParent":stage.source_parent,
                "sink":tip,"stateParent":view.parent,"stateRoot":view.committed_root,"stateDaa":view.parent_daa.to_string(),
                "deadlineExclusiveDaa":deadline.to_string(),"newSignatures":0,
                "resumeCondition":"reselect-original-exec-certificate"}));
            reported = Some((tip, reason));
        }
        if registration_resume::idle(node, turn.as_deref_mut(), 1000).await { return Ok(None); }
    }
}

fn can_replace(pin: Hash64, parent: Hash64, sink: Hash64, removed: &[Hash64], child: Option<Hash64>) -> bool {
    removed == [pin] && parent != sink && pin != sink && parent != pin
        && child.is_some_and(|child| child != parent && child != pin)
}

/// Never grant a send from just the current EXEC certificate. Revalidate
/// the signed origin and, on a one-child reorg, both commitments. The
/// submission path independently scans the full accepted-ID history.
pub(in crate::paid_submission) async fn history_wait(
    node: &wallet::NodeView, stage: &SignedStage, sink: Hash64, signed: bool,
) -> Result<Option<&'static str>, CliError> {
    let pin = stage.pinned_block;
    let parent = stage.source_parent;
    let old = match read_with_transport_retry(|| node.client.get_block(pin, false)).await {
        Ok(block) => block,
        Err(_) => return Ok(Some("original-review-header-unavailable")),
    };
    let selected = old.verbose_data.as_ref().ok_or_else(|| error("missing Original review branch"))?.is_chain_block;
    if selected {
        checked_carrier_header(old, parent, pin, true)?;
        return Ok(None);
    }
    checked_carrier_header(old.clone(), parent, pin, false)?;
    if !signed { return Ok(Some("original-review-detached")); }
    let mut page = match read_with_transport_retry(|| node.client.get_virtual_chain_from_block(pin, true, None)).await {
        Ok(page) => page,
        Err(_) => return Ok(Some("original-review-path-unavailable")),
    };
    let child = page.added_chain_block_hashes.first().copied();
    if !can_replace(pin, parent, sink, &page.removed_chain_block_hashes, child) {
        return Ok(Some("original-review-detached"));
    }
    let child = child.ok_or_else(|| error("missing Original review sibling"))?;
    let sibling = match read_with_transport_retry(|| node.client.get_block(child, false)).await {
        Ok(block) => block,
        Err(_) => return Ok(Some("original-review-sibling-unavailable")),
    };
    replace_review_child(&mut CarrierScan::new(pin, sink), &mut page, parent, old, sibling)?;
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_bootstrap_uses_one_authenticated_deadline_without_extending_it() {
        for (signed, registered) in [(Some(55), None), (None, Some(55)), (Some(55), Some(55))] {
            assert_eq!(review_deadline(signed, registered).unwrap(), Some(55));
        }
        assert_eq!(review_deadline(None, None).unwrap(), None);
        assert!(review_deadline(Some(55), Some(56)).is_err());
        assert!(review_deadline(Some(56), Some(55)).is_err());
        assert!(review_deadline(None, Some(0)).is_err());
    }

    #[test]
    fn original_receipt_needs_the_same_registration_and_signed_deadline() {
        let context = b"same registered job";
        assert!(check_context(Some(context), context, Some(55), 55).is_ok());
        assert!(check_context(Some(context), b"another job", Some(55), 55).is_err());
        assert!(check_context(Some(context), context, Some(55), 56).is_err());
        assert!(check_context(None, context, Some(55), 55).is_err());
        assert!(check_context(None, context, None, 55).is_ok());
    }

    #[test]
    fn original_reselection_never_uses_a_deeper_reorg_or_missing_child() {
        let [pin, parent, child, next] = [1, 2, 3, 4].map(Hash64::from_u64_word);
        assert!(can_replace(pin, parent, child, &[pin], Some(child)));
        assert!(can_replace(pin, parent, next, &[pin], Some(child)));
        assert!(!can_replace(pin, parent, next, &[pin, parent], Some(child)));
        assert!(!can_replace(pin, parent, parent, &[pin], None));
        assert!(!can_replace(pin, parent, child, &[pin], Some(parent)));
        assert!(!can_replace(pin, parent, pin, &[pin], Some(child)));
    }
}
