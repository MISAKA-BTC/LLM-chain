//! Reconcile the existing r1 C receipts with the literal transactions in the
//! selected journal. Private verification only. This reader cannot authorize
//! a debit, replace populated input replay or decide whether a duty was met.
mod carrier;
mod duty;
mod packets;
mod relay;
mod request;
mod usage;
mod witness;
use super::*;
use crate::{
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1},
    palw_native_settlement_v1::conditional,
    palw_positive_assignment_case_material_v2::{AssignmentCaseBoundaryV2, initial_assigned_case_bind_header_v2},
    palw_positive_assignment_funds_v2::{assignment_tx_precedes_v2, case_cursor_value_v2, case_service_position_v2},
    palw_positive_assignment_material_v2::AssignmentAdmissionMaterialV2,
    palw_positive_certification_v2::{
        POSITIVE_CERTIFICATION_TABLE_V2, PositiveCertificationFinalV2, check_assigned_certification_links_v2,
        positive_certification_key_v2, retained_positive_projection_v2,
    },
    palw_positive_court_v2::coordinator::{
        assignment_body::{AssignmentBodyLimitsV2, scan_assignment_continuation_id_v2},
        native_body::scan_native_body_v2,
    },
    palw_positive_rows_v2::{
        PositiveRowErrorV2,
        restore::{PositiveAuxRowsV2, assigned_receipt_count_v2, visit_assigned_sources_v2},
    },
    palw_state_v2::positive_assignment_case::{
        ProverLimits, case_replay_body_limits_v2,
        source::{retained_fee_reserve, source_material},
    },
    tx::TransactionOutpoint,
};
pub use carrier::retained_case_transaction_v2;
use duty::Duty;
use misaka_palw_positive_contract::{
    assignment::{control_material::matches_assignment_control_v2, journal::AssignmentJournalHeaderV2, rows::AssignmentUseRow},
    identity::{CaseId, PUBKEY_BYTES, WitnessId},
    journal::{CaseJournalEventKind, CaseJournalRecordView},
    messages::{ClaimStatus, WitnessStatus},
    rows::{AcceptedOrigin, ServiceReceiptRow},
};
use std::{io, mem::size_of};

fn different() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "selected Case carrier differs from its control, receipt or funding")
}

fn unavailable() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "retained Case replay exceeds workspace or work")
}

impl AssignmentCaseBoundaryV2 {
    pub(in crate::palw_state_v2) fn assignment_control_v2(self, assignment: AssignmentId) -> AssignmentControlBoundaryV2 {
        AssignmentControlBoundaryV2 {
            version: self.version,
            revision: self.revision,
            assignment,
            origin: self.origin,
            selected_parent: self.selected_parent,
            pre_event_root: self.pre_event_root,
            before_delta_end: self.before_delta_end,
            populated_inputs: self.populated_inputs,
            input_count: self.input_count,
            fee: self.fee,
        }
    }
}

fn matches_bind(header: &AssignmentJournalHeaderV2, boundary: AssignmentCaseBoundaryV2, body: &[u8]) -> bool {
    let control = boundary.assignment_control_v2(header.assignment);
    header.kind == AssignmentJournalEventKindV2::BindResult
        && header.origin == boundary.origin
        && control.canonical_bytes().is_ok_and(|raw| matches_assignment_control_v2(header, &raw, body))
}

struct Response {
    receipt: ServiceReceiptRow,
    debit: Option<(TransactionOutpoint, u64)>,
    seen: bool,
}

impl Response {
    fn price(&mut self, event: AcceptedMaterial, price: u64, unpriced: &mut u64) -> io::Result<()> {
        if self.receipt.response != event || self.seen || self.debit.is_some_and(|(_, amount)| amount != price) {
            return Err(different());
        }
        *unpriced = unpriced.checked_sub(price).ok_or_else(different)?;
        self.seen = true;
        Ok(())
    }
}

struct Balance {
    point: Option<NativeOutpoint>,
    amount: u64,
    last: Option<AcceptedMaterial>,
}

