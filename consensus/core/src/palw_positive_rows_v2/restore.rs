//! Structural restore checks for the canonical aux151 schemas. Decode and
//! cross-reference success is NOT accepted-origin ancestry, arithmetic replay,
//! receipt eligibility, a live funding lock or consensus-credit authority.
//!
//! Values contain fixed arrays only. Keep one current row and a small constant
//! number of referenced rows in scratch; never clone the entire decoded enum
//! into a map. Reserve index storage separately from encoded rows for
//! witness attempts and Assignment nonces. Settlement and receipt rows use
//! their disjoint nonce-index allowances to order a single Assignment's or
//! Case's debits. Neither scratch array survives its own account walk.
//! Carrier and once ID sorts share the unused witness allowance on funding
//! frames, Assignment settlements and paid assigned Case receipts.
use super::PositiveRowErrorV2;
use misaka_palw_positive_contract::{
    ContractError,
    assignment::{AssignmentId, AssignmentRoleV2, journal::*, rows::*},
    identity::*,
    messages::{ClaimStatus, MinerDataStatus, SourceKind},
    native::{KERNEL_AUX_TABLE, NativeRowKey},
    rows::*,
};
mod assignment;
pub(crate) use assignment::source::{check_replayed_unions_v2, visit_assigned_sources_v2};
pub(crate) use assignment::{check_replayed_join_service_v2, check_replayed_poster_service_v2};
mod funding_relay;
mod tenure;
pub(crate) use funding_relay::{check_replayed_case_funding_v2, check_replayed_custody_v2};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Included, Unbounded};
pub(crate) use tenure::check_replayed_witness_v2;

pub type PositiveAuxRowsV2 = BTreeMap<(u8, Vec<u8>), Vec<u8>>;

/// Diagnostic/charging DTO only. It grants no native acceptance or credit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PositiveRestoreReportV2 {
    pub rows: u64,
    pub cases: u64,
    pub witnesses: u64,
    pub decoded_rows: u64,
    pub decoded_row_bytes: u64,
    pub reference_reads: u64,
    pub signature_checks: u64,
    pub witness_attempt_entries: u64,
    /// Bound Case successors still present after retention/rollback GC.
    pub retained_case_rotations: u64,
    /// Those independently found from distinct accepted Case payments.
    pub matched_case_rotations: u64,
    pub retained_poster_rotations: u64,
    pub matched_poster_rotations: u64,
    pub retained_join_rotations: u64,
    pub matched_join_rotations: u64,
}
fn add(value: &mut u64, n: u64) -> Result<(), PositiveRowErrorV2> {
    *value = value.checked_add(n).ok_or(ContractError::Budget)?;
    Ok(())
}
fn inconsistent<T>() -> Result<T, PositiveRowErrorV2> {
    Err(PositiveRowErrorV2::InconsistentLinks)
}

/// A local contradiction check, never a substitute for accepted-history
/// ancestry. Transaction/event ordinals are comparable only inside the same
/// accepting block; its accepted clock is invariant across all its events.
fn same_block_event_order_v2(before: &AcceptedOrigin, after: &AcceptedOrigin, strict: bool) -> Result<(), PositiveRowErrorV2> {
    if before.accepting_block != after.accepting_block {
        return Ok(());
    }
    let first = (before.accepted_tx_ordinal, before.event_ordinal);
    let second = (after.accepted_tx_ordinal, after.event_ordinal);
    if before.accepted_daa != after.accepted_daa
        || before.accepted_blue_score != after.accepted_blue_score
        || first > second
        || (strict && first == second)
    {
        return inconsistent();
    }
    Ok(())
}

/// Invoke BEFORE a carriage's typed Vec is collected into a BTreeMap. Map
/// decoding must never erase a repeated Positive row with last-wins behavior.
/// This index borrows the encoded keys; it does not copy decoded row bodies.
/// Existing non-Positive aux semantics are left to their own restore owners.
pub fn validate_positive_aux_uncollected_v2(rows: &[(u8, Vec<u8>, Vec<u8>)]) -> Result<(), PositiveRowErrorV2> {
    let mut seen = BTreeSet::<&[u8]>::new();
    for (table, key, value) in rows {
        if *table != KERNEL_AUX_TABLE {
            continue;
        }
        NativeRowValue::decode(key, value)?;
        if !seen.insert(key.as_slice()) {
            return inconsistent();
        }
    }
    Ok(())
}

