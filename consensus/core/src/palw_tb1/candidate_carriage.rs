//! Primary transition carriers of the isolated TB1 candidate. Release
//! batches, public VSS/Ready and the separate MOE2 source reference are
//! supporting data and do not select a transition in the current block.
use super::{
    bootstrap, exec_close_carrier, panel_material, panel_mismatch, panel_policy, panel_reply_carrier, publication,
    qf1_original_carrier, qf1_terminal_carrier,
};
use crate::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction};

const TRANSITION_TAGS: [&[u8; 8]; 11] = [
    bootstrap::CARRIER,
    exec_close_carrier::EXEC_CLOSE_CARRIER_TAG,
    panel_policy::PANEL_CLOSE_TAG,
    publication::EXEC_CERTIFICATE_TAG,
    publication::PANEL_CERTIFICATE_TAG,
    qf1_original_carrier::TAG,
    panel_reply_carrier::TAG,
    panel_material::REQUEST_TAG,
    panel_material::REPLY_TAG,
    panel_mismatch::TAG,
    qf1_terminal_carrier::TAG,
];

#[derive(Debug, PartialEq, Eq)]
pub struct ConflictingTransitionCarriers;

/// Identify whether a candidate carries a primary transition, with at most
/// one carrier. Count reserved tags even when their payload is malformed.
pub fn private_tb1_transition_carried(transactions: &[Transaction]) -> Result<bool, ConflictingTransitionCarriers> {
    private_tb1_transition_tag(transactions).map(|tag| tag.is_some())
}

pub fn private_tb1_transition_tag(transactions: &[Transaction]) -> Result<Option<&[u8; 8]>, ConflictingTransitionCarriers> {
    private_transition_tag(transactions, false)
}

pub fn private_transition_tag(
    transactions: &[Transaction],
    mad2_assigned: bool,
) -> Result<Option<&[u8; 8]>, ConflictingTransitionCarriers> {
    admission_transition_tag(transactions, mad2_assigned, false)
}

pub fn admission_transition_tag(
    transactions: &[Transaction],
    mad2_assigned: bool,
    common: bool,
) -> Result<Option<&[u8; 8]>, ConflictingTransitionCarriers> {
    profile_transition_tag(transactions, mad2_assigned, common, false)
}

pub fn profile_transition_tag(
    transactions: &[Transaction],
    mad2_assigned: bool,
    common: bool,
    public_material: bool,
) -> Result<Option<&[u8; 8]>, ConflictingTransitionCarriers> {
    transition_tag_for_profile(transactions, mad2_assigned, common, public_material, false)
}

pub fn transition_tag_for_profile(
    transactions: &[Transaction],
    mad2_assigned: bool,
    common: bool,
    public_material: bool,
    scoped_safety: bool,
) -> Result<Option<&[u8; 8]>, ConflictingTransitionCarriers> {
    transition_tag_with_split(transactions, mad2_assigned, common, public_material, scoped_safety, false)
}

/// Court body that must land on the Claim's reserved marker turn.
/// EXEC close, certificates, Original, Final and MOE3 award are primary
/// markers too, and are not restricted to that turn.
pub fn is_court_transport_tag(tag: &[u8; 8]) -> bool {
    tag == super::split_filing::TAG
        || tag == qf1_terminal_carrier::TAG
        || tag == qf1_terminal_carrier::PARAMETER_TAG
        || tag == panel_material::REQUEST_TAG
        || tag == panel_material::REPLY_TAG
        || tag == panel_material::PUBLIC_END_REQUEST_TAG
        || tag == panel_mismatch::TAG
}

