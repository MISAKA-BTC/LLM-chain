//! Original funded contract openings for the prospective GC2 publication owner.
//! Retained state is data; native history verification grants signing authority.
mod auth_limits;
pub(crate) use auth_limits::MINIMUM_QUALIFICATION_CHECKS;
mod context;
pub use context::Gc2DealerContext;
mod funding;
pub use funding::{FundingSource, VerifiedDealerFunding};
pub mod carrier;
pub use carrier::{Gc2PublicationAction, Gc2PublicationReference};
pub(super) mod transfer;
pub use transfer::{
    Gc2StageDebit, VerifiedGc2StageTransfer, verify_pending_stage_transfer, verify_stage_debit, verify_stage_transfer,
};
pub(super) use transfer::{fold_debit as fold_stage_debit, fold_proposal as fold_stage_proposal};
pub(super) mod payment;
pub use payment::Gc2StagePayment;
pub(super) mod fee_release;
mod stage_funding;
pub use stage_funding::{Gc2StageFunding, relay_funded_stage};

mod authentication;
pub(in crate::palw_state_v2) fn checked_source_body(
    native: &dyn crate::api::ConsensusApi,
    id: crate::Hash64,
) -> std::io::Result<crate::block::Block> {
    authentication::actual_body(native, id)
}

mod c1_registration;
mod history;
mod owner;
mod record;
pub use history::{authenticate_gc2_native_gate_c_release, freeze_statement, with_publication};
pub use history::{reference_payload, with_certificate_assignment, with_paid_gate_c_assignment};
pub use owner::{authenticate_gc2_stage_acceptance, authenticate_gc2_stage_source, prepare_candidate_gc2_stage};
pub use owner::{conditional_stage_owner, may_contain_gc2_stage};
pub use record::{PAID_CERT_LOCATOR_BYTES, paid_vss_action, publication_retained_bytes};
pub use record::{RetainedGateCReleaseOpening, VerifiedGc2DealerStageAcceptanceV1, VerifiedGc2DealerStageV1};
pub(super) use record::{check_calendar_source, conditional_paid_ready_quorum, fold as fold_stage};
mod economic_snapshot;
pub(super) use economic_snapshot::{scan, validate_snapshot};
fn invalid(message: &'static str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message)
}
fn pending(message: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::WouldBlock, message.to_string())
}
