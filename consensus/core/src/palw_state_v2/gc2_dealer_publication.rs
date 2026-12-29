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
pub use transfer::{Gc2StageDebit, VerifiedGc2StageTransfer, verify_stage_transfer, verify_pending_stage_transfer, verify_stage_debit};
pub(super) use transfer::{fold_proposal as fold_stage_proposal, fold_debit as fold_stage_debit};
pub(super) mod payment;
pub use payment::Gc2StagePayment;
pub(super) mod fee_release;
mod stage_funding;
pub use stage_funding::{Gc2StageFunding,relay_funded_stage};

mod authentication;
pub(in crate::palw_state_v2) fn checked_source_body(native:&dyn crate::api::ConsensusApi,id:crate::Hash64)
    ->std::io::Result<crate::block::Block>{authentication::actual_body(native,id)}

mod record;
mod c1_registration;
mod owner;
mod history;
pub use owner::{prepare_candidate_gc2_stage,authenticate_gc2_stage_source,authenticate_gc2_stage_acceptance};
pub use owner::{conditional_stage_owner,may_contain_gc2_stage};
pub use history::{freeze_statement,with_publication,authenticate_gc2_native_gate_c_release};
pub use history::{reference_payload,with_paid_gate_c_assignment,with_certificate_assignment};
pub use record::{VerifiedGc2DealerStageV1,VerifiedGc2DealerStageAcceptanceV1,RetainedGateCReleaseOpening};
pub(super) use record::{check_calendar_source, conditional_paid_ready_quorum, fold as fold_stage};
pub use record::{publication_retained_bytes,paid_vss_action,PAID_CERT_LOCATOR_BYTES};
mod economic_snapshot;
pub(super) use economic_snapshot::{scan,validate_snapshot};
fn invalid(message:&'static str)->std::io::Error {std::io::Error::new(std::io::ErrorKind::InvalidData,message)}
fn pending(message:impl std::fmt::Display)->std::io::Error {std::io::Error::new(std::io::ErrorKind::WouldBlock,message.to_string())}
