//! Private concrete archive loading from accepted native storage. The journal
//! supplies DATA identifiers; original acceptance/header/delta/UTXO stores must
//! independently resolve them. Missing/pruned originals never become empty
//! history or the current P state.
mod restored;
use super::*;
use crate::model::stores::palw_state_v2::{
    DbPalwStateV2Store, NativeStoreWriteTicketV1, assignment_journal::terminal::Limits as TerminalLimits,
};
use crate::model::stores::{
    acceptance_data::AcceptanceArchiveViewV2, block_transactions::ArchivedTransactionV2, utxo_diffs::UtxoArchiveViewV2,
};
use crate::{
    model::stores::headers::HeaderStoreReader,
    processes::transaction_validator::tx_validation_in_utxo_context::TxValidationFlags,
};
use kaspa_consensus_core::{
    palw_class_registration_origin_v1::{
        PALW_CLASS_REGISTRATION_ORIGIN_ROW_VERSION_V1, PalwClassRegistrationDoorV1, palw_class_admission_bytes_digest_v1,
        palw_class_registration_origin_row_v1,
    },
    palw_lifecycle_objects_v2::PALW_LIFECYCLE_TX_VERSION_V2,
    palw_native_resource_v1::{
        NativeChainStateV1, NativeCoverageV1, NativeDecodeErrorV1, NativeDemandLeaseV1, NativeHeapV1, NativeStateDeltaV1,
        native_delta_replay_requests_v1, reserve_native_pending_requests_v1,
    },
    palw_positive_assignment_funds_v2::AssignmentFundingProjectionV2,
    palw_positive_assignment_case_material_v2::{
        AssignmentCaseBoundaryV2, assigned_case_native_carrier_matches_v2, rooted_initial_assigned_case_bind_v2,
    },
    palw_positive_assignment_material_v2::{
        AssignmentAdmissionMaterialV2, AssignmentAdmissionMaterialViewV2, AssignmentRegisteredDescriptorV2, AssignmentRelayOpenV2,
    },
    palw_positive_funding_relay_v2::{pending_funding_relay_payer_scratch_v2, pending_funding_relay_row_images_match_v2},
    palw_positive_journal_chain_v2::{
        CaseJournalChainErrorV2, CaseJournalChainLimitsV2, CaseJournalLinkQuoteV2, CaseJournalPinV2, CaseJournalVisitErrorV2,
        CheckedCaseJournalLinksV2, check_case_journal_links_v2,
    },
    palw_positive_rows_v2::{PositiveRowErrorV2, PositiveRowsV2},
    palw_state_v2::{
        AssignmentControlBoundaryV2, NativeAcceptedCaseCarriageV2, NativeAssignedCaseBackingErrorV2, NativeAssignedCaseBackingV2,
        NativeAssignmentFullHistoryV2, NativeAssignmentRulesV2, NativeCommittedAssignedCaseV2, NativeCommittedAssignmentRecordV2,
        NativeCommittedCaseRecordV2, PalwBlockContextV2, PalwBondKeyV2, PalwBondStateV2, PalwChainStateV2, PalwDeltaEntryV2,
        palw_bond_may_take_work_v2,
    },
    palw_tfp1_original_history_v1::{Tfp1OriginalHistoryBoundaryV1, rooted_tfp1_original_history_v1},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{PopulatedTransaction, TransactionOutpoint, UtxoEntry},
};
use kaspa_database::prelude::StoreError;
use misaka_palw_positive_contract::{
    assignment::{
        AssignmentId,
        funding_relay::{FundingRelayTermsV2, RelayTargetV2},
        funding_relay_policy::FundingRelayPhysicalProfileV2,
        funding_relay_rows::{FundingRelayAuthorizationRowV2, FundingRelayCustodyRowV2},
        journal::{
            ASSIGNMENT_JOURNAL_HEADER_BYTES_V2, AssignmentJournalEventKindV2, AssignmentJournalRecordViewV2,
            AssignmentMetadataPurposeV2, AssignmentMetadataReceiptV2,
        },
        rows::{AssignmentFundingRow, AssignmentJournalFrameRow, AssignmentNonceRow, AssignmentRow},
    },
    identity::{CaseId, Digest, ResultId},
    journal::{CASE_JOURNAL_AUX_MATERIAL_BYTES, CaseJournalLimits, CaseJournalRecordView},
    native::{KERNEL_AUX_TABLE, NativeRowKey},
    rows::{
        AcceptedMaterial, AcceptedOrigin, MAX_NATIVE_KEY_BYTES, MAX_NATIVE_ROW_BYTES, NativeHash64, NativeRowBody, NativeRowValue,
    },
};

/// The forward executor owns all three originals. Only the recorded
/// boundary can select a slice of that accepting block's execution.
#[derive(Clone, Copy)]
pub(in crate::pipeline::virtual_processor) struct NativeAssignmentIbdOriginalV2<'a> {
    pub parent: &'a NativeChainStateV1,
    pub carriage: &'a NativeAcceptedCaseCarriageV2,
    pub delta: &'a NativeStateDeltaV1,
}

impl<'a> NativeAssignmentIbdOriginalV2<'a> {
    /// The ordinary archive reader verifies the selected prefix separately.
    /// Compare exactly this debit before installing the reopened originals.
    fn check_debit(
        self,
        interval: std::ops::Range<usize>,
        archived: &kaspa_consensus_core::palw_state_v2::PalwStateDeltaV2,
        populated: &PopulatedTransaction<'_>,
        fee: u64,
        parent: BlockHash,
    ) -> Result<(), NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let writes = self.delta.entries.get(interval.clone()).ok_or(E::Invalid("IBD debit extends beyond native writes"))?;
        if writes.is_empty()
            || self.delta.point != archived.point
            || archived.entries.get(interval) != Some(writes)
            || !self.carriage.matches_signed_carrier_v2(populated.tx, &populated.entries, fee, parent)
        {
            return Err(E::Invalid("IBD signed transaction, inputs or debit interval differs from selected archive"));
        }
        Ok(())
    }

    fn prefix(self, b: AssignmentControlBoundaryV2) -> Result<NativeAssignmentIbdPrefixV2<'a>, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let point = self.delta.point;
        if self.carriage.origin() != b.origin
            || self.carriage.selected_parent().as_bytes() != b.selected_parent.0
            || point.block.as_bytes() != b.origin.accepting_block.0
            || point.daa_score != b.origin.accepted_daa
            || point.blue_score != b.origin.accepted_blue_score
            || b.check_populated_data(self.carriage.transaction(), self.carriage.entries(), self.carriage.fee()).is_err()
        {
            return Err(E::Invalid("IBD debit transaction or block differs"));
        }
        let end = usize::try_from(b.before_delta_end).map_err(|_| E::Invalid("IBD debit position"))?;
        let entries = self.delta.entries.get(..end).ok_or(E::Invalid("IBD debit exceeds the executed delta"))?;
        let prefix = self.carriage.native_prefix_owner_v2().map_err(|_| E::Unavailable("IBD debit executed prefix"))?;
        Ok(NativeAssignmentIbdPrefixV2 { parent: self.parent, prefix, entries })
    }
}

/// Keep the writer lock and both native leases until the containing batch
/// commits or is discarded. The caller can continue staging under this lock.
#[must_use]
pub(in crate::pipeline::virtual_processor) struct StagedAssignmentTerminalV2<'store, 'history> {
    pub store: parking_lot::RwLockWriteGuard<'store, DbPalwStateV2Store>,
    pub history: NativeAssignmentFullHistoryV2<'history>,
    pub pending: usize,
    _ticket: NativeStoreWriteTicketV1,
}

/// Forward IBD may already own the original selected parent and
/// executed native prefix. Their leases stay with the caller. Compare the
/// literal prefix to the retained block delta as well as the writer's root.
#[derive(Clone, Copy)]
struct NativeAssignmentIbdPrefixV2<'a> {
    pub parent: &'a NativeChainStateV1,
    pub prefix: &'a Arc<NativeChainStateV1>,
    pub entries: &'a [PalwDeltaEntryV2],
}

impl NativeAssignmentIbdPrefixV2<'_> {
    fn checked(
        &self,
        parent: BlockHash,
        root: Hash64,
        end: usize,
        delta: &[PalwDeltaEntryV2],
    ) -> Result<Arc<NativeChainStateV1>, NativeAssignmentArchiveErrorV2> {
        if self.parent.last_point().is_none_or(|point| point.block != parent)
            || self.prefix.last_point() != self.parent.last_point()
            || self.prefix.state_root() != root
            || delta.get(..end) != Some(self.entries)
        {
            return Err(NativeAssignmentArchiveErrorV2::Invalid("IBD full debit prefix differs from original checkpoint"));
        }
        Ok(Arc::clone(self.prefix))
    }
}

/// Private concrete boundary selection. This is not a successful replay or
/// arbitrary provider interface. Each subject keeps its own rooted boundary.
enum NativeArchiveBoundaryV2<'a> {
    Assignment(
        AssignmentControlBoundaryV2,
        AssignmentJournalFrameRow,
        Option<&'a PalwChainStateV2>,
        &'a AssignmentAdmissionMaterialV2,
        Option<AssignmentRelayOpenV2>,
    ),
    // Only an already reconstructed Open/Join can own this secondary event.
    Admission(
        AssignmentControlBoundaryV2,
        AssignmentJournalFrameRow,
        AssignmentMetadataReceiptV2,
        &'a NativeAcceptedCaseCarriageV2,
        &'a AssignmentAdmissionMaterialV2,
    ),
    Case(AssignmentCaseBoundaryV2, CaseJournalRecordView<'a>),
    // A sealed request may retain the very same delta used by this loader.
    // No journal opcode or empty receipt dispatches to this branch.
    Full(AssignmentControlBoundaryV2, &'a mut Option<NativeStateDeltaV1>, Option<(NativeAssignmentIbdOriginalV2<'a>, usize)>, u64),
    Tfp1Original(Tfp1OriginalHistoryBoundaryV1),
}
impl NativeArchiveBoundaryV2<'_> {
    fn fields(&self) -> (AcceptedOrigin, [u8; 64], [u8; 64], u64, u64) {
        match self {
            Self::Assignment(b, ..) | Self::Admission(b, ..) | Self::Full(b, ..) => {
                (b.origin, b.selected_parent.0, b.pre_event_root.0, b.before_delta_end, b.fee)
            }
            Self::Case(b, _) => (b.origin, b.selected_parent.0, b.pre_event_root.0, b.before_delta_end, b.fee),
            Self::Tfp1Original(b) => (b.origin, b.selected_parent.0, b.pre_event_root.0, b.before_delta_end, b.fee),
        }
    }
    fn check_populated_data(&self, tx: &kaspa_consensus_core::tx::Transaction, entries: &[UtxoEntry], fee: u64) -> bool {
        match self {
            Self::Assignment(b, ..) | Self::Admission(b, ..) | Self::Full(b, ..) => b.check_populated_data(tx, entries, fee).is_ok(),
            Self::Case(b, _) => b.check_populated_data(tx, entries, fee).is_ok(),
            Self::Tfp1Original(b) => b.check_populated_data(tx, entries, fee).is_ok(),
        }
    }
}

#[derive(Debug)]
pub(in crate::pipeline::virtual_processor) enum NativeAssignmentArchiveErrorV2 {
    Unavailable(&'static str),
    InvalidContinuation,
    Invalid(&'static str),
    Resource(NativeCoverageV1),
}

// The authorization meter already owns the two fixed workspaces. Full
// preflight is a separate call and also holds the live input set.
fn full_input_workspace_v2(count: u64) -> Option<u64> {
    use kaspa_consensus_core::palw_positive_funding_relay_v2::{
        CaseRelayOpenReplayQuoteV2, pending_funding_relay_archive_workspace_v2,
    };
    count
        .checked_mul(4 * (size_of::<TransactionOutpoint>() as u64 + 1))?
        .checked_add(pending_funding_relay_archive_workspace_v2())?
        .checked_add(CaseRelayOpenReplayQuoteV2::scratch_bytes())
}

fn original_open_failure_v2(error: kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceReadErrorV2) -> &'static str {
    use kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceReadErrorV2 as E;
    match error {
        E::Missing => "selected Assignment Open missing, reacquire the original frame",
        E::Binding => "selected Assignment Open differs from its committed frame",
        E::Budget => "selected Assignment Open exceeds the available replay budget",
        E::Unavailable => "selected Assignment Open store unavailable",
        E::StaleView => "selected Assignment Open view changed, reopen the selected parent",
        E::Range | E::Deadline | E::Inactive | E::UnsupportedSource => "selected Assignment Open outside the supported contract",
    }
}

fn check_full_custody_v2(retention: u64, window: u64, reserved: u64, cutoff: Option<u64>) -> Result<(), &'static str> {
    let before = kaspa_consensus_core::palw_positive_assignment_funds_v2::assignment_refund_before_v2(retention, window, reserved)
        .ok_or("inconsistent original Full refund window")?;
    if cutoff.ok_or("required current Full registration missing")? < before {
        return Err("Full registration would consume the rollback tail");
    }
    Ok(())
}

/// A terminal relay and a receipt-bearing return share opcode 12.
/// Diagnose the exact former only after recovering the original Open.
/// The current network policy cannot add a terminal slot to r1.
fn r1_terminal_request_v2(version: u16, revision: u16, assignment: AssignmentId, body: &[u8]) -> bool {
    (version, revision) == (2, 1)
        && body == &kaspa_consensus_core::palw_positive_relay_signature_v2::assignment_relay_payload_v2(assignment)[3..]
}

fn projection_fault_v2(error: NativeDecodeErrorV1<&'static str>) -> NativeAssignmentArchiveErrorV2 {
    match error {
        NativeDecodeErrorV1::Resource(e) => NativeAssignmentArchiveErrorV2::Resource(e),
        NativeDecodeErrorV1::Decode(reason) => NativeAssignmentArchiveErrorV2::Unavailable(reason),
    }
}

fn debit_fault_v2(error: kaspa_consensus_core::palw_state_v2::PalwStateV2Error, what: &'static str) -> NativeAssignmentArchiveErrorV2 {
    use NativeAssignmentArchiveErrorV2 as E;
    use kaspa_consensus_core::palw_state_v2::PalwStateV2Error as S;
    match error {
        S::NativeResource(why) => E::Resource(why),
        S::NativeContextUnavailable(_) => E::Unavailable("retained funding relay or payment prefix"),
        _ => E::Invalid(what),
    }
}

fn archive_store_fault_v2(error: StoreError, component: &'static str) -> NativeAssignmentArchiveErrorV2 {
    use NativeAssignmentArchiveErrorV2 as E;
    match error {
        StoreError::DataInconsistency(_) | StoreError::DeserializationError(_) => E::Invalid(component),
        StoreError::LocalResourceUnavailable(why) => {
            E::Resource(NativeCoverageV1::unsupported::<VirtualStateProcessor>(component, &why))
        }
        _ => E::Unavailable(component),
    }
}

/// Exact journal bytes in replay order. A native carriage owner must still
/// authenticate the accepting transaction, fee, prefix and event effects.
struct NativeCaseJournalBytesV2 {
    records: Vec<Vec<u8>>,
    work: u64,
    heap: u64,
    lease: NativeDemandLeaseV1,
}

pub(in crate::pipeline::virtual_processor) struct NativeCaseJournalCarriagesV2 {
    bind: (AssignmentJournalFrameRow, AssignmentCaseBoundaryV2),
    pub records: Vec<NativeCommittedCaseRecordV2>,
    pub work: u64,
    pub heap: u64,
    pub lease: NativeDemandLeaseV1,
}

/// Keep the accepting delta and the parent produced by its inverse
/// together. Prefix replay and payment checks cannot see a second read of
/// the same block from a different DB generation.
struct NativeArchiveParentV2 {
    state: NativeChainStateV1,
    heap: u64,
    delta: NativeStateDeltaV1,
    delta_heap: u64,
    delta_bytes: u64,
}

pub(super) struct NativeArchiveCarriageV2 {
    // Transient only, populated by a verified poster payment. Never kept
    // in the retained Assignment control array or used as spending authority.
    poster_after: Option<AssignmentFundingProjectionV2>,
    pub(super) carriage: NativeAcceptedCaseCarriageV2,
    // TFO3 planning reads immutable identities at the accepting block's
    // selected parent, not at the later transaction prefix or current tip.
    // Move the already reserved replay owner here; do not clone its state or
    // release its allocation lease while a caller reconstructs admission.
    original_parent: Option<NativeChainStateV1>,
    // Keep the complete accepted delta point, including subsidy. AcceptedOrigin
    // contains only the clock/hash subset and cannot reconstruct this context.
    original_point: Option<PalwBlockContextV2>,
    pub(super) work: u64,
    pub(super) heap: u64,
}

/// Reconstructed immutable request inputs. Archive read work is only one part
/// of request pricing; this result neither accepts nor pays for a request.
pub(super) struct NativeRestoredTfp1OriginalV3 {
    pub(super) inputs: kaspa_consensus_core::palw_positive_contract_v2::RestoredProtectedOriginalV3,
    pub(super) archive_work: u64,
}

impl NativeArchiveCarriageV2 {
    pub(super) fn original_point_v3(&self) -> Result<PalwBlockContextV2, NativeAssignmentArchiveErrorV2> {
        let point = self.original_point.ok_or(NativeAssignmentArchiveErrorV2::Unavailable("archived original point unavailable"))?;
        let origin = self.carriage.origin();
        if point.block.as_bytes() != origin.accepting_block.0
            || point.daa_score != origin.accepted_daa
            || point.blue_score != origin.accepted_blue_score
        {
            return Err(NativeAssignmentArchiveErrorV2::Invalid("archived original point differs"));
        }
        Ok(point)
    }

    pub(super) fn original_parent_v3(&self) -> Result<&PalwChainStateV2, NativeAssignmentArchiveErrorV2> {
        let parent = self
            .original_parent
            .as_deref()
            .ok_or(NativeAssignmentArchiveErrorV2::Unavailable("archived original selected-parent owner unavailable"))?;
        if parent.last_point().map(|point| point.block) != Some(self.carriage.selected_parent()) {
            return Err(NativeAssignmentArchiveErrorV2::Invalid("archived original selected-parent owner differs"));
        }
        Ok(parent)
    }
}

// Both the authorization quote and the actual replay follow the
// policy signed at Open, including the original byte and history caps.
pub(super) fn case_journal_limits_v2(
    m: &AssignmentAdmissionMaterialV2,
) -> Result<CaseJournalChainLimitsV2, NativeAssignmentArchiveErrorV2> {
    use NativeAssignmentArchiveErrorV2 as E;
    let maximum_heap =
        m.positive_policy.max_case_heap_bytes.min(m.assignment_policy.max_heap_bytes).min(m.native_preimages.physical.max_heap_bytes);
    let maximum_record = m.positive_policy.max_case_journal_bytes;
    let maximum_aux = maximum_record / (CASE_JOURNAL_AUX_MATERIAL_BYTES as u64 + 5);
    let limits = CaseJournalChainLimitsV2 {
        record_limits: CaseJournalLimits {
            max_record_bytes: maximum_record,
            max_payload_bytes: maximum_record,
            max_aux_entries: u32::try_from(maximum_aux).map_err(|_| E::Invalid("Case aux count extent"))?,
            max_aux_preimage_bytes: maximum_record,
            max_total_preimage_bytes: maximum_record,
            max_logical_heap_bytes: maximum_heap,
        },
        max_events: u64::from(m.assignment_policy.max_history_frames),
        max_total_record_bytes: maximum_record.checked_mul(2).ok_or(E::Invalid("Case journal read extent"))?,
        max_hash_bytes: maximum_record.checked_mul(4).ok_or(E::Invalid("Case journal hash extent"))?,
        max_index_bytes: u64::from(m.assignment_policy.max_history_frames) * size_of::<Digest>() as u64,
    };
    Ok(limits)
}

fn case_journal_fault_v2(error: CaseJournalChainErrorV2<StoreError>) -> NativeAssignmentArchiveErrorV2 {
    use NativeAssignmentArchiveErrorV2 as E;
    match error {
        CaseJournalChainErrorV2::Source(error) => archive_store_fault_v2(error, "rooted Case journal read"),
        CaseJournalChainErrorV2::Invalid(_) => E::Invalid("rooted Case journal identity or links"),
        CaseJournalChainErrorV2::LocalBudget(_) => E::Unavailable("rooted Case journal exceeds its original replay limits"),
    }
}

fn case_journal_retained_quote_v2(quote: CaseJournalLinkQuoteV2) -> Option<(u64, u64)> {
    let retained = quote
        .events
        .checked_mul(size_of::<Vec<u8>>() as u64)?
        .checked_add(quote.total_record_bytes / 2)?
        .checked_add(size_of::<NativeCaseJournalBytesV2>() as u64)?;
    let work = quote
        .record_reads
        .checked_add(quote.total_record_bytes)?
        .checked_add(quote.hash_bytes)?
        .checked_add(quote.total_record_bytes / 2)?;
    Some((retained, work))
}

/// Open material backed by its literal accepted transaction and prefix.
struct OriginalAssignmentOpenArchiveV2 {
    assignment: AssignmentRow,
    frame: AssignmentJournalFrameRow,
    relay_open: Option<AssignmentRelayOpenV2>,
    material: AssignmentAdmissionMaterialV2,
    rules: NativeAssignmentRulesV2,
    raw: Vec<u8>,
    carriage: NativeAcceptedCaseCarriageV2,
    lease: NativeDemandLeaseV1,
    heap: u64,
    work: u64,
}
/// The original relay registration pays for its bounded historical reads.
pub(in crate::pipeline::virtual_processor) struct RelayCarrierReplayV2<'a> {
    pub origin: AcceptedOrigin,
    pub index: u32,
    pub matches_payload: &'a dyn Fn(&[u8]) -> bool,
    pub gross_fee: u64,
    pub remaining_reads: u64,
    pub remaining_work: u64,
    pub maximum_heap: u64,
    pub acceptance_bytes: u64,
    pub selected_parent: BlockHash,
    pub original_parent: BlockHash,
    pub state: &'a PalwChainStateV2,
    pub authorization: &'a FundingRelayAuthorizationRowV2,
    pub custody: &'a FundingRelayCustodyRowV2,
    pub case_contract_material: Option<AssignmentRelayOpenV2>,
}

// A projected rewind must follow the same journal edge as full undo.
// The first native transition may have no preceding native point.
fn relay_prior_point_v2(
    current: PalwBlockContextV2,
    parent: BlockHash,
    edge: Option<(Option<PalwBlockContextV2>, Option<PalwBlockContextV2>)>,
) -> Result<Option<PalwBlockContextV2>, NativeAssignmentArchiveErrorV2> {
    match edge {
        Some((old, Some(new))) if new == current && parent != current.block && old.is_none_or(|p| p.block == parent) => Ok(old),
        _ => Err(NativeAssignmentArchiveErrorV2::Invalid("relay delta does not join the selected parent")),
    }
}

impl RelayCarrierReplayV2<'_> {
    fn charge(&mut self, reads: u64, work: u64) -> Result<(), NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let remaining_reads = self.remaining_reads.checked_sub(reads).ok_or(E::Unavailable("relay replay read cap"))?;
        let remaining_work = self.remaining_work.checked_sub(work).ok_or(E::Unavailable("relay replay work cap"))?;
        self.remaining_reads = remaining_reads;
        self.remaining_work = remaining_work;
        Ok(())
    }
}

/// Mutable projection of the one Case contract row, limited to the aux
/// codec's maximum extent. Delta rows remain borrowed during comparison.
struct RelayCaseHistoryRowV2 {
    bytes: Vec<u8>,
    present: bool,
}

