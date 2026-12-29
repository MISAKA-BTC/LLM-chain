//! Read-only connection from an actual native consensus session to the Miner
//! responder. DTOs and arbitrary implementations are not native authority.
//! The production implementation has a private constructor in consensus and
//! rechecks its selected state/accepted prefix before EVERY authorize/status.
//! Kaspad obtains it from its actual ConsensusProxy, never from peer DTOs.
use crate::{BlockHash, Hash64};
use misaka_palw_positive_contract::messages::{AggregateBudget, MinerDataStatus, MinerResultCommit, SourceRequest};

/// Native-resolved snapshot identity; not a peer's branch label or a credit
/// token. Generation comes from the actual native/import owner, not a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositiveSourceViewIdV2 {
    pub selected_parent: BlockHash,
    pub state_root: Hash64,
    pub accepted_prefix: Hash64,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositiveSourceReadBoundsV2 {
    pub source_units: u64,
    pub max_unit_bytes: u64,
    pub work_per_read: u64,
    pub budget: AggregateBudget,
    pub now: u64,
    /// Exclusive service-duty cutoff, independently of funding admission expiry.
    pub cutoff: u64,
}

/// Per-unit G14 geometry. Raw unique source data and transmitted authenticated
/// opening bytes are different budget dimensions, including at a short tail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositiveSourceUnitBoundsV2 {
    pub data_bytes: u64,
    /// Upper bound for this existing raw G14 response body. Native outer
    /// framing/signatures/carriers are charged separately by the native quote.
    pub body_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositiveSourceReadErrorV2 {
    Unavailable,
    Inactive,
    Missing,
    Binding,
    StaleView,
    Range,
    Deadline,
    Budget,
    UnsupportedSource,
}

/// Position is the index in the validated op12 receipt vector. The same
/// index in the actual carrier pays the worker, even for equal prices.
/// This historical output may itself already have been spent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositiveSourceTransferV2 {
    pub accepted: misaka_palw_positive_contract::rows::AcceptedMaterial,
    pub debit: crate::tx::TransactionOutpoint,
    pub output: crate::tx::TransactionOutpoint,
}

/// Own-node observation only. Requested-but-unanswered work is reserved,
/// never a payable receipt or a determination of nonperformance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositiveSourceChargeV2 {
    Reserved,
    Earned {
        duty: misaka_palw_positive_contract::rows::AcceptedMaterial,
        response: misaka_palw_positive_contract::rows::AcceptedMaterial,
        payment: Option<PositiveSourceTransferV2>,
    },
}

/// Reconstitute native IDs for bounded observation without accepting
/// serialized duties or monetary assertions from a remote reader.
pub fn source_ids(
    request: Hash64,
    result: Hash64,
) -> (misaka_palw_positive_contract::identity::RequestId, misaka_palw_positive_contract::identity::ResultId) {
    use misaka_palw_positive_contract::identity::{Digest, RequestId, ResultId};
    (RequestId(Digest(request.as_bytes())), ResultId(Digest(result.as_bytes())))
}

/// Facts only. No combination of these observations authorizes a release.
/// The r1 admission and relation charges have no signed provider preimage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PositiveSourceCloseV2 {
    pub now_daa: u64,
    pub retention_until_daa: u64,
    pub maturity_daa: u64,
    pub pending_fraud: bool,
    pub prosecution_through_daa: Option<u64>,
    pub certification: SourceCertificationV2,
    pub unassigned_admission: bool,
    pub unassigned_record_bytes: u64,
    pub unassigned_relations: u64,
    pub retained_capital: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SourceCertificationV2 {
    Unavailable,
    Pending,
    DecisionRecorded,
    AwaitingRelease,
    ReleaseRecorded,
}

/// Recomputed after each selected-branch or import change. Two overlapping
/// requests can refer to the very same (case, kind, source, unit) receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositiveSourcePaymentV2 {
    pub assignment: misaka_palw_positive_contract::assignment::AssignmentId,
    pub request: SourceRequest,
    pub result: misaka_palw_positive_contract::identity::ResultId,
    pub unit: u64,
    pub original: crate::tx::TransactionOutpoint,
    pub current: Option<crate::tx::TransactionOutpoint>,
    pub recipient: Hash64,
    pub schedule: misaka_palw_positive_contract::identity::Digest,
    pub amount: u64,
    pub charge: PositiveSourceChargeV2,
    /// Whole Case amounts. Shared requests do not add extra reservations.
    pub reserved: u64,
    pub unpaid: u64,
    pub paid: u64,
    pub fee_remaining: u64,
    pub close: PositiveSourceCloseV2,
}

/// Interface, not a successful default implementation. Only the actual native
/// session may resolve accepted op3 requests, current literal unit receipts,
/// source geometry, funding/role/reservation facts and exclusive cutoffs.
/// A local preparation journal and Panel ACK cannot supply Complete here.
/// No method creates a payment, default, arithmetic verdict or credit grant.
pub trait PositiveSourceReadV2: Send + Sync {
    fn request(&self) -> &SourceRequest;
    fn view_id(&self) -> PositiveSourceViewIdV2;
    fn authorize(&self, result: &MinerResultCommit) -> Result<PositiveSourceReadBoundsV2, PositiveSourceReadErrorV2>;
    fn unit_bounds(&self, unit: u64) -> Result<PositiveSourceUnitBoundsV2, PositiveSourceReadErrorV2>;
    fn status(&self, unit: u64) -> Result<MinerDataStatus, PositiveSourceReadErrorV2>;
}