pub fn is_primary_transition_tag(
    tag: &[u8; 8],
    mad2_assigned: bool,
    common: bool,
    public_material: bool,
    scoped_safety: bool,
    split: bool,
) -> bool {
    TRANSITION_TAGS.contains(&tag)
        || (scoped_safety
            && common
            && [
                super::mad2_admission::control::SCOPED_TAG,
                super::mad2_rotation::TAG,
                super::mad2_admission::SETTLED_TAG,
                super::mad2_admission::MEMBER_TAG,
                super::mad2_admission::COMMIT_TAG,
                super::mad2_admission::EVIDENCE_TAG,
            ]
            .contains(&tag))
        || (common && public_material && tag == super::qf1_work_carrier::FINAL_TAG)
        || (common && tag == crate::palw_state_v2::moe3_award::TAG)
        || (public_material && (tag == panel_material::PUBLIC_END_REQUEST_TAG || tag == qf1_terminal_carrier::PARAMETER_TAG))
        || (public_material && split && tag == super::split_filing::TAG)
        || (common
            && [
                super::mad2_admission::service::TAG,
                super::mad2_admission::PROPOSAL_TAG,
                super::mad2_admission::QUORUM_TAG,
                super::mad2_admission::control::TAG,
                super::mad2_admission::review::TAG,
                super::mad2_admission::retirement::TAG,
            ]
            .contains(&tag))
        || (mad2_assigned
            && [super::mad2_authority::TAG, super::mad2_proposal::TAG, super::mad2_quorum::TAG, super::mad2_quorum::LEGACY_TAG]
                .contains(&tag))
}

/// The primary marker of one lifecycle transaction, using the same tag set as block admission.
pub fn transaction_primary_tag<'a>(
    tx: &'a Transaction,
    mad2_assigned: bool,
    common: bool,
    public_material: bool,
    scoped_safety: bool,
    split: bool,
) -> Option<&'a [u8; 8]> {
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return None;
    }
    let tag = tx.payload.first_chunk::<8>()?;
    is_primary_transition_tag(tag, mad2_assigned, common, public_material, scoped_safety, split).then_some(tag)
}

pub fn transition_tag_with_split(
    transactions: &[Transaction],
    mad2_assigned: bool,
    common: bool,
    public_material: bool,
    scoped_safety: bool,
    split: bool,
) -> Result<Option<&[u8; 8]>, ConflictingTransitionCarriers> {
    let mut carriers =
        transactions.iter().filter_map(|tx| transaction_primary_tag(tx, mad2_assigned, common, public_material, scoped_safety, split));
    let tag = carriers.next();
    if carriers.next().is_some() {
        return Err(ConflictingTransitionCarriers);
    }
    Ok(tag)
}