impl RelayCaseHistoryRowV2 {
    fn new(raw: Option<&[u8]>) -> Result<Self, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let mut row = Self { bytes: Vec::new(), present: false };
        row.bytes.try_reserve_exact(MAX_NATIVE_ROW_BYTES).map_err(|_| E::Unavailable("Case relay row allocation"))?;
        if row.bytes.capacity() > MAX_NATIVE_ROW_BYTES {
            return Err(E::Unavailable("Case relay row allocation exceeds lease"));
        }
        row.replace(raw)?;
        Ok(row)
    }

    fn raw(&self) -> Option<&[u8]> {
        self.present.then_some(self.bytes.as_slice())
    }

    fn replace(&mut self, raw: Option<&[u8]>) -> Result<(), NativeAssignmentArchiveErrorV2> {
        let bytes = raw.unwrap_or_default();
        if bytes.len() > MAX_NATIVE_ROW_BYTES {
            return Err(NativeAssignmentArchiveErrorV2::Invalid("Case relay Assignment row extent"));
        }
        self.bytes.clear();
        self.bytes.extend_from_slice(bytes);
        self.present = raw.is_some();
        Ok(())
    }
}

/// Independent rollback cursors. Even after the predecessor has
/// been collected, the registration must reopen its bound pair at R2.
struct PreviousRelayV2 {
    key: Vec<u8>,
    image: RelayCaseHistoryRowV2,
}

impl PreviousRelayV2 {
    fn rewind(&mut self, key: &[u8], old: Option<&[u8]>, new: Option<&[u8]>) -> Result<bool, NativeAssignmentArchiveErrorV2> {
        if key != self.key.as_slice() {
            return Ok(false);
        }
        if self.image.raw() != new {
            return Err(NativeAssignmentArchiveErrorV2::Invalid("predecessor relay history differs"));
        }
        self.image.replace(old)?;
        Ok(true)
    }

    fn read(&self, replay: &mut RelayCarrierReplayV2<'_>) -> Result<NativeRowBody, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let bytes = self.image.raw().ok_or(E::Unavailable("original predecessor or Case row"))?;
        replay.charge(0, 8 * bytes.len() as u64)?;
        Ok(NativeRowValue::decode(&self.key, bytes).map_err(|_| E::Invalid("predecessor relay codec"))?.body)
    }
}

#[inline(never)]
fn read_previous_relay_v2(
    pair: Option<&[PreviousRelayV2; 2]>,
    replay: &mut RelayCarrierReplayV2<'_>,
) -> Result<(FundingRelayAuthorizationRowV2, FundingRelayCustodyRowV2), NativeAssignmentArchiveErrorV2> {
    use NativeAssignmentArchiveErrorV2 as E;
    let [authorization, custody] = pair.ok_or(E::Unavailable("predecessor relay cursor"))?;
    let NativeRowBody::FundingRelayAuthorization(auth) = authorization.read(replay)? else {
        return Err(E::Invalid("wrong predecessor authorization row"));
    };
    let NativeRowBody::FundingRelayCustody(package) = custody.read(replay)? else {
        return Err(E::Invalid("wrong predecessor custody row"));
    };
    Ok((auth, package))
}

// Unlike the Assignment head, the A cursor advances only on a poster
// debit. Case source payments use their own C ledger and cannot advance A.
fn poster_funding_v2(rows: &PositiveRowsV2<'_>, id: AssignmentId) -> Result<AssignmentFundingRow, NativeAssignmentArchiveErrorV2> {
    use NativeAssignmentArchiveErrorV2 as E;
    let Some(NativeRowBody::AssignmentFunding(funding)) =
        rows.read(NativeRowKey::AssignmentFunding(id)).map_err(|_| E::Invalid("Assignment payment cursor codec"))?.map(|row| row.body)
    else {
        return Err(E::Unavailable("Assignment payment cursor"));
    };
    Ok(funding)
}

const ARCHIVE_WORK_PER_DELTA_BYTE_V2: u64 = 6;

// check_replay_tail authenticates each newly installed role and both
// signatures at relay registration, in either direction. A binding update
// compares the existing bytes. Price only the applied interval, on a fresh
// historical block budget, before starting the first signature check.
fn reserve_archive_replay_v2(
    budget: Option<kaspa_consensus_core::pq_accounts::auth_limits::Block>,
    entries: &[PalwDeltaEntryV2],
) -> Result<(), NativeAssignmentArchiveErrorV2> {
    use NativeAssignmentArchiveErrorV2 as E;
    use kaspa_consensus_core::pq_accounts::auth_limits::{Declaration, Scheme};
    let Some(mut budget) = budget else { return Ok(()) };
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old: None, new: Some(_) } = entry else {
            continue;
        };
        let (_, _, kind): (u16, u16, NativeRowKey) = borsh::from_slice(key).map_err(|_| E::Invalid("archive replay row key"))?;
        let checks = match kind {
            NativeRowKey::AssignmentRole { .. } => 1,
            NativeRowKey::FundingRelayCustody { .. } => 2,
            _ => continue,
        };
        Scheme::MlDsa87
            .cost()
            .times(checks)
            .and_then(|cost| budget.reserve(cost, Declaration::default()))
            .and_then(|op| op.finish())
            .map_err(|_| E::Unavailable("archive replay authorization budget"))?;
    }
    Ok(())
}

fn charge_archive_work_v2(remaining: &mut u64, amount: u64) -> Result<(), NativeAssignmentArchiveErrorV2> {
    *remaining = remaining.checked_sub(amount).ok_or(NativeAssignmentArchiveErrorV2::Unavailable("native archive replay work cap"))?;
    Ok(())
}

// Projection, archive replay and the store share the smaller of the
// caller's request, the enclosing block and this admission's limits.
fn bound_terminal_request_v2(limits: &mut TerminalLimits, outer: (u64, u64), accepted: (u64, u64)) {
    limits.heap = limits.heap.min(outer.0).min(accepted.0);
    limits.work = limits.work.min(outer.1).min(accepted.1);
}

// One selected-parent link and one compact header. Debit the shared
// counter before either store read, even if a pruned row is unavailable.
fn retention_parent_v2(
    work: &mut u64,
    child: BlockHash,
    link: impl FnOnce(BlockHash) -> Option<BlockHash>,
    clock: impl FnOnce(BlockHash) -> Option<(u64, u64)>,
) -> Result<(BlockHash, u64, u64), NativeAssignmentArchiveErrorV2> {
    use NativeAssignmentArchiveErrorV2 as E;
    charge_archive_work_v2(work, 1)?;
    let parent = link(child).ok_or(E::Unavailable("retention selected parent"))?;
    if parent == child {
        return Err(E::Invalid("retention selected parent did not advance"));
    }
    charge_archive_work_v2(work, 1)?;
    let (daa, blue) = clock(parent).ok_or(E::Unavailable("retention parent clock"))?;
    Ok((parent, daa, blue))
}

fn charge_terminal_projection_v2(limits: &mut TerminalLimits, held: u64, scan: u64) -> Result<(), NativeAssignmentArchiveErrorV2> {
    let heap = limits.heap.checked_sub(held).ok_or(NativeAssignmentArchiveErrorV2::Unavailable("terminal projection heap cap"))?;
    charge_archive_work_v2(&mut limits.work, scan)?;
    limits.heap = heap;
    Ok(())
}

// Cold reopen locates each debit once. Replay and Detach then each
// locate it for this and every later slot. Each location costs three
// scans. Charge both writer directions before taking ownership.
fn terminal_debit_passes_v2(index: usize, count: usize) -> Result<u64, NativeAssignmentArchiveErrorV2> {
    count
        .checked_sub(index)
        .filter(|n| *n != 0)
        .and_then(|n| u64::try_from(n).ok())
        .and_then(|n| n.checked_mul(2 * 3))
        .and_then(|n| n.checked_add(3 + 2 * ARCHIVE_WORK_PER_DELTA_BYTE_V2))
        .ok_or(NativeAssignmentArchiveErrorV2::Unavailable("full debit replay work exceeds archive bound"))
}

// Keep the original forward replay charge when reusing the accepting
// delta from the reverse walk. Its entire decoded allocation remains live.
fn forward_archive_heap_v2(
    remaining_work: &mut u64,
    heap: u64,
    delta_heap: u64,
    delta_bytes: u64,
) -> Result<u64, NativeAssignmentArchiveErrorV2> {
    use NativeAssignmentArchiveErrorV2 as E;
    let work = delta_bytes.checked_mul(ARCHIVE_WORK_PER_DELTA_BYTE_V2).ok_or(E::Invalid("native forward replay work overflow"))?;
    charge_archive_work_v2(remaining_work, work)?;
    heap.checked_sub(delta_heap).ok_or(E::Unavailable("original delta exhausts prefix heap"))
}

// ClassRegisteredTirV1 is a single lifecycle object (Borsh tag 61). Its
// admission is the final field. The rooted digest authenticates this suffix
// against a previously folded typed carriage, so no wide object is allocated.
pub(in crate::pipeline::virtual_processor) fn tir_registration_admission_bytes_v2(
    payload: &[u8],
    class: Digest,
    artifact: Digest,
) -> Option<&[u8]> {
    use borsh::BorshDeserialize;
    use kaspa_consensus_core::palw_state_v2::PalwPwuRuleV2;
    let mut bytes = payload;
    if u16::deserialize(&mut bytes).ok()? != PALW_LIFECYCLE_TX_VERSION_V2
        || u8::deserialize(&mut bytes).ok()? != 61
        || <[u8; 64]>::deserialize(&mut bytes).ok()? != class.0
        || <[u8; 64]>::deserialize(&mut bytes).ok()? != artifact.0
    {
        return None;
    }
    u64::deserialize(&mut bytes).ok()?; // slash_value_per_pwu
    PalwPwuRuleV2::deserialize(&mut bytes).ok()?;
    u128::deserialize(&mut bytes).ok()?; // initial_target
    u16::deserialize(&mut bytes).ok()?; // share_permille
    u64::deserialize(&mut bytes).ok()?; // activation_daa
    Some(bytes)
}

fn original_carriage_work_v2(acceptance_bytes: u64, inputs: u64, outputs: u64) -> Result<u64, NativeAssignmentArchiveErrorV2> {
    // Two creator lookups per input, the duplicate input check and
    // output slots. Price suffix scans only when an output nets out.
    acceptance_bytes
        .checked_mul(2)
        .and_then(|n| n.checked_add(inputs))
        .and_then(|n| n.checked_mul(inputs))
        .and_then(|n| n.checked_add(outputs.checked_mul(4)?))
        .ok_or(NativeAssignmentArchiveErrorV2::Invalid("native carriage replay work overflow"))
}

fn utxo_diff_scans_v2(inputs: u64) -> Result<u64, NativeAssignmentArchiveErrorV2> {
    // Validate once, check all outputs in one scan, then price both
    // passes for every requested input.
    inputs.checked_mul(2).and_then(|n| n.checked_add(2)).ok_or(NativeAssignmentArchiveErrorV2::Invalid("UTXO replay work overflow"))
}

// Only an actual later accepted transaction can account for an output
// missing from the net diff. A transaction on another branch, or a live
// lookup after a later block spent it, is never evidence for this step.
fn original_output_spend_v2(
    source: BlockHash,
    seen: &mut [bool],
    expected: BlockHash,
    spender: &kaspa_consensus_core::tx::Transaction,
) -> Result<(), NativeAssignmentArchiveErrorV2> {
    use NativeAssignmentArchiveErrorV2 as E;
    if spender.is_coinbase() || !spender.id_is_current() || spender.id() != expected || expected == source {
        return Err(E::Invalid("later accepted spender identity"));
    }
    for point in spender.inputs.iter().map(|input| input.previous_outpoint).filter(|p| p.transaction_id == source) {
        let slot = seen.get_mut(point.index as usize).ok_or(E::Invalid("later spend outside the original output range"))?;
        if std::mem::replace(slot, true) {
            return Err(E::Invalid("duplicate or still-live same-step output spend"));
        }
    }
    Ok(())
}

fn reconcile_original_outputs_v2(
    acceptance: &AcceptanceArchiveViewV2<'_>,
    diff: &UtxoArchiveViewV2<'_>,
    (origin, index): (AcceptedOrigin, u32),
    tx: &kaspa_consensus_core::tx::Transaction,
    heap: u64,
    vp: &VirtualStateProcessor,
    work: &mut u64,
    mut reads: Option<&mut u64>,
) -> Result<(), NativeAssignmentArchiveErrorV2> {
    use NativeAssignmentArchiveErrorV2 as E;
    let bytes =
        (tx.outputs.len() as u64).checked_add(size_of::<Vec<bool>>() as u64).ok_or(E::Invalid("original output slots overflow"))?;
    let remaining = heap.checked_sub(bytes).ok_or(E::Unavailable("original output scratch cap"))?;
    let lease = reserve_native_pending_requests_v1(bytes).map_err(E::Resource)?.ok_or(E::Unavailable("original output scratch"))?;
    let mut seen = Vec::new();
    seen.try_reserve_exact(tx.outputs.len()).map_err(|_| E::Unavailable("original output allocation"))?;
    if seen.capacity() > tx.outputs.len() {
        return Err(E::Unavailable("original output allocation exceeds quote"));
    }
    seen.resize(tx.outputs.len(), false);
    lease.materialized_v1();
    diff.original_outputs_v2(tx, origin.accepted_daa, &mut seen)
        .map_err(|e| archive_store_fault_v2(e, "original output differs from accepted UTXO addition"))?;
    if seen.iter().all(|v| *v) {
        return Ok(());
    }
    // Recheck the original's position, then reopen all later groups.
    charge_archive_work_v2(work, acceptance.byte_len_v2().checked_mul(2).ok_or(E::Invalid("suffix work overflow"))?)?;
    let mut result = Ok(());
    let at = (BlockHash::from_bytes(origin.carrier_block.0), index, tx.id());
    acceptance
        .visit_output_suffix_v2(origin.accepted_tx_ordinal, at, |block, rows| {
            result = (|| {
                if let Some(left) = reads.as_deref_mut() {
                    *left = left.checked_sub(1).ok_or(E::Unavailable("relay suffix read cap"))?;
                }
                let extent = vp
                    .block_transactions_store
                    .visit_archive_suffix_v2(block, rows, *work / 2, remaining, |id, spender| {
                        original_output_spend_v2(tx.id(), &mut seen, id, spender)
                            .map_err(|_| StoreError::DataInconsistency("original same-step output spend differs".into()))
                    })
                    .map_err(|e| archive_store_fault_v2(e, "original output spender archive"))?;
                charge_archive_work_v2(work, extent * 2)
            })();
            // Include the entire suffix even after the last missing slot
            // was found, so a second consumer cannot be hidden by ordering.
            result.is_err()
        })
        .map_err(|e| archive_store_fault_v2(e, "original output acceptance suffix"))?;
    result?;
    if seen.iter().any(|v| !*v) {
        return Err(E::Invalid("accepted output has neither a physical addition nor a same-step spend"));
    }
    Ok(())
}

fn exact_case_boundary_v2(record: CaseJournalRecordView<'_>) -> Result<AssignmentCaseBoundaryV2, NativeAssignmentArchiveErrorV2> {
    use NativeAssignmentArchiveErrorV2 as E;
    let header = record.header();
    let mut found = None;
    for aux in record.aux() {
        if let Ok(boundary) = AssignmentCaseBoundaryV2::decode(aux.preimage())
            && boundary.material() == aux.material()
        {
            if boundary.case != header.case || boundary.origin != header.origin {
                return Err(E::Invalid("Case boundary scope/origin differs from literal record"));
            }
            if found.replace(boundary).is_some() {
                return Err(E::Invalid("duplicate actual Case boundary"));
            }
        }
    }
    found.ok_or(E::Invalid("missing actual Case boundary"))
}

// Only a fresh Open or relay may cite an arbitrary id. A rooted row
// already names a real block and must never take the unknown-id path.
// Missing indexed headers and incomplete accepted routes stay retryable.
fn fresh_anchor_v2(
    anchor: BlockHash,
    parent: BlockHash,
    header_daa: Option<u64>,
    indexed: impl FnOnce(BlockHash) -> std::io::Result<bool>,
    selected: impl FnOnce(BlockHash, BlockHash) -> std::io::Result<bool>,
) -> std::io::Result<Option<u64>> {
    let Some(daa) = header_daa else {
        if anchor == parent || indexed(anchor)? {
            return Err(super::palw_historical_state_v1::missing_history_v1("indexed Assignment anchor lacks its header"));
        }
        return Ok(None);
    };
    Ok(selected(anchor, parent)?.then_some(daa))
}

impl VirtualStateProcessor {
    pub(in crate::pipeline::virtual_processor) fn selected_assignment_anchor_v2(
        &self, anchor: BlockHash, parent: BlockHash,
    ) -> std::io::Result<Option<u64>> {
        use crate::consensus::reader_store_io_error;
        use super::gc2_history_checked_v1::{check_history_header_v1, reachability_error};
        self.gc2_checked_history_read_v1(|| {
            let daa = match self.headers_store.get_header(anchor) {
                Ok(header) => {
                    check_history_header_v1(&header, anchor)?;
                    Some(header.daa_score)
                }
                Err(StoreError::KeyNotFound(_)) => None,
                Err(e) => return Err(reader_store_io_error(e)),
            };
            fresh_anchor_v2(
                anchor, parent, daa,
                |id| self.reachability_service.try_has_reachability_data(id).map_err(reachability_error),
                |low, high| self.gc2_is_chain_ancestor_inner_checked_v1(low, high),
            )
        })
    }