pub struct RetainedCaseFundingV2<'a> {
    aux: &'a PositiveAuxRowsV2,
    original: &'a AssignmentAdmissionMaterialV2,
    binding: AssignmentUseRow,
    owner: Digest,
    payee: Option<Digest>,
    unpriced: u64,
    balance: Balance,
    expected: Balance,
    relay_window: Option<std::ops::Range<u64>>,
    responses: Vec<Response>,
    duties: Vec<Duty>,
    authority: request::Authority<'a>,
    openings: witness::Openings,
    usage: usage::Usage,
    submissions: usage::Submissions,
    packets: packets::Packets,
    selected: (ClaimStatus, WitnessStatus, Option<WitnessId>),
    result: misaka_palw_positive_contract::messages::MinerResultCommit,
    finality: Option<PositiveCertificationFinalV2>,
    tip: &'a PalwBlockContextV2,
    contract: Digest,
    cutoff: u64,
    work: u64,
    heap: u64,
    source_bytes: u64,
    last: Option<AcceptedOrigin>,
    _lease: NativeDemandLeaseV1,
}

fn row(aux: &PositiveAuxRowsV2, key: NativeRowKey) -> io::Result<NativeRowBody> {
    let k = (KERNEL_AUX_TABLE, key.encode());
    NativeRowValue::decode(&k.1, aux.get(&k).ok_or_else(different)?).map(|r| r.body).map_err(|_| different())
}

impl crate::palw_positive_certification_v2::CheckedPositiveProjection {
    /// Reopen the original physical registrations and authenticate each literal
    /// vote once, both for the retained journal and for an online fee statement.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn authenticate_case_seats_v2<'a>(
        &self,
        votes: &[u8],
        drawn: &'a [u8],
        result: &misaka_palw_positive_contract::messages::MinerResultCommit,
        roster: &[u8],
        lookup: &dyn Fn(&PalwBondKeyV2) -> Option<&'a PalwBondStateV2>,
        schedule: &crate::palw_positive_assignment_resources_v2::AssignmentWorkScheduleV2,
        work: &mut u64,
    ) -> io::Result<request::seats::Seats<'a>> {
        let count = u64::from(self.tally.physical_votes);
        let controls = count.checked_mul(1 + u64::from(self.fixed.header.policy.m)).ok_or_else(unavailable)?;
        let signatures = schedule.court_operation_work(count, controls, 0, 0).map_err(|_| unavailable())?;
        let replay = if votes.is_empty() { 0 } else { schedule.court_body_work(votes.len() as u64).map_err(|_| unavailable())? };
        *work = work.checked_sub(signatures).and_then(|n| n.checked_sub(replay)).ok_or_else(unavailable)?;
        let seats = request::seats::Seats::open(self, roster, drawn, lookup, schedule.per_control, work)?;
        self.authenticate_retained_votes(votes, result, |id| seats.registered(id)).map_err(|_| different())?;
        Ok(seats)
    }
}