/// New native transitions use their own prior-ledger authority. Callers enable
/// this set only under the adopted MinimalGC2 profile; old profile tag rules
/// and coinbase marker interpretation therefore remain unchanged.
pub fn minimal_transition_tag(tx: &Transaction) -> Option<&[u8; 8]> {
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return None;
    }
    let tag = tx.payload.first_chunk::<8>()?;
    let reserved: &[&[u8; 8]] = &[
        crate::palw_fast_final600::cycle::LEASE_TAG,
        crate::palw_fast_final600::offer::TAG,
        crate::palw_fast_final600::offer::REVIEW_TAG,
        crate::palw_state_v2::fast_jobs::execution::TAG,
        super::fast_cycle_vss::PUBLIC_TAG,
        super::fast_cycle_vss::READY_TAG,
        super::fast_cycle_release::SHORT_TAG,
        super::fast_cycle_release::RELEASE_TAG,
        super::fast_cycle_release::CERTIFICATE_TAG,
        crate::palw_minimal_review_v1::operator::TAG,
        crate::palw_minimal_review_v1::miner::MINER_ADMISSION_TAG,
        crate::palw_minimal_review_v1::APPROVAL_TAG,
        crate::palw_minimal_review_v1::court::WORK_FAULT_TAG,
    ];
    reserved.contains(&tag).then_some(tag)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::Transaction;

    fn carrier(tag: &[u8; 8]) -> Transaction {
        Transaction::new_non_finalized(0, Vec::new(), Vec::new(), 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, tag.to_vec())
    }

    #[test]
    fn supplier_template_keeps_only_the_booked_reference_and_reply() {
        use crate::Hash64;
        use crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
        let reference = |claim| {
            let payload = Moe2AwardReference {
                claim: Hash64::from_u64_word(claim),
                attempt: [1; 32],
                close: Hash64::from_u64_word(2),
                slot: claim,
                reservation: Hash64::from_u64_word(3),
            }
            .encode();
            Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload.to_vec())
        };
        let own = reference(4);
        let other = reference(5);
        let mut reply = carrier(panel_material::REPLY_TAG);
        reply.finalize();
        use crate::tx::{TransactionInput, TransactionOutpoint};
        let inputs = [TransactionOutpoint::new(reply.id(), 0), TransactionOutpoint::new(own.id(), 1)];
        let pair = panel_material::ScheduledSupplierPair { reply: reply.id(), reference: own.id(), inputs };
        for input in inputs {
            let mut spends_reserved = carrier(super::super::panel_payee::TAG);
            spends_reserved.inputs.push(TransactionInput::new(input, vec![], 0, 1));
            spends_reserved.finalize();
            assert!(pair.conflicts(&spends_reserved, false));
        }
        let mut competing = carrier(exec_close_carrier::EXEC_CLOSE_CARRIER_TAG);
        competing.finalize();
        let mut payee = carrier(super::super::panel_payee::TAG);
        payee.finalize();
        let candidates = [other, competing, reply, payee, own];
        let kept: Vec<_> = candidates
            .into_iter()
            .filter(|tx| !pair.conflicts(tx, transaction_primary_tag(tx, true, true, true, true, true).is_some()))
            .collect();
        assert_eq!(kept.len(), 3);
        assert_eq!(Moe2AwardReference::from_transactions(&kept).unwrap().slot, 4);
        assert_eq!(transition_tag_with_split(&kept, true, true, true, true, true).unwrap(), Some(panel_material::REPLY_TAG));
    }

    #[test]
    fn admission_and_template_share_one_primary_marker_per_block() {
        let flags = (true, true, true, true, true);
        let exec = carrier(exec_close_carrier::EXEC_CLOSE_CARRIER_TAG);
        let original = carrier(qf1_original_carrier::TAG);
        let payee = carrier(super::super::panel_payee::TAG);
        assert!(transaction_primary_tag(&exec, flags.0, flags.1, flags.2, flags.3, flags.4).is_some());
        assert!(transaction_primary_tag(&payee, flags.0, flags.1, flags.2, flags.3, flags.4).is_none());
        assert!(transition_tag_with_split(&[exec, original], flags.0, flags.1, flags.2, flags.3, flags.4).is_err());
        assert!(
            transition_tag_with_split(
                &[carrier(exec_close_carrier::EXEC_CLOSE_CARRIER_TAG), payee],
                flags.0,
                flags.1,
                flags.2,
                flags.3,
                flags.4,
            )
            .is_ok()
        );
        let split = carrier(super::super::split_filing::TAG);
        assert!(transaction_primary_tag(&split, false, false, true, false, true).is_some());
        assert!(transaction_primary_tag(&split, false, false, true, false, false).is_none());
        assert!(is_primary_transition_tag(super::super::qf1_work_carrier::FINAL_TAG, false, true, true, false, false));
        assert!(!is_primary_transition_tag(super::super::qf1_work_carrier::FINAL_TAG, false, false, true, false, false));
        assert!(is_court_transport_tag(super::super::split_filing::TAG));
        assert!(is_court_transport_tag(qf1_terminal_carrier::TAG));
        assert!(!is_court_transport_tag(exec_close_carrier::EXEC_CLOSE_CARRIER_TAG));
        assert!(!is_court_transport_tag(super::super::qf1_work_carrier::FINAL_TAG));
    }
}
