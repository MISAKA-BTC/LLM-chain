//! Read-only connection from an actual native consensus session to the Miner
//! responder. DTOs and arbitrary implementations are not native authority.
//! The production implementation has a private constructor in consensus and
//! rechecks its selected state/accepted prefix before EVERY authorize/status.
//! Kaspad obtains it from its actual ConsensusProxy, never from peer DTOs.
mod relay;
use crate::{BlockHash, Hash64};
use misaka_palw_positive_contract::messages::{AggregateBudget, MinerDataStatus, MinerResultCommit, SourceRequest};
pub use relay::{CASE_RELAY_PAGE_BYTES_V2, CASE_RELAY_READ_BYTES_V2, CaseRelayInputsV2, CaseRelayPageV2, CaseRelayPairV2};

/// Local payment identity from the accepted request, not an additional
/// consensus field. Unit numbers start at zero independently for each source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceScopeV2 {
    pub kind: SourceScopeKindV2,
    pub source: Hash64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SourceScopeKindV2 {
    ArtifactInventory,
    Input,
}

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
    use misaka_palw_positive_contract::identity::{Digest, RequestId};
    (RequestId(Digest(request.as_bytes())), source_result_id(result))
}

pub fn source_result_id(result: Hash64) -> misaka_palw_positive_contract::identity::ResultId {
    use misaka_palw_positive_contract::identity::{Digest, ResultId};
    ResultId(Digest(result.as_bytes()))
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

/// Numbers of distinct first-response units and canonical opening bytes.
/// These are derived from the accepted union, not a sum over requests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceQuantityV2 {
    pub units: u64,
    pub opening_bytes: u64,
}

impl SourceQuantityV2 {
    pub(crate) fn add(&mut self, bytes: u64) -> Option<()> {
        if bytes == 0 {
            return None;
        }
        *self = Self { units: self.units.checked_add(1)?, opening_bytes: self.opening_bytes.checked_add(bytes)? };
        Some(())
    }

    fn less(self, other: Self) -> Option<Self> {
        let units = self.units.checked_sub(other.units)?;
        let opening_bytes = self.opening_bytes.checked_sub(other.opening_bytes)?;
        (units <= opening_bytes && (units == 0) == (opening_bytes == 0)).then_some(Self { units, opening_bytes })
    }
}

/// Bounded observation of one r1 Case, never a payment authority. The
/// source rows come from the same replay as the indicated transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PositiveSourceBasisV2 {
    pub tariff: crate::palw_positive_assignment_resources_v2::AssignmentCaseFeeScheduleV2,
    pub unit_opening_bytes: u64,
    pub catalog: SourceQuantityV2,
    pub reserved: SourceQuantityV2,
    pub unpaid: SourceQuantityV2,
    pub paid: SourceQuantityV2,
    pub max_record_bytes: u64,
    pub max_relations: u64,
    pub retained_bytes: u64,
    pub original_locked: u64,
    pub current_locked: u64,
    pub surplus: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceAmountsV2 {
    pub source_limit: u64,
    pub service_limit: u64,
    pub unassigned: u64,
    /// Breakdown of the same unassigned amount, never an additional debit.
    pub service_costs: crate::palw_positive_assignment_resources_v2::CaseServiceCostsV2,
    pub reserved: u64,
    pub unpaid: u64,
    pub paid: u64,
    pub fee_remaining: u64,
    pub unit: u64,
}

impl PositiveSourceBasisV2 {
    /// Re-evaluate the original schedule on both sides of the RPC.
    /// Pending fees, earned fees and the unassigned amount are subsets
    /// of their respective envelopes. None is additional currency.
    pub fn reprice(&self, schedule: Hash64, close: &PositiveSourceCloseV2) -> Option<SourceAmountsV2> {
        let t = &self.tariff;
        if t.id().0 != schedule.as_bytes()
            || !close.unassigned_admission
            || self.unit_opening_bytes == 0
            || self.max_relations == 0
            || self.max_record_bytes == 0
            || self.retained_bytes == 0
            || close.unassigned_relations > self.max_relations
            || close.unassigned_record_bytes > self.max_record_bytes
            || self.retained_bytes.checked_mul(t.capital_per_retained_byte)? > close.retained_capital
        {
            return None;
        }
        // The catalog reserves the maximum Merkle path for each tile.
        // A shorter canonical opening can leave bytes after the last unit.
        let units = self.reserved.units.checked_add(self.unpaid.units)?.checked_add(self.paid.units)?;
        let bytes = self.reserved.opening_bytes.checked_add(self.unpaid.opening_bytes)?.checked_add(self.paid.opening_bytes)?;
        if units == 0 || self.catalog.units.checked_sub(units)? > self.catalog.opening_bytes.checked_sub(bytes)? {
            return None;
        }
        let price = |q: SourceQuantityV2| {
            q.less(SourceQuantityV2::default())?;
            t.source_due(q.units, q.opening_bytes).ok()
        };
        let source_limit = price(self.catalog)?;
        let service_limit = t.case_service_due(self.max_relations, self.max_record_bytes).ok()?;
        let service_costs = t.case_service_costs(close.unassigned_relations, close.unassigned_record_bytes).ok()?;
        let paid = price(self.paid)?;
        let unpaid = price(self.unpaid)?;
        let reserved = price(self.reserved)?;
        let fee_remaining = self.current_locked.checked_sub(close.retained_capital)?.checked_sub(self.surplus)?;
        if self.current_locked.checked_add(paid)? != self.original_locked
            || reserved.checked_add(unpaid)?.checked_add(paid)? > source_limit
            || source_limit.checked_add(service_limit)? > fee_remaining.checked_add(paid)?
        {
            return None;
        }
        Some(SourceAmountsV2 {
            source_limit,
            service_limit,
            unassigned: service_costs.total,
            service_costs,
            paid,
            unpaid,
            reserved,
            fee_remaining,
            unit: t.source_unit_due(self.unit_opening_bytes).ok()?,
        })
    }

    /// Even a valid overall catalog cannot stand in for the actual
    /// queried unit in its own payment category.
    pub fn includes_unit(&self, group: SourceQuantityV2) -> bool {
        group.less(SourceQuantityV2 { units: 1, opening_bytes: self.unit_opening_bytes }).is_some()
    }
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
    pub basis: PositiveSourceBasisV2,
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