impl<'a> RetainedCaseFundingV2<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        aux: &'a PositiveAuxRowsV2,
        view: &'a crate::palw_positive_assignment_material_v2::AssignmentAdmissionMaterialViewV2<'_>,
        lookup: &'a dyn Fn(&PalwBondKeyV2) -> Option<&'a PalwBondStateV2>,
        tip: &'a PalwBlockContextV2,
        case: CaseId,
        requests: usize,
        heap: u64,
        work: u64,
    ) -> io::Result<Self> {
        let original = &view.material;
        let id = original.assignment;
        let NativeRowBody::AssignmentUse(binding) = row(aux, NativeRowKey::AssignmentUse(id))? else { return Err(different()) };
        if binding.case != case || binding.assignment != id {
            return Err(different());
        }
        let NativeRowBody::Funding(f) = row(aux, NativeRowKey::Funding(case))? else { return Err(different()) };
        case_service_position_v2(&f).map_err(|_| different())?;
        let NativeRowBody::Case(c) = row(aux, NativeRowKey::Case(case))? else { return Err(different()) };
        if c.case != case
            || c.result != binding.result
            || f.consent.case != case
            || f.original_outpoint.index != f.consent.funding_output_index
            || f.funding_origin != binding.origin
            || f.original_outpoint.transaction != binding.origin.carrier_transaction
        {
            return Err(different());
        }
        let n = assigned_receipt_count_v2(aux, case);
        let policy = &original.native_preimages.source_policy;
        if n as u64 > policy.max_responses
            || requests as u64 > policy.max_requests
            || (n as u64).checked_add(requests as u64).is_none_or(|count| count > policy.max_history_events)
            || (n != 0 && requests == 0)
        {
            return Err(different());
        }
        let NativeRowBody::Assignment(a) = row(aux, NativeRowKey::Assignment(id))? else { return Err(different()) };
        if !retained_fee_reserve(original, &a, &c, &f) {
            return Err(different());
        }
        let cutoff = c.service.deadline.min(a.source_consent.service_before_daa);
        // Share the same rooted Result across all source openings and
        // witness attempts. A Case may have witnesses but no source payment.
        let deadline = crate::palw_positive_assignment_horizon_v2::AssignmentLiabilityHorizonV2::court_cutoff(
            &a.prover_consent,
            &original.assignment_policy,
        )
        .map_err(|_| different())?;
        let attempts = c.usage.witness_attempts;
        if let Some(last) = attempts.checked_sub(1) {
            crate::palw_positive_assignment_funds_v2::remaining_assignment_attempts_v2(
                a.prover_consent.max_attempts,
                a.source_consent.budget.witness_attempts,
                c.service.budget.witness_attempts.min(original.positive_policy.max_attempts),
                last,
            )
            .map_err(|_| different())?;
        }
        // BindResult installs P even before the first witness or source.
        let result_room = (2 * size_of::<NativeRowValue>()
            + size_of::<packets::Packets>()
            + size_of::<request::Authority<'_>>()
            + size_of::<usage::Submissions>()
            + 65) as u64;
        let bytes = (n as u64)
            .checked_mul(size_of::<Response>() as u64)
            .and_then(|x| x.checked_add(result_room))
            .and_then(|x| x.checked_add((requests as u64).checked_mul(size_of::<Duty>() as u64)?))
            .ok_or_else(unavailable)?;
        // The original reader keeps its decoder and reverse index. Only
        // the exact number of selected rows may consume additional slots.
        let search = u64::from(usize::BITS - n.max(requests).leading_zeros());
        let key_work = if n == 0 { 0 } else { 2 * PUBKEY_BYTES as u64 };
        let charge = (n as u64)
            .checked_add(requests as u64)
            .and_then(|x| x.checked_mul(4 * search + 1))
            .and_then(|x| x.checked_add(bytes))
            .and_then(|x| x.checked_add(key_work))
            .ok_or_else(unavailable)?;
        if bytes > heap || charge > work {
            return Err(unavailable());
        }
        let lease = reserve_native_pending_requests_v1(bytes)
            .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?
            .ok_or_else(unavailable)?;
        let mut duties = Vec::new();
        duties.try_reserve_exact(requests).map_err(|_| unavailable())?;
        let mut responses = Vec::new();
        responses.try_reserve_exact(n).map_err(|_| unavailable())?;
        if responses.capacity() > n || duties.capacity() > requests {
            return Err(unavailable());
        }
        let contract = c.service.id();
        let NativeRowBody::Result(r) = row(aux, NativeRowKey::Result(binding.result))? else { return Err(different()) };
        if r.result.service_contract != contract
            || r.result.prefill != original.job.declared_prefill_tokens
            || r.result.artifact != original.registered.artifact
            || r.result.input.0 != original.job.prompt_token_ids_hash.as_bytes()
            || r.origin != binding.origin
        {
            return Err(different());
        }
        let subject = misaka_palw_positive_contract::native::certification_subject(&r.result);
        let key = (POSITIVE_CERTIFICATION_TABLE_V2, positive_certification_key_v2(subject));
        let raw = aux.get(&key).ok_or_else(different)?;
        // Use the signed schedule before decoding or verifying. The
        // shared ML-DSA leaf owns scratch, one physical vote at a time.
        let scan = policy.work.court_body_work(raw.len() as u64).map_err(|_| unavailable())?;
        let mut work = (work - charge).checked_sub(scan).ok_or_else(unavailable)?;
        let (projection, votes, drawn) = retained_positive_projection_v2(&key.1, raw, tip).map_err(|_| different())?;
        check_assigned_certification_links_v2(&projection.fixed, &r, &c, &a, &original.certification_policy)
            .map_err(|_| different())?;
        let roster = view
            .open
            .preimage(misaka_palw_positive_contract::assignment::open_material::AssignmentOpenPreimageKindV2::ReservationCustody);
        let seats = projection.authenticate_case_seats_v2(votes, drawn, &r.result, roster, lookup, &policy.work, &mut work)?;
        let payee = if n == 0 {
            None
        } else {
            let (provider, payee) = fixed_provider(aux, id).ok_or_else(different)?;
            visit_assigned_sources_v2(aux, &binding, provider, |receipt, paid| {
                if responses.len() >= n || paid.is_some() != receipt.settlement.is_some() {
                    return Err(PositiveRowErrorV2::InconsistentLinks);
                }
                responses.push(Response { receipt: *receipt, debit: paid, seen: false });
                Ok(())
            })
            .map_err(|_| different())?;
            Some(payee)
        };
        lease.materialized_v1();
        responses.sort_unstable_by_key(|r| r.receipt.response.digest.0);
        if responses.len() != n || responses.windows(2).any(|p| p[0].receipt.response.digest == p[1].receipt.response.digest) {
            return Err(different());
        }
        Ok(Self {
            aux,
            original,
            binding,
            owner: f.consent.refund_payload,
            payee,
            unpriced: c.usage.fee,
            balance: Balance { point: Some(f.original_outpoint), amount: f.initial_locked, last: None },
            relay_window: view.relay_open().map(|open| a.source_consent.budget.retention_until..open.refund_before_daa()),
            expected: Balance {
                point: f.current_outpoint,
                amount: case_cursor_value_v2(&f).map_err(|_| different())?,
                last: f.last_settlement,
            },
            responses,
            duties,
            authority: request::Authority {
                lookup,
                initial: a.bundle.terms.prover,
                limits: ProverLimits::initial(&a.prover_consent),
                seats,
                draw: projection.draw,
                decided: projection.fixed.outcome.map(|(_, at)| at),
            },
            openings: witness::Openings::new(attempts),
            usage: usage::Usage::new(
                &c.usage,
                c.service.budget.transmitted_bytes.min(a.source_consent.budget.transmitted_bytes),
                a.prover_consent.max_submitted_bytes,
            )?,
            submissions: usage::Submissions::new(&c.usage, r.result.decode)?,
            packets: packets::Packets::new(deadline),
            selected: (
                crate::palw_state_v2::positive_assignment_case::assignment_claim_status_v2(&c),
                c.witness_status,
                c.positive_witness,
            ),
            contract,
            result: r.result,
            finality: projection.fixed.finality,
            tip,
            cutoff,
            work,
            heap: heap - bytes,
            source_bytes: 0,
            last: None,
            _lease: lease,
        })
    }

    pub fn visit(&mut self, record: CaseJournalRecordView<'_>, boundary: AssignmentCaseBoundaryV2) -> io::Result<()> {
        let h = record.header();
        if (h.sequence > 1 && record.aux_count() != 1)
            || h.case != self.binding.case
            || h.result != self.binding.result
            || boundary.case != h.case
            || boundary.origin != h.origin
            || h.origin.accepted_daa > self.tip.daa_score
            || h.origin.accepted_blue_score > self.tip.blue_score
            || (h.origin.accepted_blue_score == self.tip.blue_score
                && (h.origin.accepting_block.0 != self.tip.block.as_bytes() || h.origin.accepted_daa != self.tip.daa_score))
        {
            return Err(different());
        }
        if self.last.replace(h.origin).is_some_and(|last| !assignment_tx_precedes_v2(last, h.origin)) {
            return Err(different());
        }
        if h.kind == CaseJournalEventKind::NativeBody {
            let limits = case_replay_body_limits_v2(&self.original.positive_policy);
            let shape = scan_native_body_v2(record.payload(), limits).map_err(|_| different())?;
            // An assigned attestation writes only the P row, never a Case event.
            if h.sequence <= 1 || !(1..=6).contains(&shape.kind) {
                return Err(different());
            }
            if shape.kind == 1 {
                let (witness, key, admission) = self.openings.observe(
                    self.aux,
                    &self.result,
                    h.origin,
                    record.payload(),
                    limits.max_opaque_bytes,
                    &mut self.work,
                )?;
                // The selected Witness signature was verified by the
                // typed row pass. Recover its personal limit only once.
                let (_, registered, original, terms) = self.incumbent(h.origin, 0)?;
                if registered != key || original != admission {
                    return Err(different());
                }
                self.submissions.open(
                    terms,
                    admission,
                    h.origin,
                    shape.opaque_bytes,
                    self.original.positive_policy.max_frame_bytes,
                )?;
                self.packets.open(self.aux, (witness, key, terms.before_daa), h.origin, &mut self.work)?;
            } else if shape.kind == 2 {
                let schedule = &self.original.native_preimages.source_policy.work;
                let signature = schedule.court_operation_work(1, 1, 0, 0).map_err(|_| unavailable())?;
                self.work = self.work.checked_sub(signature).ok_or_else(unavailable)?;
                // The selected opening, not the new incumbent at op2,
                // owns the packet even when rejection ends the attempt.
                self.submissions.frame(h.origin, shape.opaque_bytes)?;
                self.packets.frame(
                    self.aux,
                    h.origin,
                    record.payload(),
                    self.original.positive_policy.max_frame_bytes,
                    &mut self.work,
                )?;
            } else if matches!(shape.kind, 5 | 6) {
                self.packets.terminal(&self.binding, h.origin, record.payload())?;
                if shape.kind == 6 && self.authority.decided != Some(h.origin.accepted_daa) {
                    return Err(different());
                }
                if shape.kind == 5
                    && let Some(witness) = self.packets.projection().2
                    && let Some(pin) = self.finality.take()
                {
                    self.work = self.work.checked_sub(record.raw_bytes().len() as u64).ok_or_else(unavailable)?;
                    check_retained_finish(pin, record.history(), witness)?;
                }
            } else if matches!(shape.kind, 3 | 4) {
                self.source(shape.kind, record.payload(), source_material(h.origin).map_err(|_| different())?)?;
            }
            return self.usage.observe(shape);
        }
        // Charge the ID reconstruction before opening the transaction.
        // Even with u32 lengths expanded to u64, every encoded field
        // occupies at most twice its Borsh extent.
        let id_work = (record.payload().len() as u64).checked_mul(2).ok_or_else(unavailable)?;
        self.work = self.work.checked_sub(id_work).ok_or_else(unavailable)?;
        let mut tx = carrier::parse(record.payload()).ok_or_else(different)?;
        let body = tx.payload.strip_prefix(&[1, 0, 176]).ok_or_else(different)?;
        if tx.id != &h.origin.carrier_transaction.0
            || tx.inputs != boundary.input_count as usize
            || scan_assignment_continuation_id_v2(body).ok() != Some(self.binding.assignment)
        {
            return Err(different());
        }
        let limits = AssignmentBodyLimitsV2::from_policy(&self.original.assignment_policy).map_err(|_| different())?;
        let shape = scan_assignment_body_v2(body, limits).map_err(|_| different())?;
        if h.sequence == 1 {
            let bind = initial_assigned_case_bind_header_v2(record, boundary, &self.binding).map_err(|_| different())?;
            let NativeRowBody::AssignmentJournalFrame(frame) =
                row(self.aux, NativeRowKey::AssignmentJournalFrame { assignment: self.binding.assignment, ordinal: bind.ordinal })?
            else {
                return Err(different());
            };
            if shape.kind != 9 || frame.header != bind || !matches_bind(&bind, boundary, body) {
                return Err(different());
            }
            let initial = self.balance.point.ok_or_else(different)?;
            for _ in 0..initial.index {
                tx.outputs.next().ok_or_else(different)?;
            }
            if !tx.outputs.pays(self.balance.amount, &self.owner.0) {
                return Err(different());
            }
        } else {
            if shape.kind != 12 || shape.receipt_entries == 0 || shape.receipt_entries > self.responses.len() as u64 {
                return Err(different());
            }
            // The initial and current coins are covered by the cursor
            // check. A previous payment made this intermediate C output.
            if let Some(window) = &self.relay_window
                && self.balance.last.is_some()
            {
                let _held = relay::pair_workspace(self.heap)?;
                crate::palw_positive_assignment_material_v2::AssignmentRelayOpenV2::spent_pair(
                    self.aux,
                    self.binding.assignment,
                    misaka_palw_positive_contract::assignment::funding_relay::RelayFundingPurposeV2::CaseC,
                    self.balance.point.ok_or_else(different)?,
                    window.clone(),
                    &mut self.work,
                )?;
            }
            self.balance = payment(
                &self.balance,
                &mut self.responses,
                &self.binding,
                boundary.origin,
                self.owner,
                self.payee.ok_or_else(different)?,
                tx,
                shape.receipt_entries as usize,
            )?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<()> {
        self.usage.finish()?;
        self.submissions.finish()?;
        self.openings.finish()?;
        self.packets.finish()?;
        self.check_unions()?;
        if self.finality.is_some()
            || self.packets.projection() != self.selected
            || self.unpriced != 0
            || self.responses.iter().any(|r| !r.seen || r.debit.is_some())
            || self.balance.point != self.expected.point
            || self.balance.last != self.expected.last
            || self.balance.amount != self.expected.amount
        {
            return Err(different());
        }
        Ok(())
    }
}

// Later source payments move the journal head without changing the Finish.
fn check_retained_finish(pin: PositiveCertificationFinalV2, history: AcceptedMaterial, witness: WitnessId) -> io::Result<()> {
    if pin.origin != history.origin || pin.material != history || pin.witness != witness {
        return Err(different());
    }
    Ok(())
}

// Reuse the receipt comparison of the live writer. The input and payment
// event come from the selected once rows, not the incoming transaction.
fn payment(
    before: &Balance,
    responses: &mut [Response],
    binding: &AssignmentUseRow,
    origin: AcceptedOrigin,
    owner: Digest,
    payee: Digest,
    mut tx: carrier::Carrier<'_>,
    n: usize,
) -> io::Result<Balance> {
    let at = source_material(origin).map_err(|_| different())?;
    if n == 0 || Some(tx.first) != before.point || !assignment_tx_precedes_v2(before.last.map_or(binding.origin, |m| m.origin), origin)
    {
        return Err(different());
    }
    let body = tx.payload.get(3..).ok_or_else(different)?;
    let unit = borsh::object_length(&at).map_err(|_| different())?;
    let start = body.len().checked_sub(unit.checked_mul(n).ok_or_else(different)?).ok_or_else(different)?;
    let mut paid = 0u64;
    let entries = body[start..].chunks_exact(unit).map(|raw| {
        let bad = || PalwStateV2Error::DeltaMismatch("retained Case receipt or output");
        let supplied: AcceptedMaterial = borsh::from_slice(raw).map_err(|_| bad())?;
        let i = responses.binary_search_by_key(&supplied.digest, |r| r.receipt.response.digest).map_err(|_| bad())?;
        let response = &mut responses[i];
        let (debit, amount) = response.debit.take().ok_or_else(bad)?;
        if !response.seen
            || response.receipt.response != supplied
            || response.receipt.settlement != Some(at)
            || native_assignment_outpoint_v2(tx.first) != debit
            || !tx.outputs.pays(amount, &payee.0)
        {
            return Err(bad());
        }
        paid = paid.checked_add(amount).ok_or_else(bad)?;
        Ok((AssignmentSettlementLegV2::ServiceFee, response.receipt.response))
    });
    settlement::receipts::ordered(body, binding.assignment, Some(binding.case), entries).map_err(|_| different())?;
    let amount = conditional::remaining(before.amount, paid, 0, 0).ok_or_else(different)?;
    let point = if amount == 0 {
        None
    } else {
        if !tx.outputs.pays(amount, &owner.0) {
            return Err(different());
        }
        Some(NativeOutpoint { transaction: origin.carrier_transaction, index: u32::try_from(n).map_err(|_| different())? })
    };
    Ok(Balance { point, amount, last: Some(at) })
}

#[cfg(test)]
mod tests;