    /// Read the same bounded original for authorization pricing and
    /// terminal preflight. Does not replay signatures or authorize a debit.
    pub(super) fn with_assignment_open_v2<T>(
        &self,
        state: &PalwChainStateV2,
        a: &AssignmentRow,
        read: impl FnOnce(&AssignmentAdmissionMaterialV2) -> T,
    ) -> Result<T, &'static str> {
        self.with_assignment_open_record_v2(state, a, None, |material, _| read(material)).map_err(original_open_failure_v2)
    }

    /// Both the payment preflight and the operator read use frame zero
    /// of the rooted Assignment. Never use the caller's digest as a DB key.
    pub(super) fn with_assignment_open_record_v2<T>(
        &self,
        state: &PalwChainStateV2,
        a: &AssignmentRow,
        page_frame: Option<BlockHash>,
        read: impl FnOnce(&AssignmentAdmissionMaterialV2, &[u8]) -> T,
    ) -> Result<T, kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceReadErrorV2> {
        use kaspa_consensus_core::palw_positive_funding_relay_v2::CaseRelayOpenReplayQuoteV2;
        use kaspa_consensus_core::palw_positive_source_read_v2::{CASE_RELAY_READ_BYTES_V2, PositiveSourceReadErrorV2 as E};
        let value = PositiveRowsV2::new(state)
            .read(NativeRowKey::AssignmentJournalFrame { assignment: a.id(), ordinal: 0 })
            .map_err(|_| E::Binding)?
            .ok_or(E::Missing)?;
        let NativeRowBody::AssignmentJournalFrame(frame) = value.body else { return Err(E::Binding) };
        if frame.header.kind != AssignmentJournalEventKindV2::Open
            || frame.header.origin != a.origin
            || page_frame.is_some_and(|id| id.as_bytes() != frame.header.id().0)
        {
            return Err(E::Binding);
        }
        let limit = CaseRelayOpenReplayQuoteV2::for_payload(frame.header.payload_bytes).map_err(|_| E::Binding)?.record_bytes;
        if page_frame.is_some() && limit > CASE_RELAY_READ_BYTES_V2 as u64 {
            return Err(E::Budget);
        }
        let pin = reserve_native_pending_requests_v1(limit).map_err(|_| E::Budget)?.ok_or(E::Budget)?;
        self.palw_state_v2_store
            .read()
            .with_positive_assignment_journal_record_v2(frame.header.id(), limit, |raw| {
                pin.materialized_v1();
                let r = AssignmentJournalRecordViewV2::decode(raw, limit).map_err(|_| E::Binding)?;
                let (view, inventory) =
                    AssignmentAdmissionMaterialViewV2::from_selected_open_v2(a, &frame, &r).map_err(|_| E::Binding)?;
                if inventory.record_bytes != raw.len() as u64 {
                    return Err(E::Binding);
                }
                Ok(read(&view.material, raw))
            })
            .map_err(|e| match e {
                StoreError::KeyNotFound(_) => E::Missing,
                StoreError::DataInconsistency(_) | StoreError::DeserializationError(_) => E::Binding,
                StoreError::LocalResourceUnavailable(_) => E::Budget,
                _ => E::Unavailable,
            })?
    }

    /// Called before the ordinary receipt paths. A missing selected
    /// original must be reacquired; an ineligible Open cannot acquire
    /// a terminal reservation from a new tip or a borrowed Case.
    pub(in crate::pipeline::virtual_processor) fn inspect_full_payment_v2(
        &self,
        state: &PalwChainStateV2,
        funding: &kaspa_consensus_core::palw_positive_assignment_funds_v2::SelectedFundingV2,
        tx: &kaspa_consensus_core::tx::Transaction,
        first: &UtxoEntry,
    ) -> Result<(), NativeCoverageV1> {
        use kaspa_consensus_core::palw_native_resource_v1::reserve_native_requests_v1;
        let unavailable = |why| NativeCoverageV1::unsupported::<Self>("terminal payment selected parent", why);
        let inputs = full_input_workspace_v2(tx.inputs.len() as u64).ok_or_else(|| unavailable("Full input workspace overflow"))?;
        let _owner = reserve_native_requests_v1(inputs)?.ok_or_else(|| unavailable("Full input owner is not armed"))?;
        // Ok only means that the ordinary lock refusal can stand. There
        // is no fallback to a receipt-based permission for any purpose.
        let eligible = funding
            .with_full_relay_source_v2(state, tx, first, |row, cutoff| {
                self.with_assignment_open_v2(state, row, |m| {
                    if !m.funding_relay.requires_relay() {
                        return Ok(None);
                    }
                    check_full_custody_v2(
                        row.source_consent.budget.retention_until,
                        m.assignment_policy.refund_window_daa,
                        row.bundle.terms.reserve_until_daa,
                        cutoff,
                    )?;
                    Ok((!r1_terminal_request_v2(m.version, m.revision, row.id(), &tx.payload[3..])).then_some(()))
                })?
            })
            .map_err(unavailable)?;
        if eligible.is_none() {
            return Ok(());
        }
        // Only an authenticated close can construct a Full spend. No
        // existing r1 Open has a signed inventory or dedicated slot.
        Err(unavailable("Full requires the selected closure and reserved journal"))
    }

    /// Reconstruct the complete selected-parent Case record chain, including
    /// the native carriage and executed prefix of each original event.
    pub(in crate::pipeline::virtual_processor) fn prepare_committed_case_history_v2(
        &self,
        parent: BlockHash,
        state: &PalwChainStateV2,
        (case, expected_result): (CaseId, Option<ResultId>),
    ) -> Result<Option<NativeAssignedCaseBackingV2>, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;

        let workspace = (8 * size_of::<NativeRowValue>() + 4 * MAX_NATIVE_KEY_BYTES) as u64;
        let _workspace =
            reserve_native_pending_requests_v1(workspace).map_err(E::Resource)?.ok_or(E::Unavailable("committed Case head rows"))?;
        let Some(anchor) = state
            .assigned_case_anchor_v2(case, expected_result)
            .map_err(|_| E::Unavailable("committed Case head and Assignment links"))?
        else {
            return Ok(None);
        };
        let (assignment, _) = anchor.subject();
        let Some(open) = self.load_original_assignment_open_v2(parent, state, assignment, None)? else {
            return Err(E::Unavailable("committed Case original Assignment material"));
        };
        let rules = &open.rules;
        let positive = rules.positive_policy();
        let physical = rules.native_preimages().ok_or(E::Unavailable("original Case physical limits"))?;
        let maximum_heap =
            positive.max_case_heap_bytes.min(rules.assignment_policy().max_heap_bytes).min(physical.physical.max_heap_bytes);
        // The original Open and Case replay share the assignment cap.
        // Do not grant the Case a second full pass over the Open's work.
        let available_work = rules
            .assignment_policy()
            .max_replay_work
            .checked_sub(open.work)
            .ok_or(E::Unavailable("original Open exhausts Assignment replay work"))?;
        let maximum_work = positive.max_case_work.min(available_work);
        let limits = case_journal_limits_v2(&open.material)?;
        let retained_open = open
            .assignment
            .native_heap_v1("retained Assignment")
            .add::<OriginalAssignmentOpenArchiveV2>(open.material.native_heap_v1("retained admission material"), "original Open");
        let retained_open = retained_open.bytes().ok_or(E::Resource(retained_open))?;
        let available_heap = maximum_heap
            .checked_sub(workspace)
            .and_then(|heap| heap.checked_sub(open.heap))
            .and_then(|heap| heap.checked_sub(open.raw.capacity() as u64))
            .and_then(|heap| heap.checked_sub(retained_open))
            .ok_or(E::Unavailable("original Open exhausts Case archive heap"))?;
        let NativeCaseJournalCarriagesV2 { bind, records, work, heap, mut lease } =
            self.load_rooted_case_journal_carriages_v2((parent, state), &anchor, limits, available_heap, maximum_work)?;
        // Retain exactly the signed rows already used to check every prefix.
        // Their allocation follows the archive through qualification and fold.
        let anchor_bytes = std::mem::size_of_val(&anchor) as u64;
        let mut remaining_heap = available_heap
            .checked_sub(heap)
            .and_then(|n| n.checked_sub(anchor_bytes))
            .ok_or(E::Unavailable("retained Case archive heap"))?;
        lease.grow_pending_memory_v1(anchor_bytes).map_err(E::Resource)?;
        let anchor = Box::new(anchor);
        lease.materialized_v1();
        let mut remaining_work = maximum_work.checked_sub(work).ok_or(E::Unavailable("retained Case archive work"))?;
        let assignment_records =
            self.load_assignment_control_history_v2((parent, state), &open, &mut lease, &mut remaining_heap, &mut remaining_work)?;
        let backing = NativeCommittedAssignedCaseV2::from_native_archive_v2(
            parent,
            state.state_root(),
            open.assignment,
            open.material,
            open.raw,
            open.carriage,
            anchor,
            records,
            assignment_records,
            lease,
            open.lease,
        );
        // Consume the controls that will actually be retained. A separate
        // successful DB reread cannot stand in for a missing or different
        // transaction, populated input sequence or pre-Bind prefix here.
        backing.original_result_prefix_v2(state, bind.0.header, bind.1).map_err(|error| match error {
            kaspa_consensus_core::palw_state_v2::PalwStateV2Error::NativeResource(why) => E::Resource(why),
            kaspa_consensus_core::palw_state_v2::PalwStateV2Error::NativeContextUnavailable(_) => {
                E::Unavailable("retained Assignment BindResult carrier or prefix")
            }
            _ => E::Invalid("retained Assignment BindResult differs from initial Case"),
        })?;
        Ok(Some(NativeAssignedCaseBackingV2::Committed(backing)))
    }

    /// The rooted Assignment journal selects the exact retained frame at each
    /// ordinal. Reconstruct each control's actual pre-event state independently.
    fn load_assignment_control_history_v2(
        &self,
        (parent, state): (BlockHash, &PalwChainStateV2),
        open: &OriginalAssignmentOpenArchiveV2,
        lease: &mut NativeDemandLeaseV1,
        remaining_heap: &mut u64,
        remaining_work: &mut u64,
    ) -> Result<Vec<NativeCommittedAssignmentRecordV2>, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;

        use crate::model::stores::palw_state_v2::assignment_journal::{PaymentOrder, Payments, retained_event};
        let id = open.assignment.id();
        let rows = PositiveRowsV2::new(state);
        let Some(NativeRowBody::AssignmentJournalHead(head)) = rows
            .read(NativeRowKey::AssignmentJournalHead(id))
            .map_err(|_| E::Invalid("current Assignment journal head codec"))?
            .map(|row| row.body)
        else {
            return Err(E::Unavailable("current Assignment journal head"));
        };
        let count = head.next_ordinal.checked_sub(1).ok_or(E::Invalid("empty Assignment journal"))?;
        let policy = &open.material.assignment_policy;
        if count == 0 || head.next_ordinal > u64::from(policy.max_history_frames) {
            return Err(E::Invalid("consumed Assignment journal count"));
        }
        let maximum_record = policy
            .max_frame_bytes
            .checked_add(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64)
            .ok_or(E::Invalid("Assignment journal record extent"))?;
        let maximum_storage = open.material.native_assignment_journal_storage_limit_v2();
        let slot_bytes = count
            .checked_mul(size_of::<NativeCommittedAssignmentRecordV2>() as u64)
            .ok_or(E::Invalid("Assignment control index extent"))?;
        *remaining_heap = remaining_heap.checked_sub(slot_bytes).ok_or(E::Unavailable("Assignment control index heap"))?;
        lease.grow_pending_memory_v1(slot_bytes).map_err(E::Resource)?;
        let count = usize::try_from(count).map_err(|_| E::Invalid("Assignment control index address space"))?;
        let mut controls = Vec::<NativeCommittedAssignmentRecordV2>::new();
        let mut result_at: Option<usize> = None;
        charge_archive_work_v2(remaining_work, open.material.native_preimages.source_policy.work.per_control)?;
        let poster = poster_funding_v2(&rows, id)?;
        let mut last_poster_payment: Option<(AcceptedMaterial, AssignmentFundingProjectionV2)> = None;
        let mut creator_index = None;
        controls.try_reserve_exact(count).map_err(|_| E::Unavailable("Assignment control index allocation"))?;
        if controls.capacity() > count {
            return Err(E::Unavailable("Assignment control index allocation exceeds quote"));
        }
        lease.materialized_v1();
        let mut remaining_storage =
            maximum_storage.checked_sub(open.raw.len() as u64).ok_or(E::Invalid("original Open exceeds Assignment journal extent"))?;
        // The live Case and unused-return paths see actual pre-event
        // transactions. Independently join their literal records to the
        // selected payment rows and complete roster, just as at restart.
        let aux = &state.kernel_route_state_v1().ok_or(E::Unavailable("Assignment history route"))?.aux;
        let selected_fault = |e| archive_store_fault_v2(e, "Assignment controls and selected payment history");
        let mut payments = Payments::for_history(
            aux,
            &open.assignment,
            *remaining_heap,
            *remaining_work,
            PaymentOrder::Export,
            head.next_ordinal,
            Some(&open.material),
        )
        .map_err(selected_fault)?;
        let temporary = payments.heap;
        *remaining_heap = remaining_heap.checked_sub(temporary).ok_or(E::Unavailable("selected payment index heap"))?;
        charge_archive_work_v2(remaining_work, payments.work)?;
        // Recorded work belongs to one original budget for A and all J.
        // The cost of restoring their actual transactions is metered apart.
        let mut receipt_work = open.material.custody.replay_work;
        let mut previous_header = open.frame.header;
        let mut prior = open.frame.append_to(None, head.retention_until_daa).map_err(|_| E::Invalid("retained Open head"))?;
        for ordinal in 1..head.next_ordinal {
            charge_archive_work_v2(remaining_work, open.material.native_preimages.source_policy.work.per_control)?;
            let Some(NativeRowBody::AssignmentJournalFrame(frame)) = rows
                .read(NativeRowKey::AssignmentJournalFrame { assignment: id, ordinal })
                .map_err(|_| E::Invalid("rooted Assignment control codec"))?
                .map(|row| row.body)
            else {
                return Err(E::Unavailable("rooted Assignment control frame"));
            };
            if frame.header.assignment != id || frame.header.ordinal != ordinal {
                return Err(E::Invalid("rooted Assignment control subject"));
            }
            kaspa_consensus_core::palw_positive_rows_v2::assignment::assignment_frame_carrier_v2(&previous_header, &frame)
                .map_err(|_| E::Invalid("Assignment control does not follow its original carrier"))?;
            previous_header = frame.header;
            let next =
                frame.append_to(Some(&prior), head.retention_until_daa).map_err(|_| E::Invalid("rooted Assignment control chain"))?;
            let payload = u64::from(frame.header.payload_bytes);
            let bytes = payload + ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
            if bytes > maximum_record {
                return Err(E::Invalid("rooted Assignment control exceeds original frame cap"));
            }
            *remaining_heap = remaining_heap.checked_sub(bytes).ok_or(E::Unavailable("Assignment control raw heap"))?;
            remaining_storage = remaining_storage.checked_sub(bytes).ok_or(E::Invalid("Assignment control storage cap"))?;
            charge_archive_work_v2(remaining_work, 4 * bytes)?;
            lease.grow_pending_memory_v1(bytes).map_err(E::Resource)?;
            let raw = self.read_assignment_archive_record_v2(frame, bytes)?;
            lease.materialized_v1();
            let record =
                AssignmentJournalRecordViewV2::decode(&raw, bytes).map_err(|_| E::Invalid("retained Assignment control codec"))?;
            if record.frame() != frame {
                return Err(E::Invalid("literal Assignment control differs from rooted frame"));
            }
            // The reward script was fixed at the actual Result acceptance.
            // A later bond view cannot substitute for that original prefix.
            let result_prefix = result_at
                .map(|n| controls[n].carriage().prefix_state())
                .transpose()
                .map_err(|_| E::Unavailable("original Result payout prefix"))?;
            let (_, invoice) =
                retained_event(&record, &mut payments, aux, Some((&open.material, &mut receipt_work))).map_err(selected_fault)?;
            let accepted = if let Some((boundary, receipt)) = invoice {
                if receipt.purpose != AssignmentMetadataPurposeV2::Admission {
                    return Err(E::Unavailable("signed fixed catalogue and final presentation required"));
                }
                let (bytes, original) = controls.last().map_or((open.raw.as_slice(), &open.carriage), |r| (r.raw(), r.carriage()));
                let work = (bytes.len() as u64).checked_mul(2).ok_or(E::Invalid("admission input work overflow"))?;
                charge_archive_work_v2(remaining_work, work)?;
                let previous = AssignmentJournalRecordViewV2::decode(bytes, maximum_record)
                    .map_err(|_| E::Invalid("missing original admission carrier"))?;
                boundary
                    .check_admission_inputs_v2(&frame.header, &receipt, &previous)
                    .map_err(|_| E::Invalid("admission differs from preceding Open or Join"))?;
                if previous.header().origin != original.origin() || original.origin().event_ordinal != 0 {
                    return Err(E::Invalid("admission predecessor is not the original native operation"));
                }
                // Reconstruct the new prefix with its own leases and Full
                // check. Never clone the original lease or reuse its root.
                self.load_positive_accepted_carriage_v2(
                    parent,
                    state,
                    NativeArchiveBoundaryV2::Admission(boundary, frame, receipt, original, &open.material),
                    *remaining_heap,
                    *remaining_work,
                )?
            } else {
                self.load_positive_assignment_carriage_v2(
                    (parent, state),
                    (record, &open.material, open.relay_open),
                    payload,
                    result_prefix,
                    *remaining_heap,
                    *remaining_work,
                )?
            };
            if frame.header.kind == AssignmentJournalEventKindV2::BindResult && result_at.replace(controls.len()).is_some() {
                return Err(E::Invalid("multiple Result bindings in one Assignment history"));
            }
            charge_archive_work_v2(remaining_work, accepted.work)?;
            let prefix = accepted.carriage.prefix_state().map_err(|_| E::Unavailable("Assignment control pre-event state"))?;
            let prefix_rows = PositiveRowsV2::new(prefix);
            let Some(NativeRowBody::AssignmentJournalHead(actual_prior)) = prefix_rows
                .read(NativeRowKey::AssignmentJournalHead(id))
                .map_err(|_| E::Invalid("Assignment control pre-event head codec"))?
                .map(|row| row.body)
            else {
                return Err(E::Invalid("Assignment control pre-event head absent"));
            };
            if frame.header.kind == AssignmentJournalEventKindV2::Settlement {
                charge_archive_work_v2(remaining_work, open.material.native_preimages.source_policy.work.per_control)?;
                let before = poster_funding_v2(&prefix_rows, id)?;
                if !AssignmentFundingProjectionV2::matches_poster_history_v2(&poster, &before, last_poster_payment) {
                    return Err(E::Invalid("Assignment debit does not follow the previous retained payment"));
                }
                // Match the actual writer to the selected input too. A J
                // cannot consume the poster's outpoint under another key.
                let debit = accepted.carriage.transaction().inputs.first().ok_or(E::Invalid("Assignment debit missing input"))?;
                let coin = before.current_outpoint.map(kaspa_consensus_core::palw_positive_assignment_funds_v2::native_assignment_outpoint_v2);
                if (coin == Some(debit.previous_outpoint)) != accepted.poster_after.is_some() {
                    return Err(E::Invalid("Assignment funding writer and spent account differ"));
                }
                if let Some(after) = accepted.poster_after {
                    last_poster_payment = Some((frame.payload, after));
                    creator_index = Some(controls.len());
                }
            }
            if actual_prior != prior {
                return Err(E::Invalid("Assignment control pre-event history differs"));
            }
            *remaining_heap = remaining_heap.checked_sub(accepted.heap).ok_or(E::Unavailable("Assignment control carriage heap"))?;
            controls.push(NativeCommittedAssignmentRecordV2::from_native_history_v2(raw, accepted.carriage));
            prior = next;
        }
        if prior != head || !AssignmentFundingProjectionV2::matches_poster_history_v2(&poster, &poster, last_poster_payment) {
            return Err(E::Invalid("Assignment control history differs from rooted head or payment cursor"));
        }
        // Consume the index before restoring its temporary heap headroom.
        // Decoding, joins and comparisons stay charged to this replay.
        payments.finish().map_err(selected_fault)?;
        *remaining_heap = remaining_heap.checked_add(temporary).ok_or(E::Invalid("selected payment heap overflow"))?;
        let creator = creator_index.map_or(&open.carriage, |n| controls[n].carriage());
        *remaining_work = open
            .material
            .check_recovered_poster_relay_v2(state, &open.assignment, &poster, creator, (*remaining_heap, *remaining_work))
            .map_err(|e| debit_fault_v2(e, "poster relay differs from the original or latest debit"))?;
        Ok(controls)
    }

    /// Copy a previously reserved frame without holding the DB guard across
    /// native accepted-transaction or delta lookups.
    fn read_assignment_archive_record_v2(
        &self,
        frame: AssignmentJournalFrameRow,
        bytes: u64,
    ) -> Result<Vec<u8>, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        self.palw_state_v2_store
            .read()
            .with_positive_assignment_journal_record_v2(frame.header.id(), bytes, |raw| {
                if raw.len() as u64 != bytes {
                    return Err(E::Invalid("Assignment archive record differs from rooted extent"));
                }
                let mut copy = Vec::new();
                copy.try_reserve_exact(raw.len()).map_err(|_| E::Unavailable("Assignment archive allocation"))?;
                if copy.capacity() as u64 > bytes {
                    return Err(E::Unavailable("Assignment archive allocation exceeds quote"));
                }
                copy.extend_from_slice(raw);
                Ok(copy)
            })
            .map_err(|error| archive_store_fault_v2(error, "rooted Assignment archive bytes"))?
    }

    fn retained_case_bind_result_v2(
        state: &PalwChainStateV2,
        case: CaseJournalRecordView<'_>,
        boundary: AssignmentCaseBoundaryV2,
        native_body: &[u8],
        remaining_work: &mut u64,
    ) -> Result<AssignmentJournalFrameRow, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        use kaspa_consensus_core::palw_positive_court_v2::coordinator::assignment_body::scan_assignment_continuation_id_v2;

        let assignment = scan_assignment_continuation_id_v2(native_body).map_err(|_| E::Invalid("initial Case Assignment id"))?;
        let frame = rooted_initial_assigned_case_bind_v2(state, assignment, case, boundary).map_err(|why| match why {
            PositiveRowErrorV2::MissingRequiredRow | PositiveRowErrorV2::MissingKernelRoute => {
                E::Unavailable("rooted initial Case bind")
            }
            _ => E::Invalid("rooted initial Case bind differs"),
        })?;
        let payload_bytes = u64::from(frame.header.payload_bytes);
        let record_bytes = payload_bytes + ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
        // Charge the later full decode, hash and byte comparison before
        // fetching the selected controls. They are read once, in order.
        charge_archive_work_v2(remaining_work, 3 * record_bytes)?;
        Ok(frame)
    }

    /// Walk a rooted Case head backwards and copy its verified raw records in
    /// execution order. Both reads are budgeted before hashing. Release the
    /// store lock before any caller reconstructs the archived native prefixes.
    fn load_rooted_case_journal_bytes_v2(
        &self,
        pin: CaseJournalPinV2,
        mut limits: CaseJournalChainLimitsV2,
        maximum_heap: u64,
        maximum_work: u64,
    ) -> Result<NativeCaseJournalBytesV2, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        if [maximum_heap, maximum_work].into_iter().any(|n| n == 0 || n == u64::MAX) {
            return Err(E::Invalid("Case journal limits must be finite"));
        }
        if pin.head.sequence == 0 || pin.head.sequence > limits.max_events {
            return Err(E::Invalid("Case journal head sequence is outside its original bound"));
        }
        let reads = pin.head.sequence.checked_mul(2).ok_or(E::Invalid("Case journal read count overflow"))?;
        // Two reads, four hash passes and one retained copy per unique byte.
        // Cap the shared checker's two-pass raw input before the first lookup.
        let unique_work = maximum_work.checked_sub(reads).ok_or(E::Unavailable("Case journal read work cap"))? / 7;
        let byte_work = unique_work * 2;
        limits.max_total_record_bytes = limits.max_total_record_bytes.min(byte_work);
        let index = pin.head.sequence.checked_mul(size_of::<Digest>() as u64).ok_or(E::Invalid("Case journal index overflow"))?;
        limits.max_index_bytes = limits.max_index_bytes.min(index);
        let fixed = size_of::<CheckedCaseJournalLinksV2>() as u64
            + kaspa_consensus_core::palw_native_resource_v1::positive_journal::POSITIVE_JOURNAL_DECODE_WORKSPACE_BYTES_V1 as u64;
        let scratch = index.checked_add(fixed).ok_or(E::Invalid("Case journal workspace overflow"))?;
        let remainder = maximum_heap.checked_sub(scratch).ok_or(E::Unavailable("Case journal index heap cap"))?;
        let _scratch =
            reserve_native_pending_requests_v1(scratch).map_err(E::Resource)?.ok_or(E::Unavailable("Case journal index lease"))?;
        let store = self.palw_state_v2_store.read();
        let checked = check_case_journal_links_v2(&*store, pin, limits).map_err(case_journal_fault_v2)?;
        let (retained, work) =
            case_journal_retained_quote_v2(checked.quote()).ok_or(E::Invalid("Case journal retained quote overflow"))?;
        if retained > remainder || work > maximum_work {
            return Err(E::Unavailable("Case journal retained heap or replay work cap"));
        }
        let lease = reserve_native_pending_requests_v1(retained)
            .map_err(E::Resource)?
            .ok_or(E::Unavailable("Case journal raw records lease"))?;
        let count = usize::try_from(pin.head.sequence).map_err(|_| E::Invalid("Case journal count address space"))?;
        let mut records = Vec::new();
        records.try_reserve_exact(count).map_err(|_| E::Unavailable("Case journal record vector allocation"))?;
        if records.capacity() > count {
            return Err(E::Unavailable("Case journal record vector exceeded its lease"));
        }
        checked
            .visit_forward(&*store, |record| {
                let raw = record.raw_bytes();
                let mut copy = Vec::new();
                copy.try_reserve_exact(raw.len()).map_err(|_| E::Unavailable("Case journal raw record allocation"))?;
                if copy.capacity() > raw.len() {
                    return Err(E::Unavailable("Case journal raw record allocation exceeded its lease"));
                }
                copy.extend_from_slice(raw);
                records.push(copy);
                Ok(())
            })
            .map_err(|error| match error {
                CaseJournalVisitErrorV2::Chain(error) => case_journal_fault_v2(error),
                CaseJournalVisitErrorV2::Visitor(error) => error,
            })?;
        lease.materialized_v1();
        Ok(NativeCaseJournalBytesV2 { records, work, heap: retained, lease })
    }

    /// Resolve the exact rooted records against original native acceptance.
    /// The caller derives the pin and limits from the rooted Assignment/Case.
    /// This returns retained data for the Case factory, without a verdict.
    fn load_rooted_case_journal_carriages_v2(
        &self,
        (parent, state): (BlockHash, &PalwChainStateV2),
        anchor: &kaspa_consensus_core::palw_state_v2::AssignedCaseAnchorV2,
        limits: CaseJournalChainLimitsV2,
        maximum_heap: u64,
        maximum_work: u64,
    ) -> Result<NativeCaseJournalCarriagesV2, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let (assignment, pin) = anchor.subject();
        let NativeCaseJournalBytesV2 { records: raw_records, work, heap, mut lease } =
            self.load_rooted_case_journal_bytes_v2(pin, limits, maximum_heap, maximum_work)?;
        let count = raw_records.len();
        let output_heap = (count as u64)
            .checked_mul(size_of::<NativeCommittedCaseRecordV2>() as u64)
            .and_then(|bytes| bytes.checked_add(size_of::<NativeCaseJournalCarriagesV2>() as u64))
            .ok_or(E::Invalid("Case carriage vector heap overflow"))?;
        let mut remaining_heap = maximum_heap
            .checked_sub(heap)
            .and_then(|n| n.checked_sub(output_heap))
            .ok_or(E::Unavailable("Case carriage vector heap cap"))?;
        let mut remaining_work = maximum_work.checked_sub(work).ok_or(E::Unavailable("Case carriage replay work cap"))?;
        let scratch =
            kaspa_consensus_core::palw_native_resource_v1::positive_journal::POSITIVE_JOURNAL_DECODE_WORKSPACE_BYTES_V1 as u64;
        remaining_heap = remaining_heap.checked_sub(scratch).ok_or(E::Unavailable("Case carriage decode workspace cap"))?;
        let _scratch = reserve_native_pending_requests_v1(scratch)
            .map_err(E::Resource)?
            .ok_or(E::Unavailable("Case carriage decode workspace lease"))?;
        lease.grow_pending_memory_v1(output_heap).map_err(E::Resource)?;
        let mut records = Vec::new();
        records.try_reserve_exact(count).map_err(|_| E::Unavailable("Case carriage vector allocation"))?;
        if records.capacity() > count {
            return Err(E::Unavailable("Case carriage vector exceeded its lease"));
        }
        lease.materialized_v1();
        let mut bind = None;
        for raw in raw_records {
            // Bound framing, aux boundary decoding/hashing and comparison of
            // the literal journal payload to the accepted transaction.
            let scan_work = (raw.len() as u64).checked_mul(4).ok_or(E::Invalid("Case carriage scan work overflow"))?;
            charge_archive_work_v2(&mut remaining_work, scan_work)?;
            let record =
                CaseJournalRecordView::decode(&raw, limits.record_limits).map_err(|_| E::Invalid("Case journal record framing"))?;
            let boundary = exact_case_boundary_v2(record)?;
            let accepted = self.load_positive_accepted_carriage_v2(
                parent,
                state,
                NativeArchiveBoundaryV2::Case(boundary, record),
                remaining_heap,
                remaining_work,
            )?;
            if !assigned_case_native_carrier_matches_v2(accepted.carriage.transaction(), record) {
                return Err(E::Invalid("original actual Case carrier differs from journal"));
            }
            charge_archive_work_v2(&mut remaining_work, accepted.work)?;
            remaining_heap = remaining_heap.checked_sub(accepted.heap).ok_or(E::Unavailable("retained Case carriage heap cap"))?;
            let header = record.header();
            if header.sequence == 1 {
                let native_body = &accepted.carriage.transaction().payload[3..];
                let frame = Self::retained_case_bind_result_v2(state, record, boundary, native_body, &mut remaining_work)?;
                if frame.header.assignment != assignment || bind.replace((frame, boundary)).is_some() {
                    return Err(E::Invalid("duplicate or unrelated initial Case bind"));
                }
            } else {
                let prefix = accepted.carriage.prefix_state().map_err(|_| E::Unavailable("archived Case pre-event state"))?;
                let prior = anchor.predecessor(prefix).map_err(|_| E::Invalid("archived Case prefix links"))?;
                if prior.scope != pin.scope || prior.head.sequence != header.sequence - 1 || prior.head.head != header.previous {
                    return Err(E::Invalid("archived Case prefix differs from its predecessor"));
                }
            }
            records.push(NativeCommittedCaseRecordV2::from_native_history_v2(raw, accepted.carriage));
        }
        Ok(NativeCaseJournalCarriagesV2 {
            bind: bind.ok_or(E::Unavailable("initial Case bind"))?,
            records,
            work: maximum_work - remaining_work,
            heap: maximum_heap - remaining_heap - scratch,
            lease,
        })
    }

    /// Read original decode rules for a continuation against the actual walk's
    /// selected-parent state. Absence of an Assignment row can be a later
    /// same-block intake. Missing history for an existing row is unavailable.
    pub(in crate::pipeline::virtual_processor) fn original_assignment_rules_v2(
        &self,
        parent: BlockHash,
        state: &PalwChainStateV2,
        assignment: AssignmentId,
        continuation_body: Option<&[u8]>,
    ) -> Result<
        Option<(NativeAssignmentRulesV2, NativeAcceptedCaseCarriageV2, AssignmentAdmissionMaterialV2)>,
        NativeAssignmentArchiveErrorV2,
    > {
        use NativeAssignmentArchiveErrorV2 as E;
        use misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2;
        let Some(open) = self.load_original_assignment_open_v2(parent, state, assignment, continuation_body)? else {
            return Ok(None);
        };
        let rules = if continuation_body.is_some_and(|body| body.get(4) == Some(&12) && body.get(69) == Some(&0)) {
            if !matches!(open.assignment.status, AssignmentStatusV2::Cancelled | AssignmentStatusV2::ExpiredUnconsumed) {
                return Err(E::InvalidContinuation);
            }
            let workspace = (6 * size_of::<NativeRowValue>() + 2 * MAX_NATIVE_KEY_BYTES) as u64;
            let mut lease =
                reserve_native_pending_requests_v1(workspace).map_err(E::Resource)?.ok_or(E::Unavailable("Assignment close lease"))?;
            let retained = open
                .assignment
                .native_heap_v1("Assignment close")
                .add::<OriginalAssignmentOpenArchiveV2>(open.material.native_heap_v1("Assignment close material"), "original Open");
            let retained = retained.bytes().ok_or(E::Resource(retained))?;
            let mut heap = open
                .material
                .custody
                .heap_bytes
                .min(open.material.native_preimages.physical.max_heap_bytes)
                .checked_sub(workspace)
                .and_then(|h| h.checked_sub(open.heap))
                .and_then(|h| h.checked_sub(open.raw.capacity() as u64))
                .and_then(|h| h.checked_sub(retained))
                .ok_or(E::Unavailable("Assignment close archive heap"))?;
            let mut work = open
                .material
                .custody
                .replay_work
                .min(open.material.assignment_policy.max_replay_work)
                .checked_sub(open.work)
                .ok_or(E::Unavailable("Assignment close archive work"))?;
            let records = self.load_assignment_control_history_v2((parent, state), &open, &mut lease, &mut heap, &mut work)?;
            open.rules.with_unconsumed_history_v2(state, assignment, &open.material, &open.carriage, &records).map_err(|error| {
                match error {
                    kaspa_consensus_core::palw_state_v2::PalwStateV2Error::NativeResource(why) => E::Resource(why),
                    kaspa_consensus_core::palw_state_v2::PalwStateV2Error::NativeContextUnavailable(_) => {
                        E::Unavailable("retained Assignment close")
                    }
                    _ => E::InvalidContinuation,
                }
            })?
        } else {
            open.rules
        };
        Ok(Some((rules, open.carriage, open.material)))
    }

    fn load_original_assignment_open_v2(
        &self,
        parent: BlockHash,
        state: &PalwChainStateV2,
        assignment: AssignmentId,
        continuation_body: Option<&[u8]>,
    ) -> Result<Option<OriginalAssignmentOpenArchiveV2>, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let workspace = (4 * std::mem::size_of::<NativeRowValue>()
            + 2 * std::mem::size_of::<AssignmentAdmissionMaterialV2>()
            + 2 * MAX_NATIVE_KEY_BYTES) as u64;
        let _workspace =
            reserve_native_pending_requests_v1(workspace).map_err(E::Resource)?.ok_or(E::Unavailable("original rules workspace"))?;
        let rows = PositiveRowsV2::new(state);
        let row = match rows.read(NativeRowKey::Assignment(assignment)) {
            Ok(Some(value)) => match value.body {
                NativeRowBody::Assignment(row) => row,
                _ => return Err(E::Invalid("original Assignment key/value mismatch")),
            },
            Ok(None) | Err(PositiveRowErrorV2::MissingKernelRoute) => return Ok(None),
            Err(_) => return Err(E::Invalid("original Assignment row malformed")),
        };
        let frame = rows
            .read(NativeRowKey::AssignmentJournalFrame { assignment, ordinal: 0 })
            .map_err(|_| E::Invalid("original Assignment frame key/value"))?
            .ok_or(E::Unavailable("original Assignment frame missing"))?;
        let NativeRowBody::AssignmentJournalFrame(frame) = frame.body else {
            return Err(E::Invalid("original Assignment frame kind"));
        };
        if frame.header.kind != AssignmentJournalEventKindV2::Open || frame.header.origin != row.origin {
            return Err(E::Invalid("original Assignment frame differs from rooted origin"));
        }
        let max_payload = u64::from(frame.header.payload_bytes);
        let record_bytes = max_payload + ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
        let lease = reserve_native_pending_requests_v1(record_bytes)
            .map_err(E::Resource)?
            .ok_or(E::Unavailable("original Open bytes lease"))?;
        let raw = self.read_assignment_archive_record_v2(frame, record_bytes)?;
        lease.materialized_v1();
        let record =
            AssignmentJournalRecordViewV2::decode(&raw, record_bytes).map_err(|_| E::Invalid("original Open journal codec"))?;
        let (view, inventory) = AssignmentAdmissionMaterialViewV2::from_selected_open_v2(&row, &frame, &record)
            .map_err(|_| E::Invalid("original Open frame, literal carrier or quoted history differs from rooted Assignment"))?;
        if inventory.record_bytes != raw.len() as u64 {
            return Err(E::Invalid("original Open physical extent"));
        }
        let rules = NativeAssignmentRulesV2::from_original_material_data_v2(&row, &view.material)
            .map_err(|_| E::Invalid("original Assignment rule scope"))?;
        if let Some(body) = continuation_body {
            let limits = rules.body_limits().map_err(|_| E::Invalid("original Assignment body limits"))?;
            kaspa_consensus_core::palw_positive_court_v2::coordinator::assignment_body::scan_assignment_body_v2(body, limits)
                .map_err(|_| E::InvalidContinuation)?;
        }
        let replay_heap = view.material.custody.heap_bytes.min(view.material.native_preimages.physical.max_heap_bytes);
        let accepted = self.load_positive_assignment_carriage_v2(
            (parent, state),
            (record, &view.material, view.relay_open()),
            max_payload,
            None,
            replay_heap,
            view.material.custody.replay_work,
        )?;
        let prefix = accepted.carriage.prefix_state().map_err(|_| E::Unavailable("original Open pre-event state"))?;
        view.material
            .check_registered_class_v2(prefix)
            .map_err(|_| E::Invalid("original registered TIR class differs from the Open descriptor"))?;
        if !matches!(PositiveRowsV2::new(prefix).read(NativeRowKey::Assignment(assignment)), Ok(None)) {
            return Err(E::Invalid("original Open did not start at an absent Assignment"));
        }
        let anchor = BlockHash::from_bytes(row.bundle.terms.branch_anchor.0);
        if !self
            .gc2_is_chain_ancestor_checked_v1(anchor, accepted.carriage.selected_parent())
            .map_err(|_| E::Unavailable("original signed ancestor reachability"))?
        {
            return Err(E::Invalid("signed Assignment anchor is outside original selected chain"));
        }
        let anchor_daa = self.headers_store.get_daa_score(anchor).map_err(|_| E::Unavailable("original signed ancestor header"))?;
        let mut remaining_work =
            view.material.custody.replay_work.checked_sub(accepted.work).ok_or(E::Invalid("original replay work cap"))?;
        let registration_heap = replay_heap.checked_sub(accepted.heap).ok_or(E::Unavailable("original Open exhausted replay heap"))?;
        self.check_original_tir_registration_archive_v2(
            prefix,
            &view.material.registered,
            view.material.origin,
            registration_heap,
            &mut remaining_work,
        )?;
        let verified = prefix
            .check_original_assignment_verifier_work_v2(&view, anchor_daa, row.bundle.terms.result_before_daa, remaining_work)
            .map_err(|_| E::Invalid("original verifier candidates differ or exceed replay budget"))?;
        charge_archive_work_v2(&mut remaining_work, verified)?;
        if continuation_body
            .is_some_and(|body| r1_terminal_request_v2(view.material.version, view.material.revision, assignment, body))
        {
            kaspa_core::debug!(
                "[palw-assignment] original r1 Open lacks signed terminal storage and service inventory for {:?}, actual {:?}, unallocated history bytes {:?}",
                assignment,
                inventory,
                view.material.native_unallocated_history_bytes_v2(),
            );
            return Err(E::InvalidContinuation);
        }
        let work = view.material.custody.replay_work - remaining_work;
        Ok(Some(OriginalAssignmentOpenArchiveV2 {
            assignment: row,
            frame,
            relay_open: view.relay_open(),
            material: view.material,
            rules,
            raw,
            carriage: accepted.carriage,
            lease,
            heap: accepted.heap,
            work,
        }))
    }

    /// Resolve the original profile from the accepted Assignment's rooted
    /// Open record. Registration cannot replace it with the current Params.
    pub(in crate::pipeline::virtual_processor) fn case_relay_original_contract_v2(
        &self,
        parent: BlockHash,
        state: &PalwChainStateV2,
        terms: &FundingRelayTermsV2,
        physical: &FundingRelayPhysicalProfileV2,
        outer_heap: u64,
    ) -> Result<Option<(AssignmentRelayOpenV2, u64)>, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        use kaspa_consensus_core::palw_positive_funding_relay_v2::{CASE_RELAY_OPEN_LOOKUP_READS_V2, CaseRelayOpenReplayQuoteV2};
        let scratch = CaseRelayOpenReplayQuoteV2::scratch_bytes();
        let Some(pin_heap) = physical.max_heap_bytes.checked_sub(outer_heap).and_then(|bytes| bytes.checked_sub(scratch)) else {
            return Ok(None);
        };
        if physical.max_replay_reads < CASE_RELAY_OPEN_LOOKUP_READS_V2 {
            return Ok(None);
        }
        let _lease = reserve_native_pending_requests_v1(scratch)
            .map_err(E::Resource)?
            .ok_or(E::Unavailable("Case relay original scope workspace"))?;
        let rows = PositiveRowsV2::new(state);
        let row = match rows.read(NativeRowKey::Assignment(terms.assignment)) {
            Ok(Some(value)) => match value.body {
                NativeRowBody::Assignment(row) => row,
                _ => return Err(E::Invalid("Case relay original Assignment kind")),
            },
            Ok(None) | Err(PositiveRowErrorV2::MissingKernelRoute) => return Ok(None),
            Err(_) => return Err(E::Invalid("Case relay original Assignment codec")),
        };
        if row.bundle.terms.ruleset != terms.contract_ruleset
            || row.bundle.terms.network != terms.contract_network
            || row.bundle.terms.branch_anchor != terms.contract_anchor
            || match terms.target {
                RelayTargetV2::InitialProver { prover, .. } => prover != terms.payer_bond || prover == row.bundle.terms.prover,
                RelayTargetV2::Continuation { .. }
                    if terms.funding_purpose
                        == misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::ProverJoin =>
                {
                    terms.payer_bond == row.bundle.terms.prover
                }
                _ => row.bundle.terms.poster != terms.payer_bond,
            }
        {
            return Ok(None);
        }
        if !self
            .gc2_is_chain_ancestor_checked_v1(BlockHash::from_bytes(row.origin.accepting_block.0), parent)
            .map_err(|_| E::Unavailable("Case relay Assignment reachability"))?
        {
            return Err(E::Invalid("Case relay Assignment is outside the selected lineage"));
        }
        let frame = rows
            .read(NativeRowKey::AssignmentJournalFrame { assignment: terms.assignment, ordinal: 0 })
            .map_err(|_| E::Invalid("Case relay original Open frame codec"))?
            .ok_or(E::Unavailable("Case relay original Open frame"))?;
        let NativeRowBody::AssignmentJournalFrame(frame) = frame.body else {
            return Err(E::Invalid("Case relay original Open frame kind"));
        };
        if frame.header.kind != AssignmentJournalEventKindV2::Open || frame.header.origin != row.origin {
            return Err(E::Invalid("Case relay original Open frame differs from Assignment"));
        }
        let quote = CaseRelayOpenReplayQuoteV2::for_payload(frame.header.payload_bytes)
            .map_err(|_| E::Invalid("Case relay original Open quote"))?;
        let record_bytes = quote.record_bytes;
        let work = quote.work;
        if record_bytes > pin_heap || work > physical.max_replay_work {
            return Ok(None);
        }
        let _record = reserve_native_pending_requests_v1(record_bytes)
            .map_err(E::Resource)?
            .ok_or(E::Unavailable("Case relay original Open pin"))?;
        self.palw_state_v2_store
            .read()
            .with_positive_assignment_journal_record_v2(frame.header.id(), record_bytes, |raw| {
                let record = AssignmentJournalRecordViewV2::decode(raw, record_bytes)
                    .map_err(|_| E::Invalid("Case relay original Open record"))?;
                let (material, _) = AssignmentAdmissionMaterialViewV2::from_selected_open_v2(&row, &frame, &record)
                    .map_err(|_| E::Invalid("Case relay original Open frame, consents or price"))?;
                Ok(material.relay_open().map(|open| (open, work)))
            })
            .map_err(|error| archive_store_fault_v2(error, "Case relay original Open bytes"))?
    }

    /// Reconstruct a genuine Assignment control event from the original native
    /// stores. The caller still has to choose its record from CURRENT rooted
    /// history and replay duties/custody. This method issues no admission or
    /// accounting capability and never reselects a later intake profile.
    fn load_positive_assignment_carriage_v2(
        &self,
        (current_selected_parent, current_state): (BlockHash, &PalwChainStateV2),
        (record, material, relay_open): (
            AssignmentJournalRecordViewV2<'_>,
            &AssignmentAdmissionMaterialV2,
            Option<AssignmentRelayOpenV2>,
        ),
        maximum_payload: u64,
        result_prefix: Option<&PalwChainStateV2>,
        maximum_heap: u64,
        maximum_work: u64,
    ) -> Result<NativeArchiveCarriageV2, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let (boundary, native_body) = AssignmentControlBoundaryV2::native_body_from_record_data_v2(&record, maximum_payload)
            .map_err(|_| E::Invalid("invalid original Assignment control carriage framing"))?;
        let accepted = self.load_positive_accepted_carriage_v2(
            current_selected_parent,
            current_state,
            NativeArchiveBoundaryV2::Assignment(boundary, record.frame(), result_prefix, material, relay_open),
            maximum_heap,
            maximum_work,
        )?;
        let tx = accepted.carriage.transaction();
        if tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
            || tx.payload.get(..3) != Some(&[1, 0, 176])
            || tx.payload.get(3..) != Some(native_body)
        {
            return Err(E::Invalid("original actual Assignment carrier differs from journal"));
        }
        Ok(accepted)
    }

    /// Connect the concrete archive to core's original admission reconstruction.
    /// The limits here bound archive reads/retention, not the complete admission
    /// planner CPU/IO tariff. Live accepted-order intake must account for both.
    pub(super) fn restore_tfp1_original_request_inputs_v3(
        &self,
        current_selected_parent: BlockHash,
        current_state: &PalwChainStateV2,
        claim: kaspa_consensus_core::Hash64,
        maximum_archive_heap: u64,
        maximum_archive_work: u64,
    ) -> Result<NativeRestoredTfp1OriginalV3, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let archived = self.load_tfp1_original_carriage_v1(
            current_selected_parent,
            current_state,
            claim,
            maximum_archive_heap,
            maximum_archive_work,
        )?;
        let point = archived.original_point_v3()?;
        let parent = archived.original_parent_v3()?;
        // A protected original carries no class-registration operation. Resolve
        // its block rules and source bootstrap at its actual selected parent.
        // The core separately uses the archived executed prefix for policy/book.
        let extras = self.palw_transition_extras_for_objects(parent, &point, &[]).into_legacy_extras();
        let params = self.palw_state_params_v2.as_ref().ok_or(E::Unavailable("native state parameters"))?;
        let inputs = kaspa_consensus_core::palw_positive_contract_v2::restore_protected_native_carriage_v3(
            current_state,
            parent,
            &archived.carriage,
            &point,
            &extras,
            params,
        )
        .map_err(|error| match error {
            NativeDecodeErrorV1::Resource(coverage) => E::Resource(coverage),
            NativeDecodeErrorV1::Decode(_) => E::Invalid("archived protected original reconstruction differs"),
        })?;
        if inputs.claim_v3() != claim {
            return Err(E::Invalid("restored protected original names another claim"));
        }
        Ok(NativeRestoredTfp1OriginalV3 { inputs, archive_work: archived.work })
    }

    /// Prepare a request at its actual candidate prefix using the concrete
    /// native archive. The immutable parent is for archive ancestry; Panel,
    /// slot and signature checks use the executed prefix. A caller must repeat
    /// this preparation after filtering/reordering and discard the whole body
    /// if subsequent fee reconciliation fails. No public tariff is selected
    /// here: the pricing owner must include archive work as well as execution.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_tfp1_manifest_request_v3(
        &self,
        current_selected_parent: BlockHash,
        current_parent: &PalwChainStateV2,
        current_parent_root: kaspa_consensus_core::Hash64,
        executed_prefix: &PalwChainStateV2,
        at: &PalwBlockContextV2,
        candidate: &kaspa_consensus_core::palw_positive_contract_v2::NativeManifestRequestCandidateV3,
        maximum_archive_heap: u64,
        maximum_archive_work: u64,
        quote_charge: impl FnOnce(
            kaspa_consensus_core::palw_court_service_v1::ServiceCost,
            u64,
            u64,
        ) -> Result<u64, misaka_palw_positive_contract::ContractError>,
    ) -> Result<
        Option<kaspa_consensus_core::palw_positive_contract_v2::SharedPreparedNativeManifestRequestV3>,
        NativeAssignmentArchiveErrorV2,
    > {
        use NativeAssignmentArchiveErrorV2 as E;
        candidate.check_context_v3(current_parent_root, at).map_err(|error| match error {
            NativeDecodeErrorV1::Resource(coverage) => E::Resource(coverage),
            NativeDecodeErrorV1::Decode(_) => E::Invalid("native ManifestRequest belongs to another candidate"),
        })?;
        // Absence in the executed prefix is a deterministic request refusal.
        // A present claim with unavailable/corrupt archived admission remains
        // a local history fault; it must never be converted into an omission.
        let Some(claim) = executed_prefix.claim(&candidate.claim_v3()) else { return Ok(None) };
        let frame_key =
            kaspa_consensus_core::palw_staged_court_state_v1::PalwStagedCourtKeyV1::PublicTfp1FrameV1(candidate.claim_v3());
        if executed_prefix.staged_court_row_v1(&frame_key).is_none() {
            return Ok(None); // An ordinary/legacy claim cannot authorize this protected request.
        }
        if !kaspa_consensus_core::palw_state_v2::claim_has_protected_frame_v1(executed_prefix, &candidate.claim_v3()) {
            return Err(E::Invalid("stored protected frame differs from its claim key"));
        }
        // A protected draw must be strictly later than its original in both
        // DAA and blue score (check_public_draw_record_v1). A request accepted
        // at that original point cannot have a valid drawn member yet. Omit
        // it before archive access: the original's DB rows are still pending,
        // and their absence is not a local-history failure for this request.
        if claim.accepted_daa >= at.daa_score || claim.accepted_blue_score >= at.blue_score {
            kaspa_consensus_core::palw_state_v2::palw_protected_admission_reads_back_v1(executed_prefix, &candidate.claim_v3(), claim)
                .map_err(|why| match why {
                    kaspa_consensus_core::palw_state_v2::PalwStateV2Error::NativeResource(why) => E::Resource(why),
                    _ => E::Invalid("undrawn original does not match its protected admission"),
                })?;
            if claim.accepted_daa > at.daa_score || claim.accepted_blue_score > at.blue_score {
                return Err(E::Invalid("original admission is after this candidate"));
            }
            return Ok(None);
        }
        let restored = self.restore_tfp1_original_request_inputs_v3(
            current_selected_parent,
            current_parent,
            candidate.claim_v3(),
            maximum_archive_heap,
            maximum_archive_work,
        )?;
        match candidate.prepare_at_v3(&restored.inputs, executed_prefix, current_parent_root, at, |cost, retained| {
            quote_charge(cost, retained, restored.archive_work)
        }) {
            Ok(prepared) => Ok(Some(prepared)),
            Err(NativeDecodeErrorV1::Resource(coverage)) => Err(E::Resource(coverage)),
            Err(NativeDecodeErrorV1::Decode(_)) => Ok(None),
        }
    }

    /// Restore the rooted TFO3 transaction and its exact historical native
    /// prefix and immutable selected parent. The caller must still rederive admission and authenticate the
    /// payer, FP and companion consents under the original policy.
    pub(super) fn load_tfp1_original_carriage_v1(
        &self,
        current_selected_parent: BlockHash,
        current_state: &PalwChainStateV2,
        claim: kaspa_consensus_core::Hash64,
        maximum_heap: u64,
        maximum_work: u64,
    ) -> Result<NativeArchiveCarriageV2, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        use kaspa_consensus_core::{
            palw_claim_local_v1::prefix_v1::PREFIX_DEPENDENCY_ENVELOPE_MAGIC_V1,
            palw_fp_answer_accounting_v1::PALW_FP_ANSWER_ENVELOPE_MAGIC_V1,
            palw_tir_funded_original_envelope_v1::actual_funded_payload_v1,
            palw_tir_funded_original_envelope_v3::PalwTirFundedOriginalEnvelopeV3,
        };

        if [maximum_heap, maximum_work].into_iter().any(|limit| limit == 0 || limit == u64::MAX) {
            return Err(E::Invalid("original archive limits are not finite"));
        }
        if current_state.last_point().map(|point| point.block) != Some(current_selected_parent) {
            return Err(E::Invalid("TFO3 archive state does not name the selected parent"));
        }
        let boundary = rooted_tfp1_original_history_v1(current_state, claim)
            .map_err(|_| E::Invalid("rooted TFO3 history boundary"))?
            .ok_or(E::Unavailable("rooted TFO3 history boundary unavailable"))?;
        let daa = boundary.origin.accepted_daa;
        if !self.palw_tir_public_conviction_v1.is_some_and(|fence| fence.is_active(daa)) {
            return Err(E::Invalid("TFO3 original is below its original funded fence"));
        }

        let mut accepted = self.load_positive_accepted_carriage_v2(
            current_selected_parent,
            current_state,
            NativeArchiveBoundaryV2::Tfp1Original(boundary),
            maximum_heap,
            maximum_work,
        )?;
        let tx = accepted.carriage.transaction();
        let mut remaining_work = maximum_work.checked_sub(accepted.work).ok_or(E::Unavailable("TFO3 archive replay work cap"))?;
        // FPR2 can scan the entire wrapper, and TFO3's TFO2 path visits the
        // funded body plus its nested TFO1. Charge all three visits before
        // any typed scan (the direct form uses no more than this bound).
        let framing_work = (tx.payload.len() as u64).checked_mul(3).ok_or(E::Unavailable("TFO3 archive framing work overflow"))?;
        charge_archive_work_v2(&mut remaining_work, framing_work)?;
        let prefixed = tx.payload.starts_with(PREFIX_DEPENDENCY_ENVELOPE_MAGIC_V1);
        if prefixed && !self.palw_state_params_v2.as_ref().is_some_and(|p| p.claim_local_settlement_active_at(daa)) {
            return Err(E::Invalid("TFO3 prefix wrapper was dormant at original acceptance"));
        }
        let payload = actual_funded_payload_v1(tx).map_err(|_| E::Invalid("original actual funded carrier framing"))?;
        // The validated FPR2 view begins after its magic and u32 inner length.
        // Inspect that original prefix to enforce the accounting fence even
        // when the common unwrapping view has stripped both wrappers.
        let accounting_offset = if prefixed { PREFIX_DEPENDENCY_ENVELOPE_MAGIC_V1.len() + size_of::<u32>() } else { 0 };
        if tx.payload.get(accounting_offset..).is_some_and(|bytes| bytes.starts_with(PALW_FP_ANSWER_ENVELOPE_MAGIC_V1))
            && !self.palw_fp_answer_accounting_v1.is_some_and(|fence| fence.is_active(daa))
        {
            return Err(E::Invalid("TFO3 answer wrapper was dormant at original acceptance"));
        }
        PalwTirFundedOriginalEnvelopeV3::decode_v3(payload).map_err(|_| E::Invalid("original actual carrier is not valid TFO3"))?;
        accepted.original_parent_v3()?;
        accepted.original_point_v3()?;
        accepted.work = maximum_work - remaining_work;
        Ok(accepted)
    }

    fn selected_terminal_request_v2<'h>(
        &self,
        parent: BlockHash,
        state: &PalwChainStateV2,
        source: &NativeAssignmentFullHistoryV2<'h>,
        limits: &mut TerminalLimits,
        remaining_heap: u64,
        remaining_work: &mut u64,
    ) -> Result<NativeAssignmentFullHistoryV2<'h>, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let mut history = source.fresh_request_v2(parent, state).ok_or(E::Invalid("full archive parent"))?;
        let caps = history.archive_limits_v2(parent, state).ok_or(E::Invalid("full archive selection"))?;
        bound_terminal_request_v2(limits, (remaining_heap, *remaining_work), caps);
        let (block, origin) = history.native_closing_point_v2();
        if block.as_bytes() != origin.accepting_block.0
            || !self
                .gc2_is_chain_ancestor_checked_v1(block, parent)
                .map_err(|_| E::Unavailable("terminal close reachability"))?
        {
            return Err(E::Invalid("terminal close detached from selected history"));
        }
        let header = self.headers_store.get_header(block).map_err(|_| E::Unavailable("terminal close header"))?;
        if header.daa_score != origin.accepted_daa || header.blue_score != origin.accepted_blue_score {
            return Err(E::Invalid("terminal close clock"));
        }
        let before = limits.work;
        let mut failure = None;
        let bound = history.bind_retention_clock_v2(|child| {
            retention_parent_v2(
                &mut limits.work,
                child,
                |hash| self.gc2_security_parent_checked_v1(hash).ok(),
                |hash| self.headers_store.get_compact_header_data(hash).ok().map(|h| (h.daa_score, h.blue_score)),
            )
            .map_err(|e| failure = Some(e))
            .ok()
        });
        charge_archive_work_v2(remaining_work, before - limits.work)?;
        bound.ok_or_else(|| failure.unwrap_or(E::Unavailable("retention clock or selected closing originals")))?;
        Ok(history)
    }

    /// Recreate every monetary slot from the selected balances. Only the
    /// fixed checkpoint is decoded from cold storage. Discard the entire
    /// request (including its projection lease) on any missing original.
    pub(in crate::pipeline::virtual_processor) fn recover_assignment_full_history_v2<'h>(
        &self,
        parent: BlockHash,
        state: &PalwChainStateV2,
        source: &NativeAssignmentFullHistoryV2<'h>,
        mut limits: TerminalLimits,
        remaining_heap: &mut u64,
        remaining_work: &mut u64,
    ) -> Result<(NativeAssignmentFullHistoryV2<'h>, usize), NativeAssignmentArchiveErrorV2> {
        let mut history = self.selected_terminal_request_v2(parent, state, source, &mut limits, *remaining_heap, remaining_work)?;
        let store = self.palw_state_v2_store.read();
        let mut failure = None;
        let (held, scan) = history
            .project_stored_v2(parent, state, (limits.reserved_bytes, limits.heap, limits.work), |head, origin, extent| {
                match store.read_assignment_terminal_checkpoint_v2(head, origin, extent) {
                    Ok(pair) => Some(pair),
                    Err(error) => {
                        failure = Some(archive_store_fault_v2(error, "stored terminal checkpoint"));
                        None
                    }
                }
            })
            .map_err(|error| failure.unwrap_or_else(|| projection_fault_v2(error)))?;
        charge_archive_work_v2(remaining_work, scan)?;
        charge_terminal_projection_v2(&mut limits, held, scan)?;
        let quote = store
            .check_assignment_terminal_v2(&history, limits)
            .map_err(|e| archive_store_fault_v2(e, "stored terminal originals"))?;
        drop(store);
        charge_archive_work_v2(remaining_work, quote.work)?;
        let mut available = limits.work;
        charge_archive_work_v2(&mut available, quote.work)?;
        let before = available;
        let mut heap = limits.heap;
        let start = heap;
        let result = self.load_assignment_full_history_v2(parent, state, &mut history, None, &mut heap, &mut available);
        *remaining_work -= before - available;
        let pending = result?;
        *remaining_heap -= held + (start - heap);
        Ok((history, pending))
    }

    /// A forward import must first reopen all actual accepted originals.
    /// No write lock is taken while the loader reads the native archive.
    /// A failed stage drops the owned history and leaves the batch intact.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::pipeline::virtual_processor) fn stage_assignment_full_ibd_v2<'store, 'history>(
        &'store self,
        parent: BlockHash,
        state: &PalwChainStateV2,
        source: &NativeAssignmentFullHistoryV2<'history>,
        ibd: &[NativeAssignmentIbdOriginalV2<'_>],
        mut limits: TerminalLimits,
        batch: &mut rocksdb::WriteBatch,
        remaining_heap: &mut u64,
        remaining_work: &mut u64,
    ) -> Result<StagedAssignmentTerminalV2<'store, 'history>, NativeAssignmentArchiveErrorV2> {
        let mut history = self.selected_terminal_request_v2(parent, state, source, &mut limits, *remaining_heap, remaining_work)?;
        let (held, scan) = history
            .project_executed_v2(
                parent,
                state,
                (limits.reserved_bytes, limits.heap, limits.work),
                ibd.iter().map(|owner| (owner.carriage, &**owner.delta)),
            )
            .map_err(projection_fault_v2)?;
        charge_archive_work_v2(remaining_work, scan)?;
        charge_terminal_projection_v2(&mut limits, held, scan)?;
        let mut heap = limits.heap;
        let start = heap;
        let mut work = limits.work;
        let before = work;
        let result = self.load_assignment_full_history_v2(parent, state, &mut history, Some(ibd), &mut heap, &mut work);
        *remaining_work -= before - work;
        let pending = result?;
        limits.heap = heap;
        limits.work = work;
        let mut store = self.palw_state_v2_store.write();
        let (quote, ticket) = store
            .stage_assignment_terminal_v2(batch, parent, state, &history, limits)
            .map_err(|e| archive_store_fault_v2(e, "native terminal batch"))?;
        // The quote already bounded both counters before the first put.
        *remaining_heap -= held + (start - heap) + quote.heap;
        *remaining_work -= quote.work;
        Ok(StagedAssignmentTerminalV2 { store, history, pending, _ticket: ticket })
    }

    /// Reopen a versioned native closure only through its sealed owner.
    /// An empty r1 receipt or a raw DB key cannot create this request.
    /// The index, transaction, prefix and actual accepting delta leases
    /// remain live until the closure owner drops the whole collection.
    fn load_assignment_full_history_v2(
        &self,
        parent: BlockHash,
        state: &PalwChainStateV2,
        history: &mut NativeAssignmentFullHistoryV2<'_>,
        ibd: Option<&[NativeAssignmentIbdOriginalV2<'_>]>,
        remaining_heap: &mut u64,
        remaining_work: &mut u64,
    ) -> Result<usize, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let (heap_cap, work_cap) = history.archive_limits_v2(parent, state).ok_or(E::Invalid("full archive selection"))?;
        let available_heap = heap_cap.min(*remaining_heap);
        let available_work = work_cap.min(*remaining_work);
        let mut heap = available_heap;
        let mut work = available_work;
        let count = history.boundaries_v2().len();
        if ibd.is_some_and(|p| p.len() != count) {
            return Err(E::Invalid("IBD full debit checkpoint count"));
        }
        type Original = (NativeAcceptedCaseCarriageV2, NativeStateDeltaV1);
        let bytes = count
            .checked_mul(size_of::<Original>())
            .and_then(|b| b.checked_add(size_of::<Vec<Original>>()))
            .and_then(|b| u64::try_from(b).ok())
            .ok_or(E::Invalid("full archive index extent"))?;
        heap = heap.checked_sub(bytes).ok_or(E::Unavailable("full archive index heap"))?;
        let lease =
            reserve_native_pending_requests_v1(bytes).map_err(E::Resource)?.ok_or(E::Unavailable("full archive index lease"))?;
        let mut records = Vec::new();
        records.try_reserve_exact(count).map_err(|_| E::Unavailable("full archive index allocation"))?;
        if records.capacity() > count {
            return Err(E::Unavailable("full archive index allocation exceeds quote"));
        }
        lease.materialized_v1();
        for (i, (boundary, debit_end)) in history.debit_boundaries_v2().enumerate() {
            if heap == 0 || work == 0 {
                return Err(E::Unavailable("no remaining full archive budget"));
            }
            let mut original = None;
            let accepted = self.load_positive_accepted_carriage_v2(
                parent,
                state,
                NativeArchiveBoundaryV2::Full(
                    boundary,
                    &mut original,
                    ibd.map(|p| (p[i], debit_end)),
                    terminal_debit_passes_v2(i, count)?,
                ),
                heap,
                work,
            )?;
            charge_archive_work_v2(&mut work, accepted.work)?;
            charge_archive_work_v2(remaining_work, accepted.work)?;
            heap = heap.checked_sub(accepted.heap).ok_or(E::Unavailable("retained full archive heap"))?;
            records.push((accepted.carriage, original.ok_or(E::Unavailable("full debit delta owner"))?));
        }
        // Failed reconciliation drops all staged leases. The already
        // performed archive work is still charged.
        let left = remaining_heap.checked_sub(available_heap - heap).ok_or(E::Unavailable("full archive lease accounting"))?;
        let params = self.palw_state_params_v2.as_ref().ok_or(E::Unavailable("native state parameters"))?;
        let rules_at = |daa| kaspa_consensus_core::palw_state_v2::PalwOrderedReplayRulesV1 {
            unavailable_abstains: self.palw_unavailable_abstains_at(daa),
            capability_bound: self.palw_capability_bound_at(daa),
            uncertified_weightless: self.palw_uncertified_weightless_at(daa),
            da_court: self.palw_da_court_at(daa),
        };
        let pending = history
            .install_native_originals_v2(parent, state, records, lease, params, rules_at, heap)
            .map_err(|e| debit_fault_v2(e, "full debit differs from the selected closure or rollback"))?;
        *remaining_heap = left;
        Ok(pending)
    }

    fn load_positive_accepted_carriage_v2(
        &self,
        current_selected_parent: BlockHash,
        current_state: &PalwChainStateV2,
        boundary: NativeArchiveBoundaryV2<'_>,
        maximum_heap: u64,
        maximum_work: u64,
    ) -> Result<NativeArchiveCarriageV2, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        if [maximum_heap, maximum_work].into_iter().any(|n| n == 0 || n == u64::MAX) {
            return Err(E::Invalid("original archive limits are not finite"));
        }
        let (origin, expected_parent, pre_event_root, before_delta_end, expected_fee) = boundary.fields();
        let accepting = BlockHash::from_bytes(origin.accepting_block.0);
        let carrier_block = BlockHash::from_bytes(origin.carrier_block.0);
        if !self
            .gc2_is_chain_ancestor_checked_v1(accepting, current_selected_parent)
            .map_err(|_| E::Unavailable("accepted lineage reachability"))?
        {
            return Err(E::Invalid("original accepting block is not on current selected chain"));
        }
        let actual_header = self.headers_store.get_header(accepting).map_err(|_| E::Unavailable("original accepting header"))?;
        let selected_parent =
            self.gc2_security_parent_checked_v1(accepting).map_err(|_| E::Unavailable("original selected parent"))?;
        if actual_header.daa_score != origin.accepted_daa
            || actual_header.blue_score != origin.accepted_blue_score
            || selected_parent.as_bytes() != expected_parent
            || match &boundary {
                NativeArchiveBoundaryV2::Admission(_, frame, receipt, original, _) => {
                    receipt.purpose != AssignmentMetadataPurposeV2::Admission
                        || frame.header.origin != origin
                        || !frame.header.is_receipt_of(original.origin())
                }
                _ => origin.event_ordinal != 0,
            }
        {
            return Err(E::Invalid("original header/parent/clock differs"));
        }
        let mut remaining_work = maximum_work;
        let (accepted_carrier, accepted, acceptance_bytes) = self
            .acceptance_data_store
            .accepted_origin_at_bounded_v2(accepting, origin.accepted_tx_ordinal, remaining_work / 2)
            .map_err(|error| archive_store_fault_v2(error, "bounded original acceptance data"))?
            .ok_or(E::Invalid("accepted ordinal outside original acceptance"))?;
        if accepted_carrier != carrier_block
            || accepted.index_within_block == 0
            || accepted.transaction_id.as_bytes() != origin.carrier_transaction.0
        {
            return Err(E::Invalid("actual accepted ordinal/carrier differs"));
        }
        // The bounded ordinal lookup and the pinned input view each
        // validate the complete encoding. Per-input scans are charged below.
        charge_archive_work_v2(&mut remaining_work, acceptance_bytes * 2)?;
        let carrier =
            self.read_archive_transaction_v2(carrier_block, accepted.index_within_block, maximum_heap, &mut remaining_work)?;
        let maximum_heap = maximum_heap.checked_sub(carrier.heap).ok_or(E::Unavailable("archived carrier exhausted replay heap"))?;
        let tx = &carrier.transaction;
        if tx.is_coinbase() || !tx.id_is_current() || tx.id().as_bytes() != origin.carrier_transaction.0 {
            return Err(E::Invalid("original actual transaction identity"));
        }
        // Bound both scans for same-prefix creators, plus the duplicate-input
        // check, before calling the shared populated-input reconstruction.
        charge_archive_work_v2(
            &mut remaining_work,
            original_carriage_work_v2(acceptance_bytes, tx.inputs.len() as u64, tx.outputs.len() as u64)?,
        )?;
        let scans = utxo_diff_scans_v2(tx.inputs.len() as u64)?;
        let (entries, lease, retained_heap) = self
            .utxo_diffs_store
            .with_utxo_archive_v2(accepting, remaining_work / scans, |diff, diff_bytes| {
                charge_archive_work_v2(&mut remaining_work, diff_bytes * scans)?;
                self.acceptance_data_store
                    .with_accepted_archive_v2(accepting, acceptance_bytes, |acceptance| {
                        self.restore_original_archive_inputs_v2(
                            (&acceptance, &diff),
                            (origin, accepted.index_within_block),
                            tx,
                            maximum_heap,
                            (size_of::<NativeAcceptedCaseCarriageV2>() + size_of::<[usize; 2]>()) as u64,
                            &mut remaining_work,
                            None,
                        )
                    })
                    .map_err(|error| archive_store_fault_v2(error, "bounded original acceptance archive"))?
            })
            .map_err(|error| archive_store_fault_v2(error, "bounded original UTXO archive"))??;
        if !boundary.check_populated_data(tx, &entries, expected_fee) {
            return Err(E::Invalid("actual original populated input/fee identity"));
        }
        let populated = PopulatedTransaction::new(tx, entries);
        let params = self.palw_state_params_v2.as_ref().ok_or(E::Unavailable("native state parameters"))?;
        let replay_heap =
            maximum_heap.checked_sub(retained_heap).ok_or(E::Unavailable("retained original inputs exhaust the archive heap cap"))?;
        let forward = match &boundary {
            NativeArchiveBoundaryV2::Full(b, _, Some((ibd, end)), _) => Some((ibd.prefix(*b)?, *ibd, *end)),
            _ => None,
        };
        let mut restored = None;
        let (parent, parent_heap, delta, delta_heap, delta_bytes) = if let Some((ibd, ..)) = forward {
            let (delta, heap, bytes) = self.read_archive_delta_v2(accepting, replay_heap, &mut remaining_work)?;
            (ibd.parent, 0, delta, heap, bytes)
        } else {
            let owner = self.restore_native_archive_parent_v2(
                (current_selected_parent, current_state),
                selected_parent,
                params,
                replay_heap,
                &mut remaining_work,
            )?;
            let parent = restored.insert(owner.state);
            (&*parent, owner.heap, owner.delta, owner.delta_heap, owner.delta_bytes)
        };
        if actual_header.palw_state_root != self.palw_committed_root_v1(parent) {
            return Err(E::Invalid("original accepting header commits a different parent state"));
        }
        let actual_fee = self
            .transaction_validator
            .validate_with_native_registry(
                &populated,
                origin.accepted_daa,
                TxValidationFlags::Full,
                None,
                None,
                self.native_registry(origin.accepted_daa, Some(parent)).map_err(E::Resource)?,
            )
            .map_err(|_| E::Invalid("original ordinary transaction Full validation"))?;
        if actual_fee != expected_fee {
            return Err(E::Invalid("original actual Full fee differs"));
        }
        let replay_heap =
            replay_heap.checked_sub(parent_heap).ok_or(E::Unavailable("restored parent exhausts the archive heap cap"))?;
        let replay_heap = forward_archive_heap_v2(&mut remaining_work, replay_heap, delta_heap, delta_bytes)?;
        if delta.point.block != accepting
            || delta.point.daa_score != origin.accepted_daa
            || delta.point.blue_score != origin.accepted_blue_score
        {
            return Err(E::Invalid("actual native delta clock differs"));
        }
        let end = usize::try_from(before_delta_end).map_err(|_| E::Invalid("prefix position address space"))?;
        let root = Hash64::from_bytes(pre_event_root);
        let prefix_heap = native_delta_replay_requests_v1(parent, &delta).map_err(E::Resource)?;
        let prefix = if let Some((ibd, original, debit_end)) = forward {
            if prefix_heap > replay_heap {
                return Err(E::Unavailable("IBD full debit prefix heap cap"));
            }
            // Reserve a pass over the retained carrier, inputs and delta
            // before comparing. No second decoded image or DB read.
            let work = carrier
                .heap
                .checked_add(retained_heap)
                .and_then(|n| n.checked_add(delta_bytes))
                .ok_or(E::Invalid("IBD signed debit comparison overflow"))?;
            charge_archive_work_v2(&mut remaining_work, work)?;
            original.check_debit(end..debit_end, &delta, &populated, actual_fee, selected_parent)?;
            ibd.checked(selected_parent, root, end, &delta.entries)?
        } else {
            let applied = delta.entries.get(..end).ok_or(E::Invalid("archive prefix exceeds delta"))?;
            reserve_archive_replay_v2(self.transaction_validator.source_auth_meter(actual_header.daa_score), applied)?;
            Arc::new(parent.try_delta_prefix_v2(&delta, end, root, params, replay_heap).map_err(|e| match e {
                kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Resource(r) => E::Resource(r),
                _ => E::Invalid("original executed native prefix mismatch"),
            })?)
        };
        // The prefix ends *before* this native event. Reopen the actual
        // checkpoint in the same retained delta before dropping that owner.
        // Charge the original byte bound for interval, group and output
        // scans. Receipt-bearing events also read the selected postimages.
        let mut charge_debit = |passes| {
            let work = delta_bytes.checked_mul(passes).ok_or(E::Invalid("native debit scan overflow"))?;
            charge_archive_work_v2(&mut remaining_work, work)
        };
        let mut poster_after = None;
        match &boundary {
            NativeArchiveBoundaryV2::Assignment(b, frame, _, material, _)
                if frame.header.kind == AssignmentJournalEventKindV2::Open =>
            {
                charge_debit(4)?;
                b.check_archived_open_v2((&prefix, current_state), &delta, *frame, tx, material, params.min_collateral_sompi())
                    .map_err(|e| debit_fault_v2(e, "retained Open differs from original nonce, roles or A funding"))?;
            }
            NativeArchiveBoundaryV2::Assignment(b, frame, _, _, _)
                if matches!(frame.header.kind, AssignmentJournalEventKindV2::Cancel | AssignmentJournalEventKindV2::Expire) =>
            {
                charge_debit(4)?;
                b.check_archived_assignment_close_v2((&prefix, current_state), &delta, *frame)
                    .map_err(|e| debit_fault_v2(e, "retained close differs from original unused Assignment"))?;
            }
            NativeArchiveBoundaryV2::Assignment(b, frame, _, _, relay_open)
                if frame.header.kind == AssignmentJournalEventKindV2::JoinProver =>
            {
                charge_debit(4)?;
                b.check_archived_join_v2(
                    (&prefix, current_state),
                    &delta,
                    (*frame, *relay_open),
                    tx,
                    &populated.entries,
                    params.min_collateral_sompi(),
                )
                .map_err(|e| debit_fault_v2(e, "retained Join differs from original Full carrier"))?;
            }
            NativeArchiveBoundaryV2::Assignment(b, frame, result_prefix, _, relay_open)
                if frame.header.kind == AssignmentJournalEventKindV2::Settlement =>
            {
                charge_debit(4)?;
                poster_after = b
                    .archived_assignment_projection_v2(
                        (&prefix, current_state),
                        &delta,
                        (*frame, *relay_open),
                        tx,
                        &populated.entries,
                        *result_prefix,
                    )
                    .map_err(|e| debit_fault_v2(e, "retained A or J debit differs from original Full carrier"))?;
            }
            NativeArchiveBoundaryV2::Case(b, record)
                if record.header().kind == misaka_palw_positive_contract::journal::CaseJournalEventKind::NativeTransaction
                    && record.header().sequence > 1 =>
            {
                charge_debit(4)?;
                b.check_archived_case_debit_v2((&prefix, current_state), &delta, *record, tx, &populated.entries)
                    .map_err(|e| debit_fault_v2(e, "retained Case debit differs from original Full carrier"))?;
            }
            NativeArchiveBoundaryV2::Admission(b, frame, receipt, original, material) => {
                charge_debit(4)?;
                if !original.matches_signed_carrier_v2(tx, &populated.entries, actual_fee, selected_parent) {
                    return Err(E::Invalid("admission differs from the original signed transaction or inputs"));
                }
                b.check_archived_admission_v2(&prefix, frame, receipt, &delta, material, original)
                    .map_err(|e| debit_fault_v2(e, "admission differs from actual writer prefix or delta"))?;
            }
            NativeArchiveBoundaryV2::Full(_, _, _, passes) => charge_debit(*passes)?,
            _ => {}
        }
        // Assignment/Case callers only need the executed prefix. TFO3 also
        // needs the immutable parent to rederive its native planning inputs.
        // Its retained heap must include BOTH owners, even if no event before
        // this original changed their contents.
        let keep_delta = matches!(&boundary, NativeArchiveBoundaryV2::Full(..));
        let original_parent = if matches!(&boundary, NativeArchiveBoundaryV2::Tfp1Original(_)) { restored } else { None };
        let original_point = original_parent.as_ref().map(|_| delta.point);
        let heap = carrier
            .heap
            .checked_add(retained_heap)
            .and_then(|n| n.checked_add(prefix_heap))
            .and_then(|n| n.checked_add(if original_parent.is_some() { parent_heap } else { 0 }))
            .and_then(|n| n.checked_add(if keep_delta { delta_heap } else { 0 }))
            .ok_or(E::Invalid("retained carriage heap overflow"))?;
        let entries = populated.entries;
        let carriage = NativeAcceptedCaseCarriageV2::from_native_history_v2(
            carrier.transaction,
            carrier.lease,
            entries,
            actual_fee,
            origin,
            selected_parent,
            lease,
        )
        .map_err(|_| E::Invalid("actual native carriage shape"))?;
        let carriage = carriage.with_native_prefix_state_v2(prefix, root).map_err(|error| match error {
            NativeAssignedCaseBackingErrorV2::NativeResource(r) => E::Resource(r),
            _ => E::Invalid("actual prefix owner mismatch"),
        })?;
        if let NativeArchiveBoundaryV2::Full(_, slot, ..) = boundary {
            if slot.is_some() {
                return Err(E::Invalid("original full debit already occupied"));
            }
            *slot = Some(delta);
        }
        Ok(NativeArchiveCarriageV2 { carriage, poster_after, original_parent, original_point, work: maximum_work - remaining_work, heap })
    }

    /// Start with the exact selected-parent view already held by the caller.
    /// Walk only its ancestors, charging and releasing one delta at a time.
    /// No tip or pruning snapshot from a different generation is consulted.
    fn restore_native_archive_parent_v2(
        &self,
        (mut cursor, current_state): (BlockHash, &PalwChainStateV2),
        original_parent: BlockHash,
        params: &kaspa_consensus_core::palw_state_v2::PalwStateParamsV2,
        maximum_heap: u64,
        remaining_work: &mut u64,
    ) -> Result<NativeArchiveParentV2, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let mut restored: Option<NativeChainStateV1> = None;
        let mut retained_heap = 0;
        while cursor != original_parent {
            charge_archive_work_v2(remaining_work, 1)?;
            let heap = maximum_heap.checked_sub(retained_heap).ok_or(E::Unavailable("archive parent walk heap cap"))?;
            let (delta, delta_heap, delta_bytes) = self.read_archive_delta_v2(cursor, heap, remaining_work)?;
            let heap = heap.checked_sub(delta_heap).ok_or(E::Unavailable("original delta exhausts parent walk heap"))?;
            let state = restored.as_deref().unwrap_or(current_state);
            if delta.point.block != cursor || state.last_point() != Some(&delta.point) {
                return Err(E::Invalid("archive parent walk state and delta differ"));
            }
            let previous = self.gc2_security_parent_checked_v1(cursor).map_err(|_| E::Unavailable("archive parent walk link"))?;
            if previous == cursor {
                return Err(E::Invalid("archive parent walk did not advance"));
            }
            charge_archive_work_v2(remaining_work, 1)?;
            let daa = self.headers_store.get_daa_score(cursor).map_err(|_| E::Unavailable("archive parent walk header"))?;
            if daa != delta.point.daa_score {
                return Err(E::Invalid("archive parent walk clock differs"));
            }
            reserve_archive_replay_v2(self.transaction_validator.source_auth_meter(daa), &delta.entries)?;
            let (next, requests) =
                NativeChainStateV1::try_revert_archive_delta_v2(state, &delta, params, heap).map_err(|why| match why {
                    NativeDecodeErrorV1::Resource(why) => E::Resource(why),
                    NativeDecodeErrorV1::Decode(_) => E::Invalid("archive parent walk could not revert the actual delta"),
                })?;
            if next.last_point().is_some_and(|point| point.block != previous) {
                return Err(E::Invalid("archive undo does not reach the selected parent"));
            }
            if previous == original_parent {
                return Ok(NativeArchiveParentV2 { state: next, heap: requests, delta, delta_heap, delta_bytes });
            }
            restored = Some(next);
            retained_heap = requests;
            cursor = previous;
        }
        // The event's accepting block is itself on the current selected chain,
        // so the selected parent of that event takes at least one reversal.
        Err(E::Invalid("archive parent walk did not cross the accepting block"))
    }

    fn read_archive_delta_v2(
        &self,
        block: BlockHash,
        heap: u64,
        remaining_work: &mut u64,
    ) -> Result<(NativeStateDeltaV1, u64, u64), NativeAssignmentArchiveErrorV2> {
        let (delta, bytes, retained_heap) = self
            .palw_state_v2_store
            .read()
            .delta_of_retained_bounded_v2(block, *remaining_work / ARCHIVE_WORK_PER_DELTA_BYTE_V2, heap)
            .map_err(|error| archive_store_fault_v2(error, "bounded original native delta"))?;
        charge_archive_work_v2(remaining_work, bytes * ARCHIVE_WORK_PER_DELTA_BYTE_V2)?;
        Ok((delta, retained_heap, bytes))
    }

    /// Verify the historical outer op14 carrier with its real native inputs.
    /// This replays ordinary Full validation, separate from the two package
    /// signatures and from the custody/budget decision.
    pub(in crate::pipeline::virtual_processor) fn replay_original_relay_carrier_v2(
        &self,
        mut replay: RelayCarrierReplayV2<'_>,
    ) -> Result<(), NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;

        let accepting = BlockHash::from_bytes(replay.origin.accepting_block.0);
        let carrier = BlockHash::from_bytes(replay.origin.carrier_block.0);
        replay.charge(1, 0)?;
        let carrier = self.read_archive_transaction_v2(carrier, replay.index, replay.maximum_heap, &mut replay.remaining_work)?;
        let input_heap =
            replay.maximum_heap.checked_sub(carrier.heap).ok_or(E::Unavailable("archived relay carrier exhausted replay heap"))?;
        let tx = &carrier.transaction;
        if tx.is_coinbase()
            || !tx.id_is_current()
            || tx.id().as_bytes() != replay.origin.carrier_transaction.0
            || tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
            || !(replay.matches_payload)(&tx.payload)
        {
            return Err(E::Invalid("original relay carrier differs from literal archive"));
        }

        let acceptance_bytes = replay.acceptance_bytes;
        replay.charge(1, acceptance_bytes)?;

        replay.charge(0, original_carriage_work_v2(acceptance_bytes, tx.inputs.len() as u64, tx.outputs.len() as u64)?)?;
        let scans = utxo_diff_scans_v2(tx.inputs.len() as u64)?;
        replay.charge(1, 0)?;
        let (entries, lease, retained_heap) = self
            .utxo_diffs_store
            .with_utxo_archive_v2(accepting, replay.remaining_work / scans, |diff, diff_bytes| {
                replay.charge(0, diff_bytes * scans)?;
                self.acceptance_data_store
                    .with_accepted_archive_v2(accepting, acceptance_bytes, |acceptance| {
                        self.restore_original_archive_inputs_v2(
                            (&acceptance, &diff),
                            (replay.origin, replay.index),
                            tx,
                            input_heap,
                            0,
                            &mut replay.remaining_work,
                            Some(&mut replay.remaining_reads),
                        )
                    })
                    .map_err(|error| archive_store_fault_v2(error, "bounded original relay acceptance archive"))?
            })
            .map_err(|error| archive_store_fault_v2(error, "bounded original relay UTXO archive"))??;
        let populated = PopulatedTransaction::new(tx, entries);
        let original_parent =
            if self.native_redemption_params_v33.native_pq_launch().is_some_and(|p| replay.origin.accepted_daa >= p.activation_daa) {
                let parent = replay.original_parent;
                let params = self.palw_state_params_v2.as_ref().ok_or(E::Unavailable("native state parameters"))?;
                let workspace = input_heap.checked_sub(retained_heap).ok_or(E::Unavailable("relay PQ parent heap cap"))?;
                Some(
                    self.restore_native_archive_parent_v2(
                        (replay.selected_parent, replay.state),
                        parent,
                        params,
                        workspace,
                        &mut replay.remaining_work,
                    )?
                    .state,
                )
            } else {
                None
            };
        let actual_fee = self
            .transaction_validator
            .validate_with_native_registry(
                &populated,
                replay.origin.accepted_daa,
                TxValidationFlags::Full,
                None,
                None,
                self.native_registry(replay.origin.accepted_daa, original_parent.as_deref()).map_err(E::Resource)?,
            )
            .map_err(|_| E::Invalid("original relay ordinary transaction Full validation"))?;
        if actual_fee != replay.gross_fee {
            return Err(E::Invalid("original relay Full fee differs from archived gross fee"));
        }
        drop(original_parent);
        drop(populated);
        drop(lease);
        drop(carrier);
        self.replay_original_relay_payer_v2(replay)
    }

    /// Reverse only the payer fields from the rooted selected-parent view.
    /// Each delta is released before the next one is read. The original
    /// registration pair fixes the exact position within the accepting block.
    fn replay_original_relay_payer_v2(&self, mut replay: RelayCarrierReplayV2<'_>) -> Result<(), NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let authorization = replay.authorization;
        let current_custody = replay.custody;
        let terms = &authorization.terms;
        // Use the unchanged Assignment identity to find the Case, then reverse
        // the actual funding cursor to the original registration position.
        let scratch = pending_funding_relay_payer_scratch_v2(terms);
        let delta_heap = replay.maximum_heap.checked_sub(scratch).ok_or(E::Invalid("relay payer replay heap cap"))?;
        let _lease = reserve_native_pending_requests_v1(scratch)
            .map_err(E::Resource)?
            .ok_or(E::Unavailable("relay payer replay workspace owner"))?;
        let mut companion_key = None;
        let mut continuation_assignment = None;
        let (contract_key, poster_nonce) = match terms.target {
            RelayTargetV2::InitialAssignment { poster_nonce, .. } => {
                (NativeRowKey::AssignmentNonce(terms.payer_bond), Some(poster_nonce))
            }
            RelayTargetV2::InitialCase { .. } | RelayTargetV2::InitialProver { .. } => {
                (NativeRowKey::Assignment(terms.assignment), None)
            }
            RelayTargetV2::Continuation { .. } => {
                use misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2;
                let assignment_key = NativeRowKey::Assignment(terms.assignment);
                let encoded = (KERNEL_AUX_TABLE, assignment_key.encode());
                let route = replay.state.kernel_route_state_v1().ok_or(E::Unavailable("rooted relay kernel route"))?;
                let bytes = route.aux.get(&encoded).ok_or(E::Unavailable("continuation original Assignment"))?;
                replay.charge(1, 8 * bytes.len() as u64)?;
                let NativeRowBody::Assignment(assignment) =
                    NativeRowValue::decode(&encoded.1, bytes).map_err(|_| E::Invalid("continuation Assignment codec"))?.body
                else {
                    return Err(E::Invalid("continuation Assignment kind"));
                };
                let key = if terms.funding_purpose
                    == misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::PosterA
                {
                    NativeRowKey::AssignmentFunding(terms.assignment)
                } else if terms.funding_purpose
                    == misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::ProverJoin
                {
                    companion_key = Some(NativeRowKey::AssignmentRole {
                        assignment: terms.assignment,
                        role: misaka_palw_positive_contract::assignment::AssignmentRoleV2::Prover,
                        bond: terms.payer_bond,
                    });
                    NativeRowKey::AssignmentProverFunding { assignment: terms.assignment, prover: terms.payer_bond }
                } else {
                    let AssignmentStatusV2::Consumed { case, .. } = assignment.status else {
                        return Err(E::Invalid("continuation Assignment was not consumed"));
                    };
                    companion_key = Some(NativeRowKey::Case(case));
                    NativeRowKey::Funding(case)
                };
                if replay.case_contract_material.map(AssignmentRelayOpenV2::material) != Some(assignment.admission_material) {
                    return Err(E::Invalid("continuation differs from its original Assignment material"));
                }
                continuation_assignment = Some(assignment);
                (key, None)
            }
        };
        let funding = terms.funding_outpoint;
        let purpose = terms.funding_purpose;
        let auth_key = NativeRowKey::FundingRelayAuthorization { funding, purpose }.encode();
        let custody_key = NativeRowKey::FundingRelayCustody { funding, purpose }.encode();
        let contract_key = (KERNEL_AUX_TABLE, contract_key.encode());
        let payer =
            PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_bytes(terms.payer_bond.transaction.0), terms.payer_bond.index));
        let floor = self.palw_state_params_v2.as_ref().ok_or(E::Unavailable("original relay bond floor"))?.min_collateral_sompi();
        let project = |bond: Option<&PalwBondStateV2>| {
            bond.map(|bond| {
                (bond.collateral, palw_bond_may_take_work_v2(bond, floor), bond.pubkey.as_slice() == authorization.payer_key)
            })
        };
        let read_nonce = |bytes: Option<&[u8]>| {
            bytes
                .map(|bytes| {
                    let malformed = E::Invalid("malformed original relay nonce");
                    let literal = bytes.strip_prefix(&[2, 0, 1, 0, 11]).ok_or(malformed)?;
                    let row: AssignmentNonceRow =
                        borsh::from_slice(literal).map_err(|_| E::Invalid("malformed original relay nonce"))?;
                    if row.poster != terms.payer_bond || (row.nonce.exhausted && row.nonce.next != u64::MAX) {
                        return Err(E::Invalid("original relay nonce key or range differs"));
                    }
                    Ok(row.nonce)
                })
                .transpose()
        };
        replay.charge(2, (size_of::<PalwBondKeyV2>() + authorization.payer_key.len() + contract_key.1.len()) as u64)?;
        let mut bond = continuation_assignment.is_none().then(|| project(replay.state.bond(&payer))).flatten();
        let route = replay.state.kernel_route_state_v1().ok_or(E::Unavailable("rooted relay kernel route"))?;
        let raw = route.aux.get(&contract_key).map(Vec::as_slice);
        replay.charge(0, raw.map_or(0, |bytes| bytes.len() as u64))?;
        let (mut nonce, mut case_row) =
            if poster_nonce.is_some() { (read_nonce(raw)?, None) } else { (None, Some(RelayCaseHistoryRowV2::new(raw)?)) };
        // contract_key already tracks the actual account. Only rewind
        // distinct keys here, on the same walk up to the registration.
        let mut prior_companion = None;
        let mut prior_pair = if let RelayTargetV2::Continuation { predecessor, .. } = terms.target {
            let mut load = |key: NativeRowKey| -> Result<PreviousRelayV2, E> {
                let key = (KERNEL_AUX_TABLE, key.encode());
                let bytes = route.aux.get(&key).map(Vec::as_slice);
                replay.charge(1, bytes.map_or(0, |v| v.len() as u64))?;
                Ok(PreviousRelayV2 { key: key.1, image: RelayCaseHistoryRowV2::new(bytes)? })
            };
            prior_companion = companion_key.map(&mut load).transpose()?;
            Some([
                load(NativeRowKey::FundingRelayAuthorization { funding: predecessor, purpose })?,
                load(NativeRowKey::FundingRelayCustody { funding: predecessor, purpose })?,
            ])
        } else {
            None
        };
        let accepting = BlockHash::from_bytes(replay.origin.accepting_block.0);
        let mut cursor = replay.selected_parent;
        let mut expected = replay.state.last_point().copied().ok_or(E::Unavailable("relay payer selected point"))?;
        // Account for the wire preflights, decode and projected entry walk.
        loop {
            replay.charge(1, 0)?;
            let (delta, bytes, _) = self
                .palw_state_v2_store
                .read()
                .delta_of_retained_bounded_v2(cursor, replay.remaining_work / ARCHIVE_WORK_PER_DELTA_BYTE_V2, delta_heap)
                .map_err(|error| archive_store_fault_v2(error, "bounded original relay payer delta"))?;
            replay.charge(0, bytes * ARCHIVE_WORK_PER_DELTA_BYTE_V2)?;
            if delta.point.block != cursor || delta.point != expected {
                return Err(E::Invalid("relay payer history delta point differs"));
            }
            if cursor == accepting
                && (delta.point.daa_score != replay.origin.accepted_daa || delta.point.blue_score != replay.origin.accepted_blue_score)
            {
                return Err(E::Invalid("original relay payer delta clock differs"));
            }
            let mut edge = None;
            let mut registered = false;
            for (index, entry) in delta.entries.iter().enumerate().rev() {
                if let PalwDeltaEntryV2::LastPoint { old, new } = entry {
                    if edge.replace((*old, *new)).is_some() {
                        return Err(E::Invalid("multiple relay history point changes"));
                    }
                    continue;
                }
                // Earlier rows precede registration. Only the block edge
                // still matters for this bounded, single-pass rewind.
                if registered {
                    continue;
                }
                if let Some(case) = &mut prior_companion
                    && let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old, new } = entry
                    && case.rewind(key, old.as_deref(), new.as_deref())?
                {
                    continue;
                }
                if let Some([auth, custody]) = &mut prior_pair
                    && let PalwDeltaEntryV2::KernelRouteRow { table: KERNEL_AUX_TABLE, key, old, new } = entry
                    && (auth.rewind(key, old.as_deref(), new.as_deref())? || custody.rewind(key, old.as_deref(), new.as_deref())?)
                {
                    continue;
                }
                match entry {
                    PalwDeltaEntryV2::Bond { key, old, new } if *key == payer && continuation_assignment.is_none() => {
                        if bond != project(new.as_ref()) {
                            return Err(E::Invalid("relay payer bond history differs"));
                        }
                        bond = project(old.as_ref());
                    }
                    PalwDeltaEntryV2::KernelRouteRow { table, key, old, new }
                        if *table == contract_key.0 && *key == contract_key.1 =>
                    {
                        if let Some(row) = &mut case_row {
                            if row.raw() != new.as_deref() {
                                return Err(E::Invalid("Case relay Assignment history differs"));
                            }
                            row.replace(old.as_deref())?;
                        } else {
                            if nonce != read_nonce(new.as_deref())? {
                                return Err(E::Invalid("relay payer nonce history differs"));
                            }
                            nonce = read_nonce(old.as_deref())?;
                        }
                    }
                    PalwDeltaEntryV2::KernelRouteRow { table, key, old: None, new: Some(bytes) }
                        if cursor == accepting && *table == KERNEL_AUX_TABLE && *key == auth_key =>
                    {
                        let Some(PalwDeltaEntryV2::KernelRouteRow { table, key, old: None, new: Some(custody_bytes) }) =
                            delta.entries.get(index + 1)
                        else {
                            return Err(E::Invalid("original relay registration lacks adjacent custody"));
                        };
                        if *table != KERNEL_AUX_TABLE
                            || *key != custody_key
                            || !pending_funding_relay_row_images_match_v2(authorization, current_custody, bytes, custody_bytes)
                            || (continuation_assignment.is_none() && !matches!(bond, Some((_, true, true))))
                        {
                            return Err(E::Invalid("original relay row images or payer bond differ"));
                        }
                        if let Some(poster_nonce) = poster_nonce {
                            nonce
                                .unwrap_or_default()
                                .after_accepting(poster_nonce)
                                .map_err(|_| E::Invalid("original relay payer nonce was ineligible"))?;
                        } else if let Some(assignment) = &continuation_assignment {
                            let bytes = case_row
                                .as_ref()
                                .and_then(RelayCaseHistoryRowV2::raw)
                                .ok_or(E::Invalid("funding missing at successor registration"))?;
                            replay.charge(0, 8 * bytes.len() as u64)?;
                            let open = replay.case_contract_material.ok_or(E::Unavailable("original successor Open"))?;
                            let (auth, custody) = read_previous_relay_v2(prior_pair.as_ref(), &mut replay)?;
                            if terms.funding_purpose
                                == misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::PosterA
                            {
                                let NativeRowBody::AssignmentFunding(account) = NativeRowValue::decode(&contract_key.1, bytes)
                                    .map_err(|_| E::Invalid("successor funding codec"))?
                                    .body
                                else {
                                    return Err(E::Invalid("successor funding kind"));
                                };
                                if account.payer_key != authorization.payer_key {
                                    return Err(E::Invalid("successor payer differs from historical funding key"));
                                }
                                kaspa_consensus_core::palw_positive_assignment_funds_v2::check_assignment_relay_continuation_account_v2(
                                    terms,
                                    assignment,
                                    &account,
                                    replay.origin,
                                )
                                .map_err(|_| E::Invalid("successor differs from historical Assignment cursor"))?;
                                open.check_poster_predecessor_v2(
                                    assignment,
                                    &account,
                                    terms,
                                    authorization.policy.rollback_margin_daa,
                                    &auth,
                                    &custody,
                                )
                                .map_err(|_| E::Invalid("successor differs from its bound poster reservation"))?;
                            } else if purpose
                                == misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::ProverJoin
                            {
                                let NativeRowBody::AssignmentProverFunding(account) = NativeRowValue::decode(&contract_key.1, bytes)
                                    .map_err(|_| E::Invalid("successor personal funding codec"))?
                                    .body
                                else {
                                    return Err(E::Invalid("successor personal funding kind"));
                                };
                                let NativeRowBody::AssignmentRole(role) = prior_companion
                                    .as_ref()
                                    .ok_or(E::Unavailable("successor personal role history"))?
                                    .read(&mut replay)?
                                else {
                                    return Err(E::Invalid("successor personal role kind"));
                                };
                                if account.payer_key != authorization.payer_key {
                                    return Err(E::Invalid("successor differs from personal funding key"));
                                }
                                open.check_join_predecessor_v2(
                                    assignment,
                                    &role,
                                    &account,
                                    terms,
                                    replay.origin,
                                    authorization.policy.rollback_margin_daa,
                                    &auth,
                                    &custody,
                                )
                                .map_err(|_| E::Invalid("successor differs from its bound personal reservation"))?;
                            } else {
                                let NativeRowBody::Funding(account) = NativeRowValue::decode(&contract_key.1, bytes)
                                    .map_err(|_| E::Invalid("successor funding codec"))?
                                    .body
                                else {
                                    return Err(E::Invalid("successor funding kind"));
                                };
                                if account.payer_key != authorization.payer_key {
                                    return Err(E::Invalid("successor payer differs from historical funding key"));
                                }
                                kaspa_consensus_core::palw_positive_assignment_funds_v2::check_case_relay_continuation_account_v2(
                                    terms,
                                    assignment,
                                    &account,
                                    replay.origin,
                                )
                                .map_err(|_| E::Invalid("successor differs from historical Case cursor"))?;
                                let NativeRowBody::Case(original_case) =
                                    prior_companion.as_ref().ok_or(E::Unavailable("successor Case history"))?.read(&mut replay)?
                                else {
                                    return Err(E::Invalid("successor Case row kind"));
                                };
                                open.check_case_predecessor_v2(assignment, &original_case, &account, &auth, &custody)
                                    .map_err(|_| E::Invalid("successor differs from its bound case reservation"))?;
                            }
                        } else {
                            let raw = case_row
                                .as_ref()
                                .and_then(RelayCaseHistoryRowV2::raw)
                                .and_then(|row| row.strip_prefix(&[2, 0, 1, 0, 10]))
                                .ok_or(E::Invalid("Case relay Assignment missing at original R event"))?;
                            // Account for the bounded row decode and validation
                            // passes over the fixed Assignment preimages.
                            replay.charge(0, 8 * raw.len() as u64)?;
                            let assignment: misaka_palw_positive_contract::assignment::rows::AssignmentRow =
                                borsh::from_slice(raw).map_err(|_| E::Invalid("Case relay Assignment codec"))?;
                            if replay.case_contract_material.map(AssignmentRelayOpenV2::material)
                                != Some(assignment.admission_material)
                            {
                                return Err(E::Invalid("Case relay original profile material differs at R event"));
                            }
                            use kaspa_consensus_core::palw_positive_assignment_funds_v2::{
                                check_case_relay_registration_assignment_v2, check_join_relay_registration_assignment_v2,
                            };
                            if matches!(terms.target, RelayTargetV2::InitialProver { .. }) {
                                check_join_relay_registration_assignment_v2(
                                    terms,
                                    &assignment,
                                    replay.origin,
                                    &authorization.payer_key,
                                )
                                .map_err(|_| E::Invalid("join relay original Assignment scope or payer"))?;
                            } else {
                                check_case_relay_registration_assignment_v2(terms, &assignment, replay.origin)
                                    .map_err(|_| E::Invalid("Case relay original Assignment scope or payer"))?;
                            }
                        }
                        registered = true;
                    }
                    _ => {}
                }
            }
            if registered {
                relay_prior_point_v2(expected, replay.original_parent, edge)?;
                return Ok(());
            }
            if cursor == accepting {
                return Err(E::Invalid("original relay registration absent from accepting delta"));
            }
            replay.charge(1, 64)?;
            cursor = self
                .gc2_security_parent_checked_v1(cursor)
                .map_err(|_| E::Unavailable("relay payer historical selected parent"))?;
            expected = relay_prior_point_v2(expected, cursor, edge)?
                .ok_or(E::Invalid("relay history ends before registration"))?;
        }
    }

    /// Resolve a signed class id to its literal registration on the selected
    /// parent. Aux141 pins the admitting block and exact carriage; the native
    /// acceptance archive supplies the carrier transaction and ordinal.
    pub(in crate::pipeline::virtual_processor) fn discover_tir_registration_archive_v2(
        &self,
        parent: BlockHash,
        state: &PalwChainStateV2,
        class: Digest,
        maximum_heap: u64,
        mut remaining_work: u64,
    ) -> Result<Option<AssignmentRegisteredDescriptorV2>, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let class_id = Hash64::from_bytes(class.0);
        let Some((row, tir)) = state.class(&class_id).zip(state.tir_class_v1(&class_id)) else { return Ok(None) };
        let Some(rooted) = palw_class_registration_origin_row_v1(state.kernel_route_state_v1(), &class_id) else {
            return Ok(None);
        };
        let Some(digest) = rooted.admission_digest else { return Ok(None) };
        if rooted.version != PALW_CLASS_REGISTRATION_ORIGIN_ROW_VERSION_V1
            || rooted.door != PalwClassRegistrationDoorV1::Tir
            || rooted.class_id != class_id
            || rooted.daa_score != row.registered_daa
            || tir.facts.class_id != class_id
        {
            return Ok(None);
        }
        let accepting = BlockHash::from_bytes(rooted.block.as_bytes());
        if !self
            .gc2_is_chain_ancestor_checked_v1(accepting, parent)
            .map_err(|_| E::Unavailable("TIR registration selected ancestry"))?
        {
            return Err(E::Invalid("rooted TIR registration outside selected ancestry"));
        }
        let header = self.headers_store.get_header(accepting).map_err(|_| E::Unavailable("TIR registration header"))?;
        if header.daa_score != rooted.daa_score {
            return Err(E::Invalid("rooted TIR registration clock"));
        }
        let artifact = Digest(row.artifact_root.as_bytes());
        let origin = self
            .acceptance_data_store
            .try_with_accepted_archive_v2(accepting, remaining_work / 2, |view| {
                charge_archive_work_v2(&mut remaining_work, view.byte_len_v2() * 2)?;
                let mut matched = None;
                let mut fault = None;
                let mut refused = false;
                view.visit_origins_v2(|ordinal, (block, entry)| {
                    if entry.index_within_block == 0 {
                        return false;
                    }
                    let candidate = (|| {
                        let archive = self
                            .block_transactions_store
                            .archive_transaction_with_limits_v2(block, entry.index_within_block, remaining_work / 2, maximum_heap)
                            .map_err(|why| archive_store_fault_v2(why, "TIR registration archived transaction"))?;
                        let Ok((archived, extent)) = archive else {
                            refused = true;
                            return Ok(None);
                        };
                        charge_archive_work_v2(&mut remaining_work, extent * 2)?;
                        let tx = &archived.transaction;
                        if tx.id() != entry.transaction_id {
                            return Err(E::Invalid("TIR registration acceptance transaction differs from archived body"));
                        }
                        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
                            return Ok(None);
                        }
                        let Some(admission) = tir_registration_admission_bytes_v2(&tx.payload, class, artifact) else {
                            return Ok(None);
                        };
                        let Some(work) = remaining_work.checked_sub(admission.len() as u64) else {
                            refused = true;
                            return Ok(None);
                        };
                        remaining_work = work;
                        if palw_class_admission_bytes_digest_v1(admission) != digest {
                            return Ok(None);
                        }
                        if tx.is_coinbase() || !tx.id_is_current() {
                            return Err(E::Invalid("TIR registration archived transaction identity"));
                        }
                        if matched.is_some() {
                            refused = true;
                            return Ok(None);
                        }
                        Ok(Some(AcceptedOrigin {
                            accepting_block: NativeHash64(accepting.as_bytes()),
                            carrier_block: NativeHash64(block.as_bytes()),
                            carrier_transaction: NativeHash64(entry.transaction_id.as_bytes()),
                            accepted_tx_ordinal: u32::try_from(ordinal)
                                .map_err(|_| E::Invalid("TIR registration ordinal overflow"))?,
                            event_ordinal: 0,
                            accepted_daa: header.daa_score,
                            accepted_blue_score: header.blue_score,
                        }))
                    })();
                    match candidate {
                        Ok(Some(origin)) => matched = Some(origin),
                        Ok(None) => (),
                        Err(error) => {
                            fault = Some(error);
                            return true;
                        }
                    }
                    refused
                })
                .map_err(|why| archive_store_fault_v2(why, "TIR registration acceptance entries"))?;
                match fault {
                    Some(why) => Err(why),
                    None => Ok(matched.filter(|_| !refused)),
                }
            })
            .map_err(|why| archive_store_fault_v2(why, "TIR registration acceptance archive"))?
            .transpose()?
            .flatten();
        Ok(origin.map(|origin| AssignmentRegisteredDescriptorV2 {
            class,
            artifact,
            program: Digest(tir.graph_ir_root.as_bytes()),
            layout: Digest(tir.layout_digest.as_bytes()),
            registered_tokenizer: Digest(tir.tokenizer_id.as_bytes()),
            registration: AcceptedMaterial { origin, digest: Digest(digest.as_bytes()) },
        }))
    }

    /// Resolve the registration reference against the original selected chain,
    /// native acceptance archive, and the rooted admission digest.
    fn check_original_tir_registration_archive_v2(
        &self,
        prefix: &PalwChainStateV2,
        descriptor: &AssignmentRegisteredDescriptorV2,
        before: AcceptedOrigin,
        maximum_heap: u64,
        remaining_work: &mut u64,
    ) -> Result<(), NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let registration = descriptor.registration;
        let origin = registration.origin;
        let class = Hash64::from_bytes(descriptor.class.0);
        let rooted = palw_class_registration_origin_row_v1(prefix.kernel_route_state_v1(), &class)
            .ok_or(E::Unavailable("original rooted TIR admission identity"))?;
        if rooted.version != PALW_CLASS_REGISTRATION_ORIGIN_ROW_VERSION_V1
            || rooted.door != PalwClassRegistrationDoorV1::Tir
            || rooted.class_id != class
            || rooted.block.as_bytes() != origin.accepting_block.0
            || rooted.daa_score != origin.accepted_daa
            || rooted.admission_digest != Some(Hash64::from_bytes(registration.digest.0))
            || origin.event_ordinal != 0
        {
            return Err(E::Invalid("original rooted TIR admission identity"));
        }
        let accepting = BlockHash::from_bytes(origin.accepting_block.0);
        if origin.accepting_block == before.accepting_block {
            if origin.accepted_tx_ordinal >= before.accepted_tx_ordinal {
                return Err(E::Invalid("registration did not precede the Open"));
            }
        } else if !self
            .gc2_is_chain_ancestor_checked_v1(accepting, BlockHash::from_bytes(before.accepting_block.0))
            .map_err(|_| E::Unavailable("original TIR registration reachability"))?
        {
            return Err(E::Invalid("registration is outside the original selected chain"));
        }
        let header = self.headers_store.get_header(accepting).map_err(|_| E::Unavailable("original TIR registration header"))?;
        if header.daa_score != origin.accepted_daa || header.blue_score != origin.accepted_blue_score {
            return Err(E::Invalid("original TIR registration clock"));
        }
        let (block, entry, bytes) = self
            .acceptance_data_store
            .accepted_origin_at_bounded_v2(accepting, origin.accepted_tx_ordinal, *remaining_work / 2)
            .map_err(|error| archive_store_fault_v2(error, "original TIR registration acceptance"))?
            .ok_or(E::Invalid("original TIR registration ordinal"))?;
        if block.as_bytes() != origin.carrier_block.0
            || entry.transaction_id.as_bytes() != origin.carrier_transaction.0
            || entry.index_within_block == 0
        {
            return Err(E::Invalid("original TIR registration acceptance identity"));
        }
        charge_archive_work_v2(remaining_work, bytes * 2)?;
        let archived = self.read_archive_transaction_v2(block, entry.index_within_block, maximum_heap, remaining_work)?;
        let tx = &archived.transaction;
        if tx.is_coinbase()
            || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || !tx.id_is_current()
            || tx.id() != entry.transaction_id
        {
            return Err(E::Invalid("original TIR registration transaction"));
        }
        let admission = tir_registration_admission_bytes_v2(&tx.payload, descriptor.class, descriptor.artifact)
            .ok_or(E::Invalid("original TIR registration carrier fields"))?;
        charge_archive_work_v2(remaining_work, admission.len() as u64)?;
        if palw_class_admission_bytes_digest_v1(admission).as_bytes() != registration.digest.0 {
            return Err(E::Invalid("original TIR registration admission bytes"));
        }
        Ok(())
    }

    fn read_archive_transaction_v2(
        &self,
        block: BlockHash,
        index: u32,
        maximum_heap: u64,
        remaining_work: &mut u64,
    ) -> Result<ArchivedTransactionV2, NativeAssignmentArchiveErrorV2> {
        // Charge both the block framing scan and the selected decode before
        // allocating the selected transaction.
        let (transaction, extent) = self
            .block_transactions_store
            .archive_transaction_v2(block, index, *remaining_work / 2, maximum_heap)
            .map_err(|error| archive_store_fault_v2(error, "bounded archived transaction"))?;
        charge_archive_work_v2(remaining_work, extent * 2)?;
        Ok(transaction)
    }

    fn restore_original_archive_inputs_v2(
        &self,
        (acceptance, diff): (&AcceptanceArchiveViewV2<'_>, &UtxoArchiveViewV2<'_>),
        (origin, index): (AcceptedOrigin, u32),
        tx: &kaspa_consensus_core::tx::Transaction,
        maximum_heap: u64,
        owner_heap: u64,
        work: &mut u64,
        mut reads: Option<&mut u64>,
    ) -> Result<
        (Vec<UtxoEntry>, kaspa_consensus_core::palw_native_resource_v1::NativeDemandLeaseV1, u64),
        NativeAssignmentArchiveErrorV2,
    > {
        use NativeAssignmentArchiveErrorV2 as E;
        // The diff and accepted order remain pinned through both sides.
        // Output scratch is released before pricing the retained inputs.
        reconcile_original_outputs_v2(acceptance, diff, (origin, index), tx, maximum_heap, self, work, reads.as_deref_mut())?;
        let mut load_creator = |creator, index, heap| {
            if let Some(left) = reads.as_deref_mut() {
                *left = left.checked_sub(1).ok_or(E::Unavailable("relay creator read cap"))?;
            }
            self.read_archive_transaction_v2(creator, index, heap, work)
        };
        // First pass borrows actual originals and prices every clone before
        // constructing the populated input vector or validation scratch.
        let mut heap = owner_heap
            .checked_add(
                (tx.inputs.len() as u64)
                    .checked_mul(std::mem::size_of::<UtxoEntry>() as u64)
                    .ok_or(E::Invalid("input slots overflow"))?,
            )
            .ok_or(E::Invalid("input heap overflow"))?;
        for (position, input) in tx.inputs.iter().enumerate() {
            if tx.inputs[..position].iter().any(|prior| prior.previous_outpoint == input.previous_outpoint) {
                return Err(E::Invalid("duplicate original input"));
            }
            let bytes = Self::original_assignment_input_v2(
                (acceptance, diff), (origin, index), input.previous_outpoint, maximum_heap, &mut load_creator,
                |entry| entry.script.len() as u64, |output, _| output.script_public_key.script().len() as u64,
            )?;
            heap = heap.checked_add(bytes).ok_or(E::Invalid("input script heap overflow"))?;
        }
        // Full validator scratch is owned by its actual native implementation;
        // these retained inputs and owner remain separately reserved.
        if heap > maximum_heap {
            return Err(E::Invalid("original archive retained heap cap"));
        }
        let lease =
            reserve_native_pending_requests_v1(heap).map_err(E::Resource)?.ok_or(E::Unavailable("actual archive allocation lease"))?;
        let mut entries = Vec::new();
        entries.try_reserve_exact(tx.inputs.len()).map_err(|_| E::Unavailable("pre-admitted input allocation"))?;
        if entries.capacity() > tx.inputs.len() {
            return Err(E::Unavailable("original input slots exceed the admitted allocation"));
        }
        for input in &tx.inputs {
            let entry = Self::original_assignment_input_v2(
                (acceptance, diff), (origin, index), input.previous_outpoint, maximum_heap - heap, &mut load_creator,
                |entry| entry.to_entry_v2(),
                |output, coinbase| UtxoEntry::new(output.value, output.script_public_key.clone(), origin.accepted_daa, coinbase),
            )?;
            entries.push(entry);
        }
        lease.materialized_v1();
        Ok((entries, lease, heap))
    }

    /// Same accepting-prefix creator outputs disappear from net UTXO diffs;
    /// resolve them only from ACTUAL earlier accepted transaction bodies.
    fn original_assignment_input_v2<T>(
        (acceptance, diff): (&AcceptanceArchiveViewV2<'_>, &UtxoArchiveViewV2<'_>),
        (origin, index): (AcceptedOrigin, u32),
        outpoint: kaspa_consensus_core::tx::TransactionOutpoint,
        maximum_heap: u64,
        load_creator: &mut impl FnMut(BlockHash, u32, u64) -> Result<ArchivedTransactionV2, NativeAssignmentArchiveErrorV2>,
        removed: impl FnOnce(crate::model::stores::utxo_diffs::ArchiveUtxoEntryV2<'_>) -> T,
        visit: impl FnOnce(&kaspa_consensus_core::tx::TransactionOutput, bool) -> T,
    ) -> Result<T, NativeAssignmentArchiveErrorV2> {
        use NativeAssignmentArchiveErrorV2 as E;
        let debit = diff.spent_input_v2(outpoint).map_err(|_| E::Invalid("original spent input archive"))?;
        let prior = acceptance
            .input_creator_v2(
                origin.accepted_tx_ordinal,
                (BlockHash::from_bytes(origin.carrier_block.0), index, BlockHash::from_bytes(origin.carrier_transaction.0)),
                outpoint.transaction_id,
            )
            .map_err(|_| E::Invalid("original acceptance archive traversal"))?;
        let (block, entry) = match (debit, prior) {
            (Some(coin), None) => return Ok(removed(coin)),
            (None, Some(creator)) => creator,
            (None, None) => return Err(E::Unavailable("original populated input or same-prefix creator")),
            (Some(_), Some(_)) => return Err(E::Invalid("original input has both a removal and a same-prefix creator")),
        };
        let creator = load_creator(block, entry.index_within_block, maximum_heap)?;
        let tx = &creator.transaction;
        if !tx.id_is_current() || tx.id() != outpoint.transaction_id {
            return Err(E::Invalid("earlier accepted creator identity"));
        }
        tx.outputs
            .get(outpoint.index as usize)
            .map(|output| visit(output, tx.is_coinbase()))
            .ok_or(E::Invalid("earlier creator output index"))
    }
}