struct Reader<'a> {
    aux: &'a PositiveAuxRowsV2,
    report: PositiveRestoreReportV2,
}
impl Reader<'_> {
    fn decode(&mut self, key: &[u8], bytes: &[u8]) -> Result<NativeRowBody, PositiveRowErrorV2> {
        add(&mut self.report.decoded_rows, 1)?;
        add(&mut self.report.decoded_row_bytes, bytes.len() as u64)?;
        Ok(NativeRowValue::decode(key, bytes)?.body)
    }
    fn required(&mut self, key: NativeRowKey) -> Result<NativeRowBody, PositiveRowErrorV2> {
        add(&mut self.report.reference_reads, 1)?;
        let key = key.encode();
        let aux = self.aux;
        let bytes = aux.get(&(KERNEL_AUX_TABLE, key.clone())).ok_or(PositiveRowErrorV2::MissingRequiredRow)?;
        self.decode(&key, bytes)
    }
    fn result(&mut self, id: ResultId) -> Result<ResultRow, PositiveRowErrorV2> {
        match self.required(NativeRowKey::Result(id))? {
            NativeRowBody::Result(r) => Ok(r),
            _ => Err(PositiveRowErrorV2::WrongRowKind),
        }
    }
    fn index(&mut self, id: ClaimId) -> Result<ClaimIndexRow, PositiveRowErrorV2> {
        match self.required(NativeRowKey::ClaimIndex(id))? {
            NativeRowBody::ClaimIndex(r) => Ok(r),
            _ => Err(PositiveRowErrorV2::WrongRowKind),
        }
    }
    fn case(&mut self, id: CaseId) -> Result<CaseRow, PositiveRowErrorV2> {
        match self.required(NativeRowKey::Case(id))? {
            NativeRowBody::Case(r) => Ok(r),
            _ => Err(PositiveRowErrorV2::WrongRowKind),
        }
    }
    fn witness(&mut self, id: WitnessId) -> Result<WitnessRow, PositiveRowErrorV2> {
        match self.required(NativeRowKey::Witness(id))? {
            NativeRowBody::Witness(r) => Ok(r),
            _ => Err(PositiveRowErrorV2::WrongRowKind),
        }
    }
    fn coverage(&mut self, id: WitnessId) -> Result<CoverageRow, PositiveRowErrorV2> {
        match self.required(NativeRowKey::Coverage(id))? {
            NativeRowBody::Coverage(r) => Ok(r),
            _ => Err(PositiveRowErrorV2::WrongRowKind),
        }
    }
    fn funding(&mut self, id: CaseId) -> Result<FundingRow, PositiveRowErrorV2> {
        match self.required(NativeRowKey::Funding(id))? {
            NativeRowBody::Funding(r) => Ok(r),
            _ => Err(PositiveRowErrorV2::WrongRowKind),
        }
    }
    fn union(&mut self, case: CaseId, kind: SourceKind, source: Digest) -> Result<SourceUnionRow, PositiveRowErrorV2> {
        match self.required(NativeRowKey::SourceUnion { case, kind, source })? {
            NativeRowBody::SourceUnion(r) => Ok(r),
            _ => Err(PositiveRowErrorV2::WrongRowKind),
        }
    }
    fn journal(&mut self, id: CaseId) -> Result<JournalHeadRow, PositiveRowErrorV2> {
        match self.required(NativeRowKey::JournalHead(id))? {
            NativeRowBody::JournalHead(r) => Ok(r),
            _ => Err(PositiveRowErrorV2::WrongRowKind),
        }
    }
    fn journal_links(&self, head: &JournalHeadRow, case: &CaseRow, result: &ResultRow) -> Result<(), PositiveRowErrorV2> {
        // Native sequence includes ResultAdmission, hence its initial value 1.
        // Private replay archives' initial records=0 has a DIFFERENT meaning.
        if head.case != case.case
            || head.sequence == 0
            || head.history.origin != case.last_event
            || (head.sequence == 1 && (head.previous != Digest([0; 64]) || head.history.origin != result.origin))
        {
            return inconsistent();
        }
        // head/history.digest domains and accepted preimages are resolved by
        // the actual accepted-history backend. Do not alias one to the other.
        Ok(())
    }
    fn visit_case_unions(
        &mut self,
        case: CaseId,
        mut visit: impl FnMut(SourceUnionRow) -> Result<(), PositiveRowErrorV2>,
    ) -> Result<(), PositiveRowErrorV2> {
        let mut prefix = NativeRowKey::SourceUnion { case, kind: SourceKind::ArtifactInventory, source: Digest([0; 64]) }.encode();
        // Kind and source follow the case. Both SourceKind variants are in this
        // one lexicographic prefix; no source-catalog membership is inferred.
        prefix.truncate(prefix.len() - 65);
        let aux = self.aux;
        for ((table, key), value) in aux.range((Included((KERNEL_AUX_TABLE, prefix.clone())), Unbounded)) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            add(&mut self.report.reference_reads, 1)?;
            let NativeRowBody::SourceUnion(union) = self.decode(key, value)? else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            if union.case != case {
                return inconsistent();
            }
            visit(union)?;
        }
        Ok(())
    }
    fn case_union_status(&mut self, case: &CaseRow) -> Result<(), PositiveRowErrorV2> {
        let mut requested = false;
        let mut complete = true;
        self.visit_case_unions(case.case, |union| {
            requested |= union.requested_units != 0;
            complete &= union.completed_units == union.requested_units;
            Ok(())
        })?;
        if match case.miner_data {
            MinerDataStatus::NotRequested => requested,
            MinerDataStatus::Pending => !requested || complete,
            MinerDataStatus::Complete => !requested || !complete,
        } {
            return inconsistent();
        }
        Ok(())
    }
    #[inline(never)]
    fn case_receipt_usage(&mut self, case: &CaseRow) -> Result<(), PositiveRowErrorV2> {
        let mut prefix =
            NativeRowKey::ServiceReceipt { case: case.case, kind: SourceKind::ArtifactInventory, source: Digest([0; 64]), unit: 0 }
                .encode();
        prefix.truncate(prefix.len() - 73); // kind, source and unit follow the case.
        let (mut raw_bytes, mut work) = (0u64, 0u64);
        let aux = self.aux;
        for ((table, key), value) in aux.range((Included((KERNEL_AUX_TABLE, prefix.clone())), Unbounded)) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            add(&mut self.report.reference_reads, 1)?;
            let NativeRowBody::ServiceReceipt(receipt) = self.decode(key, value)? else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            add(&mut raw_bytes, receipt.bytes)?;
            add(&mut work, receipt.additional_work)?;
        }
        // These are lower bounds only: failed/retried work and wire traffic
        // still cost resources but create no canonical success receipt.
        if case.usage.unique_source_bytes < raw_bytes || case.usage.additional_work < work || case.usage.transmitted_bytes < raw_bytes
        {
            return inconsistent();
        }
        Ok(())
    }
    fn union_receipts(&mut self, union: &SourceUnionRow) -> Result<(), PositiveRowErrorV2> {
        let mut prefix = NativeRowKey::ServiceReceipt { case: union.case, kind: union.kind, source: union.source, unit: 0 }.encode();
        prefix.truncate(prefix.len() - 8);
        let mut completed = 0u64;
        let aux = self.aux;
        for ((table, key), value) in aux.range((Included((KERNEL_AUX_TABLE, prefix.clone())), Unbounded)) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            add(&mut self.report.reference_reads, 1)?;
            let NativeRowBody::ServiceReceipt(receipt) = self.decode(key, value)? else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            if receipt.case != union.case
                || receipt.kind != union.kind
                || receipt.source != union.source
                || receipt.unit >= union.source_units
            {
                return inconsistent();
            }
            add(&mut completed, 1)?;
        }
        // Native v2 has no receipt-only pruning rule. Cache counts cannot
        // survive while the literal once-only receipts have disappeared.
        if completed != union.completed_units {
            return inconsistent();
        }
        Ok(())
    }
    // Keep each kind's large fixed-array temporaries in its own frame. In
    // particular a legacy restore with no aux151 must never reserve all ten
    // branches' debug-build stack slots merely by calling this checker.
    #[inline(never)]
    fn validate_row(
        &mut self,
        row: &NativeRowBody,
        attempts: &mut BTreeSet<(CaseId, u32)>,
        carriers: &mut FundingCarriers,
    ) -> Result<(), PositiveRowErrorV2> {
        match row {
            NativeRowBody::Result(row) => self.validate_result_row(row),
            NativeRowBody::ClaimIndex(row) => self.validate_claim_index_row(row),
            NativeRowBody::Case(row) => self.validate_case_row(row),
            NativeRowBody::Witness(row) => self.validate_witness_row(row, attempts, &mut carriers.tenures),
            NativeRowBody::Coverage(row) => self.validate_coverage_row(row),
            NativeRowBody::SourceUnion(row) => self.validate_source_union_row(row),
            NativeRowBody::ServiceReceipt(row) => self.validate_service_receipt_row(row),
            NativeRowBody::Funding(row) => self.validate_funding_row(row),
            NativeRowBody::PacketReceipt(row) => self.validate_packet_receipt_row(row),
            NativeRowBody::JournalHead(row) => self.validate_journal_head_row(row),
            NativeRowBody::Assignment(row) => self.validate_assignment_row(row),
            NativeRowBody::AssignmentNonce(row) => self.validate_assignment_nonce_row(row),
            NativeRowBody::AssignmentUse(row) => self.validate_assignment_use_row(row, carriers),
            NativeRowBody::AssignmentFunding(row) => self.validate_assignment_funding_row(row),
            NativeRowBody::AssignmentSettlement(row) => {
                self.validate_assignment_settlement_row(row)?;
                carriers.mark(row.once.digest.0)
            }
            NativeRowBody::AssignmentRole(row) => self.validate_assignment_role_row(row),
            NativeRowBody::AssignmentJournalHead(row) => self.validate_assignment_journal_head_row(row),
            NativeRowBody::AssignmentJournalFrame(row) => self.validate_assignment_journal_frame_row(row),
            NativeRowBody::AssignmentProverFunding(row) => self.validate_assignment_prover_funding_row(row),
            NativeRowBody::FundingRelayAuthorization(row) => self.validate_funding_relay_authorization_row(row),
            NativeRowBody::FundingRelayCustody(row) => self.validate_funding_relay_custody_row(row),
        }
    }
    #[inline(never)]
    fn validate_result_row(&mut self, row: &ResultRow) -> Result<(), PositiveRowErrorV2> {
        let index = self.index(row.result.claim_id())?;
        let case = self.case(row.result.case_id())?;
        if index.result != row.result.id() || index.case != case.case || case.result != row.result.id() {
            return inconsistent();
        }

        Ok(())
    }
    #[inline(never)]
    fn validate_claim_index_row(&mut self, row: &ClaimIndexRow) -> Result<(), PositiveRowErrorV2> {
        let result = self.result(row.result)?;
        let case = self.case(row.case)?;
        if row.claim != result.result.claim_id() || row.case != result.result.case_id() || case.result != row.result {
            return inconsistent();
        }

        Ok(())
    }
    #[inline(never)]
    fn validate_case_row(&mut self, row: &CaseRow) -> Result<(), PositiveRowErrorV2> {
        add(&mut self.report.cases, 1)?;
        let result = self.result(row.result)?;
        let index = self.index(result.result.claim_id())?;
        let funding = self.funding(row.case)?;
        let head = self.journal(row.case)?;
        validate_bundle(&index, &result, row, &funding)?;
        add(&mut self.report.signature_checks, 2)?;
        self.journal_links(&head, row, &result)?;
        self.case_union_status(row)?;
        self.case_receipt_usage(row)?;
        if let Some(id) = row.positive_witness {
            let witness = self.witness(id)?;
            let coverage = self.coverage(id)?;
            if witness.witness.case != row.case
                || witness.witness.result != row.result
                || coverage.case != row.case
                || coverage.result != row.result
                || (row.status == ClaimStatus::PositivePassed
                    && (coverage.state != CoverageState::Matched || witness.witness.candidate_output != result.result.output))
            {
                return inconsistent();
            }
        }

        Ok(())
    }
    #[inline(never)]
    fn validate_witness_row(
        &mut self,
        row: &WitnessRow,
        attempts: &mut BTreeSet<(CaseId, u32)>,
        tenures: &mut tenure::Tenures,
    ) -> Result<(), PositiveRowErrorV2> {
        add(&mut self.report.witnesses, 1)?;
        let case = self.case(row.witness.case)?;
        let result = self.result(row.witness.result)?;
        let coverage = self.coverage(row.witness.id())?;
        same_block_event_order_v2(&result.origin, &row.origin, true)?;
        validate_witness_bundle(&result, &case, row, &coverage)?;
        add(&mut self.report.signature_checks, 1)?;
        if row.witness.attempt >= case.usage.witness_attempts || !attempts.insert((case.case, row.witness.attempt)) {
            return inconsistent();
        }

        tenures.witness(self, &result, row)
    }
    #[inline(never)]
    fn validate_coverage_row(&mut self, row: &CoverageRow) -> Result<(), PositiveRowErrorV2> {
        let witness = self.witness(row.witness)?;
        let case = self.case(row.case)?;
        if row.case != witness.witness.case
            || row.result != witness.witness.result
            || row.case != case.case
            || row.result != case.result
            || row.plan != case.coverage.plan
            || row.mandatory_relations != case.coverage.mandatory_relations
        {
            return inconsistent();
        }
        same_block_event_order_v2(&witness.origin, &row.last_event, false)?;
        self.coverage_packet_order(row)?;
        Ok(())
    }
    #[inline(never)]
    fn coverage_packet_order(&mut self, coverage: &CoverageRow) -> Result<(), PositiveRowErrorV2> {
        let mut prefix = NativeRowKey::PacketReceipt { witness: coverage.witness, first_relation: 0 }.encode();
        prefix.truncate(prefix.len() - 8);
        let (mut packets, mut frame_bytes) = (0u64, 0u64);
        let aux = self.aux;
        // Each Coverage owns a disjoint fixed witness prefix. Across the
        // restore, each literal packet is visited once more, without a decoded
        // row map or an inference that the cached cursor grants authority.
        for ((table, key), value) in aux.range((Included((KERNEL_AUX_TABLE, prefix.clone())), Unbounded)) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            add(&mut self.report.reference_reads, 1)?;
            let NativeRowBody::PacketReceipt(packet) = self.decode(key, value)? else {
                return Err(PositiveRowErrorV2::WrongRowKind);
            };
            if packet.first_relation >= coverage.next_relation {
                return inconsistent();
            }
            add(&mut packets, 1)?;
            add(&mut frame_bytes, packet.signed_bytes.checked_sub(SIGNATURE_BYTES as u64).ok_or(ContractError::Range)?)?;
            same_block_event_order_v2(&packet.origin, &coverage.last_event, false)?;
        }
        // Map keys are unique and key/value identity is checked by decode.
        // Count==next with every first<next proves the finite prefix has no
        // gaps, without iterating the advertised cursor or sorting LE keys by
        // their encoded order. Failed/retried packets may raise the meters.
        if packets != coverage.next_relation || frame_bytes > coverage.frame_bytes || packets > coverage.signatures {
            return inconsistent();
        }
        // Packet preimages and inter-block order still need canonical history;
        // receipt completeness and a cached cursor grant no authorization.
        Ok(())
    }
    #[inline(never)]
    fn validate_source_union_row(&mut self, row: &SourceUnionRow) -> Result<(), PositiveRowErrorV2> {
        self.case(row.case)?;
        self.union_receipts(row)?;

        Ok(())
    }
    #[inline(never)]
    fn validate_service_receipt_row(&mut self, row: &ServiceReceiptRow) -> Result<(), PositiveRowErrorV2> {
        same_block_event_order_v2(&row.duty.origin, &row.response.origin, true)?;
        if let Some(settlement) = &row.settlement {
            same_block_event_order_v2(&row.response.origin, &settlement.origin, false)?;
        }
        let case = self.case(row.case)?;
        let union = self.union(row.case, row.kind, row.source)?;
        if row.result != case.result || row.unit >= union.source_units || union.completed_units == 0 {
            return inconsistent();
        }

        Ok(())
    }
    #[inline(never)]
    fn validate_funding_row(&mut self, row: &FundingRow) -> Result<(), PositiveRowErrorV2> {
        let case = self.case(row.consent.case)?;
        if case.service.funding_consent != row.consent.id().0 {
            return inconsistent();
        }

        Ok(())
    }
    #[inline(never)]
    fn validate_packet_receipt_row(&mut self, row: &PacketReceiptRow) -> Result<(), PositiveRowErrorV2> {
        let witness = self.witness(row.witness)?;
        same_block_event_order_v2(&witness.origin, &row.origin, true)?;
        let coverage = self.coverage(row.witness)?;
        if row.author != witness.witness.author || row.first_relation >= coverage.mandatory_relations {
            return inconsistent();
        }

        Ok(())
    }
    #[inline(never)]
    fn validate_journal_head_row(&mut self, row: &JournalHeadRow) -> Result<(), PositiveRowErrorV2> {
        let case = self.case(row.case)?;
        let result = self.result(case.result)?;
        self.journal_links(row, &case, &result)?;

        Ok(())
    }
}

