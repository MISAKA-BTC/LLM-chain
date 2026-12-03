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

pub fn admission_transition_tag(transactions: &[Transaction], mad2_assigned: bool, common: bool) -> Result<Option<&[u8; 8]>, ConflictingTransitionCarriers> {
    profile_transition_tag(transactions, mad2_assigned, common, false)
}

pub fn profile_transition_tag(transactions: &[Transaction], mad2_assigned: bool, common: bool, public_material: bool) -> Result<Option<&[u8; 8]>, ConflictingTransitionCarriers> {
    transition_tag_for_profile(transactions, mad2_assigned, common, public_material, false)
}

pub fn transition_tag_for_profile(transactions: &[Transaction], mad2_assigned: bool, common: bool, public_material: bool,
    scoped_safety: bool) -> Result<Option<&[u8; 8]>, ConflictingTransitionCarriers> {
    transition_tag_with_split(transactions,mad2_assigned,common,public_material,scoped_safety,false)
}

pub fn transition_tag_with_split(transactions:&[Transaction],mad2_assigned:bool,common:bool,public_material:bool,
    scoped_safety:bool,split:bool)->Result<Option<&[u8;8]>,ConflictingTransitionCarriers>{
    let mut carriers = transactions
        .iter()
        .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE)
        .filter_map(|tx| tx.payload.first_chunk::<8>())
        .filter(|tag| {
            TRANSITION_TAGS.contains(tag)
                || (scoped_safety && common && [super::mad2_admission::control::SCOPED_TAG, super::mad2_rotation::TAG, super::mad2_admission::SETTLED_TAG, super::mad2_admission::MEMBER_TAG, super::mad2_admission::COMMIT_TAG, super::mad2_admission::EVIDENCE_TAG].contains(tag))
                || (common && public_material && *tag == super::qf1_work_carrier::FINAL_TAG)
                || (common && *tag == crate::palw_state_v2::moe3_award::TAG)
                || (public_material && matches!(*tag, panel_material::PUBLIC_END_REQUEST_TAG | qf1_terminal_carrier::PARAMETER_TAG))
                || (public_material && split && *tag == super::split_filing::TAG)
                || (common && [super::mad2_admission::service::TAG, super::mad2_admission::PROPOSAL_TAG, super::mad2_admission::QUORUM_TAG, super::mad2_admission::control::TAG, super::mad2_admission::review::TAG, super::mad2_admission::retirement::TAG].contains(tag))
                || (mad2_assigned
                    && [
                        super::mad2_authority::TAG,
                        super::mad2_proposal::TAG,
                        super::mad2_quorum::TAG,
                        super::mad2_quorum::LEGACY_TAG,
                    ]
                    .contains(tag))
        });
    let tag = carriers.next();
    if carriers.next().is_some() {
        return Err(ConflictingTransitionCarriers);
    }
    Ok(tag)
}
