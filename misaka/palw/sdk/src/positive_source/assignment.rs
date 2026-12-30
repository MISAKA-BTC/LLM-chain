//! Read the pre-Case poster return from the same committed parent used
//! by the carriage reader. No transaction, signing intent or live UTXO.
use super::*;
use kaspa_consensus_core::{
    config::params::Params,
    header::Header,
    palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2,
    palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    palw_state_proof_v1::state_root_of_pinned_header_v1,
    palw_state_v2::{UnusedAssignmentRefundQuoteV2, unused_assignment_refund_quote_v2},
};
use kaspa_rpc_core::RpcHeader;
pub use misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2;
use misaka_palw_positive_contract::{assignment::AssignmentId, identity::Digest};

fn changed() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Assignment quote differs from the committing header or its parent")
}

fn quote_clock(selected: &RpcHeader, parent: Hash64, parent_daa: u64, committed_root: Hash64) -> io::Result<u64> {
    let header = Header::try_from(selected).map_err(|_| changed())?;
    if parent_daa > header.daa_score
        || state_root_of_pinned_header_v1(&header, selected.hash).map_err(|_| changed())? != committed_root
        || !header.parents_by_level.get(0).is_some_and(|parents| parents.contains(&parent))
    {
        return Err(changed());
    }
    Ok(header.daa_score)
}

/// The selected header supplies the quote clock. It commits to its parent's
/// post-state, so neither this view nor this amount establishes that the
/// deposit is still unspent at the selected tip. Check selection and import
/// again after the read.
pub fn committed_assignment_refund_quote(
    params: &Params,
    view: &PalwStateCarriageVerifiedV1,
    selected: &RpcHeader,
    assignment: Hash64,
) -> io::Result<UnusedAssignmentRefundQuoteV2> {
    let now = quote_clock(selected, view.parent, view.parent_daa, view.committed_root)?;
    if assignment == Hash64::default()
        || view.state.last_point().map(|p| (p.block, p.daa_score)) != Some((view.parent, view.parent_daa))
    {
        return Err(changed());
    }
    // Rebuild both roots from the same state. Public DTO fields alone do not bind a quote to the header.
    let opening = PalwCommittedOpeningV2::of(&view.state, params).ok_or_else(changed)?;
    if opening.inner_root != view.state_root || opening.committed_root() != view.committed_root {
        return Err(changed());
    }
    let quote = unused_assignment_refund_quote_v2(&view.state, AssignmentId(Digest(assignment.as_bytes())), now)
        .map_err(|e| io::Error::other(e.to_string()))?;
    if quote.receipt.origin.accepted_daa > view.parent_daa {
        return Err(changed());
    }
    Ok(quote)
}

#[cfg(test)]
#[test]
fn assignment_refund_clock_uses_the_header_that_committed_the_selected_parent() {
    let h = Hash64::from_u64_word;
    let parent = h(1);
    let root = h(2);
    let mut header = Header::new_finalized(
        1,
        vec![vec![parent]].try_into().unwrap(),
        h(3),
        h(4),
        h(5),
        1,
        0x1d00ffff,
        0,
        kaspa_consensus_core::pow_layer0::POW_ALGO_ID_PALW_COMMITTED_V2,
        91,
        0u64.into(),
        0,
        h(6),
    )
    .with_palw_state_root(root);
    header.finalize();
    let mut selected = RpcHeader::from(&header);
    assert_eq!(quote_clock(&selected, parent, 90, root).unwrap(), 91);
    assert!(quote_clock(&selected, parent, 92, root).is_err());
    assert!(quote_clock(&selected, selected.hash, 90, root).is_err());
    assert!(quote_clock(&selected, parent, 90, h(7)).is_err());
    selected.daa_score += 1;
    assert!(quote_clock(&selected, parent, 90, root).is_err());
}