/// Validate every aux151 row and both directions of all stored identity links.
/// AcceptedMaterial references and ancestry still require the actual native
/// backend; cached Matched/usage/union summaries cannot mint any authority here.
pub fn validate_positive_aux_restore_v2(aux: &PositiveAuxRowsV2) -> Result<PositiveRestoreReportV2, PositiveRowErrorV2> {
    // Keep the large row decoder off stacks without Positive rows.
    // An orphaned native marker alone still has to fail restore.
    if aux.range((KERNEL_AUX_TABLE, Vec::new())..).next().is_none_or(|((table, _), _)| *table != KERNEL_AUX_TABLE) {
        let mut report = PositiveRestoreReportV2::default();
        FundingCarriers::default().check_markers(aux, &mut report.reference_reads)?;
        return Ok(report);
    }
    validate_positive_aux_present_v2(aux)
}

// An op13 transaction carries exactly one Join. A count and the newest
// role cannot detect two retired accounts referring to the same historical
// Join while the other frame has no account. Bind the two sets by literal
// carrier across all Assignments, independently of row iteration order.
// Role authentication and check_join_frame verify the exact position too.
#[derive(Default)]
struct JoinCarriers(BTreeMap<[u8; 64], u8>);

const _: () = assert!(
    crate::palw_native_resource_v1::btree_node_envelope_bytes_v1::<[u8; 64], u8>()
        <= crate::palw_native_resource_v1::positive_rows::POSITIVE_ROW_ASSIGNMENT_NONCE_INDEX_BYTES_V1
);