#[cfg(test)]
mod archive_fault_tests {
    use super::*;

    #[test]
    fn assignment_output_gap_requires_a_distinct_later_spender_at_the_literal_index() {
        use kaspa_consensus_core::tx::{Transaction, TransactionInput};
        let source = BlockHash::from_u64_word(90);
        let unrelated = BlockHash::from_u64_word(91);
        let spend = |index| {
            Transaction::new(
                0,
                vec![
                    TransactionInput::new(TransactionOutpoint::new(unrelated, 0), vec![], 0, 1),
                    TransactionInput::new(TransactionOutpoint::new(source, index), vec![], 0, 1),
                ],
                vec![],
                0,
                SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                vec![],
            )
        };
        let tx = spend(1);
        let mut seen = [true, false];
        assert!(original_output_spend_v2(source, &mut seen, unrelated, &tx).is_err());
        for index in [0, 2] {
            let other = spend(index);
            assert!(original_output_spend_v2(source, &mut seen, other.id(), &other).is_err());
        }
        assert_eq!(seen, [true, false]);
        original_output_spend_v2(source, &mut seen, tx.id(), &tx).unwrap();
        assert_eq!(seen, [true, true]);
        assert!(original_output_spend_v2(source, &mut seen, tx.id(), &tx).is_err());
    }

