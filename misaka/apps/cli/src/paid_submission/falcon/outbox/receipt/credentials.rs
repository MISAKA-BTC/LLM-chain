//! Optional, read-only corroboration. A locally retained signature is not
//! evidence of registration. Match it independently at both selected cuts.
use super::*;
use kaspa_consensus_core::pq_accounts::wallet::{Authority, Freeze};
use misaka_palw_sdk::state_carriage_rpc::committed_falcon_credentials;

fn same_key(signed: Authority, registered: Option<Authority>) -> bool {
    signed.falcon.is_some() && !signed.dual_required && registered == Some(signed)
}

// Unlike a signing preflight this must also observe a new account generation
// or a freeze at the selected tip. The signed and accepting parents remain
// separate historical facts if this optional extension cannot be read.
async fn post_state(review: &account::Review<'_>, signed: &Value) -> Result<Option<Value>, CliError> {
    let schedule = review.launch.falcon.ok_or_else(|| error("missing Falcon schedule"))?;
    let registry = review.view.state.kernel_route().ok_or_else(|| error("missing account registry"))?;
    let network = Hash64::from_bytes(registry.header.policy.network_domain);
    let latest = account::selected(review.node, review.pinned, review.daa, network, review.owner, &review.launch).await?;
    let Some(detail) = review.detail(&latest, review.pinned).await? else { return Ok(None) };
    let Some(row) = kaspa_rpc_core::pq_account::credentials::observe(&review.node.client, &latest, &detail, schedule)
        .await.map_err(error)? else { return Ok(None) };
    let after = account::selected(review.node, review.pinned, review.daa, network, review.owner, &review.launch).await?;
    if latest != after || detail.normal_active != latest.normal_active || row.block != latest.selected || row.daa != latest.daa {
        return Err(error("selected account changed during Falcon receipt review"));
    }
    review.stable().await?;
    let mut result = row.display(schedule).map_err(error)?;
    result["matchesSigned"] = json!(&result["credentials"] == signed);
    result["normalActive"] = json!(latest.normal_active);
    result["evmNonce"] = json!(latest.nonce.to_string());
    Ok(Some(result))
}

pub(super) async fn read(review: &account::Review<'_>, intent: &Intent, accepting: Hash64, raw: &[u8]) -> Result<Value, CliError> {
    let unavailable = || error("selected Falcon credentials unavailable");
    let signed = intent.call_review.ok_or_else(unavailable)?.authority;
    let schedule = review.launch.falcon.ok_or_else(unavailable)?;
    let (owner, sender) = misaka_pq_auth::evm::claimed_binding(raw).ok_or_else(unavailable)?;
    if owner != intent.owner || owner != review.owner || schedule.genesis != intent.genesis {
        return Err(unavailable());
    }
    let (original, old_head) = selected_carriage(review.node, intent.selected).await?;
    if (original.parent, original.state_root, original.committed_root, old_head.daa_score)
        != (intent.parent, intent.root, intent.committed_root, intent.daa)
    {
        return Err(unavailable());
    }
    let (accepted, head) = selected_carriage(review.node, accepting).await?;
    // Use the header-committed input for each block, never its tentative
    // post-state. Do not attribute a particular cause to a key transition.
    let check =
        |view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1, daa: u64| -> Result<Value, CliError> {
            let registry = view.state.kernel_route().ok_or_else(unavailable)?;
            let authority = Authority::read(registry, owner, schedule).map_err(error)?;
            if view.parent_daa < review.launch.activation_daa || !same_key(signed, authority) {
                return Err(unavailable());
            }
            let (policy, falcon_key) = registry.evm_binding(owner, sender, Some(schedule)).map_err(error)?.ok_or_else(unavailable)?;
            let ctx = SpendContext {
                genesis: intent.genesis,
                chain_id: EVM_CHAIN_ID,
                daa,
                sender,
                policy,
                falcon: Some(schedule),
                falcon_key,
                normal_active: Freeze::normal_active(registry, &review.launch, daa).map_err(error)?,
            };
            misaka_pq_auth::evm::authorize(raw, &ctx, call_limit()).ok_or_else(unavailable)?;
            committed_falcon_credentials(view, owner, schedule).map_err(error)?.display(schedule, view.parent_daa).map_err(error)
        };
    let prior = check(&original, intent.daa)?;
    let registration = check(&accepted, head.daa_score)?;
    if registration != prior {
        return Err(unavailable());
    }
    let current = committed_falcon_credentials(review.view, owner, schedule)
        .map_err(error)?
        .display(schedule, review.view.parent_daa)
        .map_err(error)?;
    let selected = post_state(review, &registration).await.ok().flatten();
    Ok(json!({
        "selectedPost":selected,
        "scope":"falcon-call-committed-parents","owner":owner,"genesis":intent.genesis,
        "originalSelected":intent.selected,"originalParent":original.parent,"originalRoot":original.state_root,
        "acceptingBlock":accepting,"acceptingParent":accepted.parent,"acceptingRoot":accepted.state_root,
        "signedRegistration":registration,"currentRegistration":current,"matchesCurrentCommitted":registration==current,
        "selected":review.pinned,"parent":review.view.parent,"stateRoot":review.view.state_root,
        "independentRecovery":null,"spendingAuthorized":false
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matching_key_alone_does_not_authenticate_another_account_or_generation() {
        let h = Hash64::from_u64_word;
        let a = Authority { generation: 9, key_commitment: h(1), dual_required: false, falcon: Some((4, h(2))) };
        assert!(same_key(a, Some(a)));
        for other in [
            None,
            Some(Authority { generation: 10, ..a }),
            Some(Authority { key_commitment: h(3), ..a }),
            Some(Authority { falcon: Some((5, h(2))), ..a }),
            Some(Authority { falcon: None, ..a }),
        ] {
            assert!(!same_key(a, other));
        }
    }
}