impl JoinCarriers {
    // Neither journal frames nor J funding rows use the Assignment nonce index.
    const FRAME: u8 = 1;
    const ACCOUNT: u8 = 2;

    fn observe(&mut self, origin: AcceptedOrigin, component: u8) -> Result<(), PositiveRowErrorV2> {
        let seen = self.0.entry(origin.carrier_transaction.0).or_default();
        if *seen & component != 0 {
            return inconsistent();
        }
        *seen |= component;
        Ok(())
    }

    fn complete(&self) -> bool {
        self.0.values().all(|&bits| bits == (Self::FRAME | Self::ACCOUNT))
    }
}

// One native transaction opens or spends one account. Checking the
// local predecessor alone misses reuse across two separately valid walks.
// Each A/J spend is represented by one frame, each C spend by one group.
#[derive(Default)]
struct FundingCarriers {
    tenures: tenure::Tenures,
    events: Vec<AcceptedOrigin>,
    once: Vec<[u8; 64]>,
}

// At growth even old + new storage fits the disjoint per-row allowance.
// A C receipt can contribute to both vectors, at most once in each.
const _: () = assert!(
    3 * (std::mem::size_of::<AcceptedOrigin>() + 64)
        <= crate::palw_native_resource_v1::positive_rows::POSITIVE_ROW_ATTEMPT_INDEX_BYTES_V1
);