    #[test]
    fn original_settlement_replay_prices_output_slots_and_one_shared_diff_scan() {
        assert_eq!(utxo_diff_scans_v2(3).unwrap(), 8);
        assert_eq!(original_carriage_work_v2(100, 3, 35).unwrap(), 600 + 9 + 140);
        assert!(utxo_diff_scans_v2(u64::MAX / 2).is_err());
        assert!(original_carriage_work_v2(1, 1, u64::MAX).is_err());
        assert!(original_carriage_work_v2(u64::MAX / 2, 1, 1).is_err());
    }

    #[test]
    fn archive_replay_charges_new_roles_and_registrations_only_in_the_applied_interval() {
        use kaspa_consensus_core::pq_accounts::auth_limits::{BLOCK_MAX, Block, Scheme};
        use misaka_palw_positive_contract::{
            assignment::{AssignmentRoleV2, funding_relay::RelayFundingPurposeV2},
            rows::NativeOutpoint,
        };
        let insert = |key: NativeRowKey, old| PalwDeltaEntryV2::KernelRouteRow {
            table: KERNEL_AUX_TABLE,
            key: key.encode(),
            old,
            new: Some(vec![2]),
        };
        let point = |index| NativeOutpoint { transaction: NativeHash64([5; 64]), index };
        let relay = |index| NativeRowKey::FundingRelayCustody { funding: point(index), purpose: RelayFundingPurposeV2::ProverJoin };
        let role = |index| NativeRowKey::AssignmentRole {
            assignment: AssignmentId(Digest([6; 64])),
            role: AssignmentRoleV2::Prover,
            bond: point(index),
        };
        let n = (BLOCK_MAX.auth_bytes / Scheme::MlDsa87.cost().auth_bytes) as u32;
        let mut entries: Vec<_> = (0..(n - 1) / 2).map(|i| insert(relay(i), None)).collect();
        entries.push(insert(relay(0), Some(vec![1])));
        for i in 2 * ((n - 1) / 2)..=n {
            entries.push(insert(role(i), None));
        }
        reserve_archive_replay_v2(Some(Block::default()), &entries[..entries.len() - 1]).unwrap();
        assert!(matches!(
            reserve_archive_replay_v2(Some(Block::default()), &entries),
            Err(NativeAssignmentArchiveErrorV2::Unavailable(_))
        ));
        reserve_archive_replay_v2(None, &entries).unwrap();
    }

    #[test]
    fn relay_payer_rewind_requires_the_exact_edge_even_at_the_registration_boundary() {
        let point = |i| PalwBlockContextV2 { block: BlockHash::from_u64_word(i), daa_score: 9, blue_score: 12, subsidy: 0 };
        let check = |edge| relay_prior_point_v2(point(3), point(1).block, edge);
        assert_eq!(check(Some((Some(point(1)), Some(point(3))))).unwrap(), Some(point(1)));
        assert_eq!(check(Some((None, Some(point(3))))).unwrap(), None);
        assert!(check(None).is_err());
        assert!(check(Some((Some(point(2)), Some(point(3))))).is_err());
        assert!(check(Some((Some(point(1)), Some(point(4))))).is_err());
        assert!(check(Some((Some(point(1)), Some(PalwBlockContextV2 { subsidy: 1, ..point(3) })))).is_err());
    }

    #[test]
    fn fresh_assignment_and_relay_require_the_selected_anchor_even_with_equal_clocks() {
        use std::io::{Error, ErrorKind};
        let h = BlockHash::from_u64_word;
        let read = |anchor, parent, selected| {
            fresh_anchor_v2(anchor, parent, Some(42), |_| panic!("header present"), |low, high| {
                assert_eq!((low, high), (anchor, parent));
                selected
            })
        };
        assert_eq!(read(h(1), h(3), Ok(true)).unwrap(), Some(42));
        assert_eq!(read(h(2), h(3), Ok(false)).unwrap(), None);
        // A fork can keep the clock and change the parent. Even equality
        // must check the high endpoint and wait for an accepted link.
        assert_eq!(read(h(1), h(4), Ok(false)).unwrap(), None);
        assert_eq!(read(h(3), h(3), Err(Error::from(ErrorKind::WouldBlock))).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(read(h(3), h(3), Ok(true)).unwrap(), Some(42));
    }

    #[test]
    fn untrusted_anchor_absence_does_not_mask_a_missing_indexed_header_or_store_fault() {
        use std::io::{Error, ErrorKind};
        let h = BlockHash::from_u64_word;
        let read = |anchor, exists| {
            fresh_anchor_v2(anchor, h(7), None, |_| exists, |_, _| panic!("absent header"))
        };
        assert_eq!(read(h(2), Ok(false)).unwrap(), None);
        assert_eq!(read(h(2), Ok(true)).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(read(h(7), Ok(false)).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(read(h(2), Err(Error::from(ErrorKind::Interrupted))).unwrap_err().kind(), ErrorKind::Interrupted);
        assert_eq!(fresh_anchor_v2(h(2), h(7), Some(3), |_| unreachable!(), |_, _| Ok(true)).unwrap(), Some(3));
    }

    #[test]
    fn retention_walk_charges_each_read_and_never_treats_an_absent_header_as_a_negative_finding() {
        use NativeAssignmentArchiveErrorV2 as E;
        let child = BlockHash::from_u64_word(3);
        let parent = BlockHash::from_u64_word(2);
        let mut work = 3;
        let step = retention_parent_v2(&mut work, child, |b| (b == child).then_some(parent), |p| (p == parent).then_some((20, 8)));
        assert_eq!(step.unwrap(), (parent, 20, 8));
        assert_eq!(work, 1);
        assert!(matches!(retention_parent_v2(&mut work, child, |_| Some(parent), |_| unreachable!()), Err(E::Unavailable(_))));
        assert_eq!(work, 0);
        assert!(retention_parent_v2(&mut work, child, |_| unreachable!(), |_| unreachable!()).is_err());
        work = 4;
        assert!(matches!(retention_parent_v2(&mut work, child, |_| Some(parent), |_| None), Err(E::Unavailable(_))));
        assert!(matches!(retention_parent_v2(&mut work, child, |_| None, |_| unreachable!()), Err(E::Unavailable(_))));
        assert!(matches!(retention_parent_v2(&mut work, child, Some, |_| unreachable!()), Err(E::Invalid(_))));
        assert_eq!(work, 0);
    }

    #[test]
    fn terminal_replay_charges_earlier_debits_again_before_installing_later_slots() {
        let last = terminal_debit_passes_v2(1, 2).unwrap();
        let first = terminal_debit_passes_v2(0, 2).unwrap();
        assert_eq!(last, terminal_debit_passes_v2(0, 1).unwrap());
        assert_eq!(first, last + 6);
        assert!(terminal_debit_passes_v2(2, 2).is_err());
        assert!(terminal_debit_passes_v2(0, 0).is_err());
        #[cfg(target_pointer_width = "64")]
        assert!(terminal_debit_passes_v2(0, usize::MAX).is_err());
        let mut budget = 10 * (first + last) - 1;
        charge_archive_work_v2(&mut budget, 10 * first).unwrap();
        assert!(charge_archive_work_v2(&mut budget, 10 * last).is_err());
        assert_eq!(budget, 10 * last - 1);
    }

    #[test]
    fn terminal_projection_and_replay_never_refill_a_smaller_caller_budget() {
        for (request, outer, accepted) in [(8, 12, 16), (16, 8, 12), (12, 16, 8)] {
            let mut limits = TerminalLimits { reserved_bytes: 91, heap: request, work: request + 1, batch: 41 };
            bound_terminal_request_v2(&mut limits, (outer, outer + 1), (accepted, accepted + 1));
            assert_eq!((limits.heap, limits.work, limits.reserved_bytes, limits.batch), (8, 9, 91, 41));
            charge_terminal_projection_v2(&mut limits, 6, 5).unwrap();
            assert!(charge_terminal_projection_v2(&mut limits, 3, 4).is_err());
            assert!(charge_terminal_projection_v2(&mut limits, 2, 5).is_err());
            charge_terminal_projection_v2(&mut limits, 2, 4).unwrap();
            assert_eq!((limits.heap, limits.work), (0, 0));
        }
    }

    #[test]
    fn registration_reopens_collected_predecessor_rows_only_in_their_own_history() {
        use NativeAssignmentArchiveErrorV2 as E;
        let mut auth = PreviousRelayV2 { key: vec![1], image: RelayCaseHistoryRowV2::new(None).unwrap() };
        let mut custody = PreviousRelayV2 { key: vec![2], image: RelayCaseHistoryRowV2::new(None).unwrap() };
        let mut case = PreviousRelayV2 { key: vec![3], image: RelayCaseHistoryRowV2::new(None).unwrap() };
        for (key, old) in [([2], [3]), ([3], [6]), ([1], [4])] {
            let a = auth.rewind(&key, Some(&old), None).unwrap();
            let c = custody.rewind(&key, Some(&old), None).unwrap();
            let original = case.rewind(&key, Some(&old), None).unwrap();
            assert_eq!(u8::from(a) + u8::from(c) + u8::from(original), 1);
        }
        assert!(matches!(case.rewind(&[3], Some(&[7]), Some(&[3])), Err(E::Invalid(_))));
        assert_eq!(case.image.raw(), Some(&[6][..]));
        assert!(case.rewind(&[3], Some(&[7]), Some(&[6])).unwrap());
        assert_eq!(case.image.raw(), Some(&[7][..]));
        assert_eq!(auth.image.raw(), Some(&[4][..]));
        assert_eq!(custody.image.raw(), Some(&[3][..]));
        assert!(matches!(custody.rewind(&[2], None, Some(&[4])), Err(E::Invalid(_))));
        assert_eq!(custody.image.raw(), Some(&[3][..]));
        assert!(custody.rewind(&[2], Some(&[5]), Some(&[3])).unwrap());
        assert!(custody.rewind(&[2], None, Some(&[5])).unwrap());
        assert!(custody.image.raw().is_none());
        assert_eq!(auth.image.raw(), Some(&[4][..]));
    }

    #[test]
    fn reverse_owner_retains_the_forward_replay_charge_and_decoded_delta_heap() {
        let cost = 7 * ARCHIVE_WORK_PER_DELTA_BYTE_V2;
        let mut work = cost - 1;
        assert!(forward_archive_heap_v2(&mut work, 30, 21, 7).is_err());
        assert_eq!(work, cost - 1);
        let mut work = cost;
        assert_eq!(forward_archive_heap_v2(&mut work, 30, 21, 7).unwrap(), 9);
        assert_eq!(work, 0);
        let mut work = cost * 2;
        assert_eq!(forward_archive_heap_v2(&mut work, 21, 21, 7).unwrap(), 0);
        assert!(forward_archive_heap_v2(&mut work, 20, 21, 7).is_err());
        assert_eq!(work, 0);
        assert!(forward_archive_heap_v2(&mut work, 30, 21, u64::MAX).is_err());
    }

    #[test]
    fn full_ibd_prefix_is_pinned_to_its_parent_root_and_literal_executed_entries() {
        use kaspa_consensus_core::palw_state_v2::{PalwStateCarriageV2, PalwStateParamsV2};
        let parent = BlockHash::from_u64_word(3);
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, BlockHash::from_u64_word(1), 4, 1000, 100, 1000, 0).unwrap();
        let mut original = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
        original.last_point = Some(PalwBlockContextV2 { block: parent, daa_score: 3, blue_score: 3, subsidy: 0 });
        let state = original.into_state(&params, None).unwrap();
        let owner = Arc::new(NativeChainStateV1::try_from_clone_v1(&state).unwrap());
        let root = state.state_root();
        // This checks the scope and borrowed lease only. The ordinary
        // archive reader must independently validate the accepted carrier.
        let entries = [PalwDeltaEntryV2::LastPoint { old: state.last_point().copied(), new: state.last_point().copied() }];
        let ibd = NativeAssignmentIbdPrefixV2 { parent: &owner, prefix: &owner, entries: &entries };
        let restored = ibd.checked(parent, root, 1, &entries).unwrap();
        assert!(Arc::ptr_eq(&restored, &owner));
        assert!(ibd.checked(BlockHash::from_u64_word(4), root, 1, &entries).is_err());
        assert!(ibd.checked(parent, Hash64::from_u64_word(0), 1, &entries).is_err());
        assert!(ibd.checked(parent, root, 0, &entries).is_err());
        assert!(ibd.checked(parent, root, 2, &entries).is_err());
        assert!(ibd.checked(parent, root, 1, &[PalwDeltaEntryV2::LastPoint { old: None, new: None }]).is_err());
    }

    #[test]
    fn assignment_archive_reopens_a_bounded_cold_transaction_without_relaxing_either_limit() {
        use crate::model::stores::block_transactions::{BlockTransactionsStore, DbBlockTransactionsStore};
        use kaspa_consensus_core::{subnets::SUBNETWORK_ID_NATIVE, tx::Transaction};
        use kaspa_database::{
            create_temp_db,
            prelude::{CachePolicy, ConnBuilder},
        };
        let (_life, db) = create_temp_db!(ConnBuilder::default().with_files_limit(10));
        let reader = DbBlockTransactionsStore::new(db, CachePolicy::Empty);
        let block = BlockHash::from_u64_word(10);
        let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![7; 32]);
        let id = tx.id();
        reader.insert(block, vec![tx].into()).unwrap();
        let (owner, bytes) = reader.archive_transaction_v2(block, 0, 8192, 8192).unwrap();
        assert_eq!(owner.transaction.id(), id);
        let heap = owner.heap;
        drop(owner);
        assert!(reader.archive_transaction_with_limits_v2(block, 0, bytes - 1, heap).unwrap().is_err());
        assert!(reader.archive_transaction_with_limits_v2(block, 0, bytes, heap - 1).unwrap().is_err());
        let (again, extent) = reader.archive_transaction_v2(block, 0, bytes, heap).unwrap();
        assert_eq!((again.transaction.id(), extent, again.heap), (id, bytes, heap));
    }

    fn executed_ibd_debit() -> (Arc<NativeChainStateV1>, NativeAcceptedCaseCarriageV2, NativeStateDeltaV1, AssignmentControlBoundaryV2)
    {
        use kaspa_consensus_core::{
            palw_native_resource_v1::reserve_native_pending_requests_v1,
            palw_state_v2::{PalwStateCarriageV2, PalwStateDeltaV2, PalwStateParamsV2},
            subnets::SUBNETWORK_ID_NATIVE,
            tx::{ScriptPublicKey, ScriptVec, Transaction, TransactionInput, TransactionOutput},
        };
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, BlockHash::from_u64_word(1), 4, 1000, 100, 1000, 0).unwrap();
        let parent = BlockHash::from_u64_word(3);
        let mut image = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
        image.last_point = Some(PalwBlockContextV2 { block: parent, daa_score: 3, blue_score: 3, subsidy: 0 });
        let state = image.into_state(&params, None).unwrap();
        let root = state.state_root();
        let owner = Arc::new(NativeChainStateV1::try_from_clone_v1(&state).unwrap());
        let script = ScriptPublicKey::new(0, ScriptVec::from_slice(&[0x51]));
        let inputs = vec![UtxoEntry::new(100, script.clone(), 2, false)];
        let tx = Transaction::new(
            0,
            vec![TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(1), 0), vec![], 0, 0)],
            vec![TransactionOutput::new(90, script)],
            0,
            SUBNETWORK_ID_NATIVE,
            0,
            vec![],
        );
        let origin = AcceptedOrigin {
            accepting_block: NativeHash64([4; 64]),
            carrier_block: NativeHash64([5; 64]),
            carrier_transaction: NativeHash64(tx.id().as_bytes()),
            accepted_tx_ordinal: 1,
            event_ordinal: 0,
            accepted_daa: 4,
            accepted_blue_score: 4,
        };
        let boundary =
            AssignmentControlBoundaryV2::from_actual_data_v2(AssignmentId(Digest([1; 64])), origin, parent, root, 0, &inputs, 10)
                .unwrap();
        let lease = |n: usize| reserve_native_pending_requests_v1(n as u64).unwrap().unwrap();
        let carriage = NativeAcceptedCaseCarriageV2::from_native_history_v2(
            tx,
            lease(size_of::<Transaction>()),
            inputs,
            10,
            origin,
            parent,
            lease(size_of::<NativeAcceptedCaseCarriageV2>()),
        )
        .unwrap();
        let point =
            PalwBlockContextV2 { block: Hash64::from_bytes(origin.accepting_block.0), daa_score: 4, blue_score: 4, subsidy: 0 };
        let delta = NativeStateDeltaV1::try_from_clone_v1(&PalwStateDeltaV2 {
            point,
            entries: vec![PalwDeltaEntryV2::LastPoint { old: state.last_point().copied(), new: Some(point) }],
        })
        .unwrap();
        assert!(NativeAssignmentIbdOriginalV2 { parent: &owner, carriage: &carriage, delta: &delta }.prefix(boundary).is_err());
        let carriage = carriage.with_native_prefix_state_v2(owner.clone(), root).unwrap();
        (owner, carriage, delta, boundary)
    }

    #[test]
    fn full_ibd_takes_the_prefix_from_the_executed_carriage_and_accepting_delta() {
        let (owner, carriage, delta, boundary) = executed_ibd_debit();
        let origin = carriage.origin();
        let parent = carriage.selected_parent();
        let root = owner.state_root();
        let originals = NativeAssignmentIbdOriginalV2 { parent: &owner, carriage: &carriage, delta: &delta };
        let prefix = originals.prefix(boundary).unwrap();
        assert!(Arc::ptr_eq(&prefix.checked(parent, root, 0, &delta.entries).unwrap(), &owner));
        assert!(originals.prefix(AssignmentControlBoundaryV2 { fee: 9, ..boundary }).is_err());
        assert!(originals.prefix(AssignmentControlBoundaryV2 { before_delta_end: 2, ..boundary }).is_err());
        let wrong = AcceptedOrigin { accepted_tx_ordinal: 2, ..origin };
        assert!(originals.prefix(AssignmentControlBoundaryV2 { origin: wrong, ..boundary }).is_err());
    }

    #[test]
    fn full_ibd_reopens_the_signed_inputs_and_exact_debit_even_when_the_transaction_id_matches() {
        let (owner, carriage, delta, _) = executed_ibd_debit();
        let original = NativeAssignmentIbdOriginalV2 { parent: &owner, carriage: &carriage, delta: &delta };
        let parent = carriage.selected_parent();
        let tx = carriage.transaction();
        let mut populated = PopulatedTransaction::new(tx, carriage.entries().to_vec());
        let mut archived = (*delta).clone();
        let changed = PalwDeltaEntryV2::LastPoint { old: None, new: None };
        archived.entries.push(changed.clone());
        // Later unrelated writes are outside the frozen debit.
        original.check_debit(0..1, &archived, &populated, 10, parent).unwrap();
        for interval in [0..0, 0..2, 1..2] {
            assert!(original.check_debit(interval, &archived, &populated, 10, parent).is_err());
        }
        assert!(original.check_debit(0..1, &archived, &populated, 9, parent).is_err());
        assert!(original.check_debit(0..1, &archived, &populated, 10, Hash64::from_u64_word(81)).is_err());
        let mut other = tx.clone();
        other.inputs[0].signature_script.push(1);
        other.finalize();
        assert_eq!(other.id(), tx.id());
        let different = PopulatedTransaction::new(&other, carriage.entries().to_vec());
        assert!(original.check_debit(0..1, &archived, &different, 10, parent).is_err());
        populated.entries[0].amount += 1;
        assert!(original.check_debit(0..1, &archived, &populated, 10, parent).is_err());
        populated.entries[0].amount -= 1;
        archived.point.subsidy += 1;
        assert!(original.check_debit(0..1, &archived, &populated, 10, parent).is_err());
        archived.point = delta.point;
        archived.entries[0] = changed;
        assert!(original.check_debit(0..1, &archived, &populated, 10, parent).is_err());
    }

    #[test]
    fn original_archive_keeps_parent_separate_from_executed_prefix() {
        use kaspa_consensus_core::{
            palw_native_resource_v1::reserve_native_pending_requests_v1,
            palw_state_v2::{PalwBlockContextV2, PalwStateCarriageV2, PalwStateParamsV2},
            subnets::SUBNETWORK_ID_NATIVE,
            tx::Transaction,
        };
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, BlockHash::from_u64_word(1), 4, 1000, 100, 1000, 0).unwrap();
        let state_at = |number| {
            let mut carriage = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
            carriage.last_point = Some(PalwBlockContextV2 {
                block: BlockHash::from_u64_word(number),
                daa_score: number,
                blue_score: number,
                subsidy: 0,
            });
            carriage.into_state(&params, None).unwrap()
        };
        let parent = state_at(1);
        let later = state_at(2);
        let parent_root = parent.state_root();
        let later_root = later.state_root();
        assert_ne!(parent_root, later_root);
        // DATA ownership/scope fixture, not archived Full validation or a
        // protected original admission. The real loader validates both roots
        // against header and delta before handing either owner to its caller.
        let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
        let origin = AcceptedOrigin {
            accepting_block: NativeHash64([3; 64]),
            carrier_block: NativeHash64([4; 64]),
            carrier_transaction: NativeHash64(tx.id().as_bytes()),
            accepted_tx_ordinal: 1,
            event_ordinal: 0,
            accepted_daa: 3,
            accepted_blue_score: 3,
        };
        let transaction_lease = reserve_native_pending_requests_v1(size_of::<Transaction>() as u64).unwrap().unwrap();
        let lease = reserve_native_pending_requests_v1(size_of::<NativeAcceptedCaseCarriageV2>() as u64).unwrap().unwrap();
        let carriage = NativeAcceptedCaseCarriageV2::from_native_history_v2(
            tx,
            transaction_lease,
            vec![],
            0,
            origin,
            parent.last_point().unwrap().block,
            lease,
        )
        .unwrap()
        .with_native_prefix_state_v2(Arc::new(NativeChainStateV1::try_from_clone_v1(&later).unwrap()), later_root)
        .unwrap();
        let mut archive = NativeArchiveCarriageV2 {
            poster_after: None,
            carriage,
            original_parent: Some(NativeChainStateV1::try_from_clone_v1(&parent).unwrap()),
            original_point: Some(PalwBlockContextV2 {
                block: Hash64::from_bytes(origin.accepting_block.0),
                daa_score: origin.accepted_daa,
                blue_score: origin.accepted_blue_score,
                subsidy: 97,
            }),
            work: 0,
            heap: 0,
        };
        let point = archive.original_point_v3().unwrap();
        assert_eq!(point.subsidy, 97, "preserve the delta point, do not synthesize a zero subsidy");
        for altered in [
            PalwBlockContextV2 { block: Hash64::from_u64_word(99), ..point },
            PalwBlockContextV2 { daa_score: point.daa_score + 1, ..point },
            PalwBlockContextV2 { blue_score: point.blue_score + 1, ..point },
        ] {
            archive.original_point = Some(altered);
            assert!(matches!(archive.original_point_v3(), Err(NativeAssignmentArchiveErrorV2::Invalid(_))));
        }
        archive.original_point = None;
        assert!(matches!(archive.original_point_v3(), Err(NativeAssignmentArchiveErrorV2::Unavailable(_))));
        archive.original_point = Some(point);
        drop(parent);
        assert_eq!(archive.original_parent_v3().unwrap().state_root(), parent_root);
        assert_eq!(archive.carriage.prefix_state().unwrap().state_root(), later_root);
        archive.original_parent = None;
        assert!(matches!(archive.original_parent_v3(), Err(NativeAssignmentArchiveErrorV2::Unavailable(_))));
        archive.original_parent = Some(NativeChainStateV1::try_from_clone_v1(&later).unwrap());
        assert!(matches!(archive.original_parent_v3(), Err(NativeAssignmentArchiveErrorV2::Invalid(_))));
    }

    #[test]
    fn full_preflight_accounts_for_both_readers_before_the_separate_open_pin() {
        use kaspa_consensus_core::palw_positive_funding_relay_v2::{
            CaseRelayOpenReplayQuoteV2, pending_funding_relay_archive_workspace_v2,
        };
        let fixed = pending_funding_relay_archive_workspace_v2() + CaseRelayOpenReplayQuoteV2::scratch_bytes();
        let unit = 4 * (size_of::<TransactionOutpoint>() as u64 + 1);
        assert_eq!(full_input_workspace_v2(3), Some(fixed + 3 * unit));
        let last = (u64::MAX - fixed) / unit;
        assert_eq!(full_input_workspace_v2(last), Some(fixed + last * unit));
        assert_eq!(full_input_workspace_v2(last + 1), None);
        assert_eq!(full_input_workspace_v2(u64::MAX), None);
    }

    #[test]
    fn full_and_auth_pricing_distinguish_reacquisition_from_open_mismatch_and_capacity() {
        use kaspa_consensus_core::palw_positive_source_read_v2::PositiveSourceReadErrorV2 as E;
        let reason = original_open_failure_v2;
        assert!(reason(E::Missing).contains("reacquire"));
        assert!(reason(E::Binding).contains("differs"));
        assert!(reason(E::Budget).contains("budget"));
        assert!(reason(E::Unavailable).contains("store"));
        assert!(reason(E::StaleView).contains("parent"));
    }

    #[test]
    fn full_custody_must_cover_the_original_refund_window_before_the_rollback_tail() {
        assert!(check_full_custody_v2(480, 20, 500, Some(500)).is_ok());
        for cutoff in [None, Some(480), Some(499)] {
            assert!(check_full_custody_v2(480, 20, 500, cutoff).is_err());
        }
        assert!(check_full_custody_v2(480, 20, 499, Some(501)).is_err());
        assert!(check_full_custody_v2(480, 0, 500, Some(501)).is_err());
        assert!(check_full_custody_v2(u64::MAX, 1, u64::MAX, Some(u64::MAX)).is_err());
    }

    #[test]
    fn r1_original_distinguishes_the_exact_full_relay_from_a_receipt_request() {
        let id = AssignmentId(Digest([3; 64]));
        let raw = kaspa_consensus_core::palw_positive_relay_signature_v2::assignment_relay_payload_v2(id);
        let body = &raw[3..];
        assert!(r1_terminal_request_v2(2, 1, id, body));
        assert!(!r1_terminal_request_v2(2, 1, AssignmentId(Digest([4; 64])), body));
        assert!(!r1_terminal_request_v2(2, 1, id, &body[..body.len() - 1]));
        let mut partial = body.to_vec();
        partial[70] = 1;
        partial.extend_from_slice(&[0; 280]);
        assert!(!r1_terminal_request_v2(2, 1, id, &partial));
    }

    #[test]
    fn case_boundary_is_unique_and_scoped_to_the_literal_record() {
        use misaka_palw_positive_contract::{
            CONTRACT_REVISION, CONTRACT_VERSION,
            identity::{CaseId, ChainScope, ResultId},
            journal::{CaseJournalAux, CaseJournalEventKind, CaseJournalHeader, CaseJournalLimits, CaseJournalRecord},
            rows::NativeHash64,
        };

        let origin = AcceptedOrigin {
            accepting_block: NativeHash64([1; 64]),
            carrier_block: NativeHash64([2; 64]),
            carrier_transaction: NativeHash64([3; 64]),
            accepted_tx_ordinal: 1,
            event_ordinal: 0,
            accepted_daa: 4,
            accepted_blue_score: 5,
        };
        let case = CaseId(Digest([6; 64]));
        let boundary = AssignmentCaseBoundaryV2 {
            version: 2,
            revision: 1,
            case,
            origin,
            selected_parent: NativeHash64([7; 64]),
            pre_event_root: Digest([8; 64]),
            before_delta_end: 2,
            populated_inputs: Digest([9; 64]),
            input_count: 1,
            fee: 10,
        };
        let limits = CaseJournalLimits {
            max_record_bytes: 8192,
            max_payload_bytes: 1024,
            max_aux_entries: 4,
            max_aux_preimage_bytes: 1024,
            max_total_preimage_bytes: 4096,
            max_logical_heap_bytes: 8192,
        };
        let header = CaseJournalHeader {
            version: CONTRACT_VERSION,
            revision: CONTRACT_REVISION,
            scope: ChainScope { network: Digest([10; 64]), ruleset: Digest([11; 64]), branch: Digest([12; 64]) },
            case,
            result: ResultId(Digest([13; 64])),
            sequence: 1,
            previous: Digest([0; 64]),
            origin,
            kind: CaseJournalEventKind::NativeTransaction,
        };
        let material =
            |value: AssignmentCaseBoundaryV2| CaseJournalAux { material: value.material(), preimage: borsh::to_vec(&value).unwrap() };
        let raw = |mut aux: Vec<CaseJournalAux>| {
            aux.sort_by_key(|value| borsh::to_vec(&value.material).unwrap());
            CaseJournalRecord { header, payload: vec![9], aux }.encode(limits).unwrap()
        };
        let decode = |bytes: Vec<u8>| exact_case_boundary_v2(CaseJournalRecordView::decode(&bytes, limits).unwrap());
        assert_eq!(decode(raw(vec![material(boundary)])).unwrap(), boundary);

        let mut altered = material(boundary);
        altered.preimage[4] ^= 1;
        use NativeAssignmentArchiveErrorV2 as E;
        assert!(matches!(decode(raw(vec![altered])), Err(E::Invalid("missing actual Case boundary"))));
        let wrong_case = material(AssignmentCaseBoundaryV2 { case: CaseId(Digest([20; 64])), ..boundary });
        assert!(matches!(decode(raw(vec![wrong_case])), Err(E::Invalid("Case boundary scope/origin differs from literal record"))));
        let different_prefix = material(AssignmentCaseBoundaryV2 { before_delta_end: 3, ..boundary });
        assert!(matches!(decode(raw(vec![material(boundary), different_prefix])), Err(E::Invalid("duplicate actual Case boundary"))));
    }

    #[test]
    fn missing_payment_history_is_recoverable_but_a_replaced_relay_is_invalid() {
        use NativeAssignmentArchiveErrorV2 as E;
        use kaspa_consensus_core::{
            palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable, palw_state_v2::PalwStateV2Error as S,
        };
        assert!(matches!(debit_fault_v2(S::NativeContextUnavailable(HistoryUnavailable), "debit"), E::Unavailable(_)));
        assert!(matches!(debit_fault_v2(S::DeltaMismatch("replaced relay"), "debit"), E::Invalid("debit")));
    }

    #[test]
    fn archive_store_faults_distinguish_corruption_capacity_and_missing_record() {
        const COMPONENT: &str = "fixture history";
        use NativeAssignmentArchiveErrorV2 as E;
        assert!(matches!(
            archive_store_fault_v2(StoreError::DataInconsistency("bad framing".into()), COMPONENT),
            E::Invalid(COMPONENT)
        ));
        assert!(matches!(
            archive_store_fault_v2(
                StoreError::DeserializationError(Box::new(bincode::ErrorKind::Custom("bad wire".into()))),
                COMPONENT
            ),
            E::Invalid(COMPONENT)
        ));
        assert!(matches!(archive_store_fault_v2(StoreError::LocalResourceUnavailable("heap cap".into()), COMPONENT), E::Resource(_)));
        let key = kaspa_database::prelude::DbKey::new(&[0], BlockHash::from_bytes([0; 64]));
        assert!(matches!(archive_store_fault_v2(StoreError::KeyNotFound(key), COMPONENT), E::Unavailable(COMPONENT)));
    }
}