impl FundingCarriers {
    fn append<T>(rows: &mut Vec<T>, item: T) -> Result<(), PositiveRowErrorV2> {
        if rows.len() == rows.capacity() {
            rows.try_reserve_exact(rows.len().max(1)).map_err(|_| ContractError::Budget)?;
        }
        rows.push(item);
        Ok(())
    }

    fn push(&mut self, at: AcceptedOrigin) -> Result<(), PositiveRowErrorV2> {
        Self::append(&mut self.events, at)
    }

    fn mark(&mut self, id: [u8; 64]) -> Result<(), PositiveRowErrorV2> {
        Self::append(&mut self.once, id)
    }

    // Forward reads already verify the obligation, origin, amount and
    // input under the exact key. Merge against the unique ordered keys,
    // including when *all* payment rows were omitted. A multi-leg spend
    // names several obligations, so comparing input counts would be wrong.
    fn check_markers(&mut self, aux: &PositiveAuxRowsV2, reads: &mut u64) -> Result<(), PositiveRowErrorV2> {
        use crate::palw_settlement_once_v1::{PALW_SETTLEMENT_ONCE_TABLE_V1 as ONCE, PalwSettlementOnceRowV1};
        self.once.sort_unstable();
        let mut expected = self.once.iter();
        let wrong = PositiveRowErrorV2::InconsistentLinks;
        for ((_, key), bytes) in aux.range((ONCE, Vec::new())..).take_while(|((table, _), _)| *table == ONCE) {
            add(reads, 1)?;
            let marker: PalwSettlementOnceRowV1 = borsh::from_slice(bytes).map_err(|_| wrong)?;
            if marker.assignment_native_v1().map_err(|_| wrong)? && expected.next().map(|id| id.as_slice()) != Some(key.as_slice()) {
                return inconsistent();
            }
        }
        if expected.next().is_some() {
            return inconsistent();
        }
        Ok(())
    }

    fn check(mut self) -> Result<(), PositiveRowErrorV2> {
        self.events.sort_unstable_by_key(|o| o.carrier_transaction.0);
        if self.events.windows(2).any(|w| w[0].carrier_transaction == w[1].carrier_transaction) {
            return inconsistent();
        }
        self.events.sort_unstable_by_key(|o| (o.accepting_block.0, o.accepted_tx_ordinal));
        if self
            .events
            .windows(2)
            .any(|w| w[0].accepting_block == w[1].accepting_block && w[0].accepted_tx_ordinal == w[1].accepted_tx_ordinal)
        {
            return inconsistent();
        }
        Ok(())
    }
}

#[inline(never)]
fn validate_positive_aux_present_v2(aux: &PositiveAuxRowsV2) -> Result<PositiveRestoreReportV2, PositiveRowErrorV2> {
    let mut reader = Reader { aux, report: PositiveRestoreReportV2::default() };
    let mut attempts = BTreeSet::<(CaseId, u32)>::new();
    let mut nonces = BTreeSet::<([u8; 68], u64)>::new();
    let mut joins = JoinCarriers::default();
    let mut carriers = FundingCarriers::default();
    for ((table, key), value) in aux.range((Included((KERNEL_AUX_TABLE, Vec::new())), Unbounded)) {
        if *table != KERNEL_AUX_TABLE {
            break;
        }
        add(&mut reader.report.rows, 1)?;
        let row = reader.decode(key, value)?;
        if let NativeRowBody::Assignment(assignment) = &row {
            let mut poster = [0u8; 68];
            poster[..64].copy_from_slice(&assignment.bundle.terms.poster.transaction.0);
            poster[64..].copy_from_slice(&assignment.bundle.terms.poster.index.to_le_bytes());
            if !nonces.insert((poster, assignment.bundle.terms.poster_nonce)) {
                return inconsistent();
            }
        }
        match &row {
            NativeRowBody::AssignmentJournalFrame(f) => {
                use AssignmentJournalEventKindV2 as Kind;
                if f.header.kind == Kind::JoinProver {
                    joins.observe(f.header.origin, JoinCarriers::FRAME)?;
                }
                // BindResult already represents the C opening. Never add
                // the corresponding funding or use rows a second time.
                if matches!(f.header.kind, Kind::Open | Kind::BindResult | Kind::JoinProver | Kind::Settlement) {
                    carriers.push(f.header.origin)?;
                }
            }
            NativeRowBody::AssignmentRole(role) if role.role == AssignmentRoleV2::Prover => carriers.tenures.role(role)?,
            NativeRowBody::AssignmentUse(used) => carriers.tenures.binding(used)?,
            NativeRowBody::AssignmentProverFunding(f) => joins.observe(f.funding_origin, JoinCarriers::ACCOUNT)?,
            _ => {}
        }
        reader.validate_row(&row, &mut attempts, &mut carriers)?;
    }
    carriers.tenures.check(&mut reader)?;
    carriers.check_markers(aux, &mut reader.report.reference_reads)?;
    carriers.check()?;
    if !joins.complete() {
        return inconsistent();
    }
    // Each Use and its payment outputs are unique. A match also checks
    // the exact Assignment and original contract. An extra retained bound
    // successor therefore cannot hide behind another Case's payment.
    if reader.report.retained_case_rotations != reader.report.matched_case_rotations
        || reader.report.retained_join_rotations != reader.report.matched_join_rotations
        || reader.report.retained_poster_rotations != reader.report.matched_poster_rotations
    {
        return inconsistent();
    }
    reader.report.witness_attempt_entries = attempts.len() as u64;
    Ok(reader.report)
}

#[cfg(test)]
mod accepted_order_tests;
#[cfg(test)]
mod counter_tests;
#[cfg(test)]
mod tests;
