//! Reopen selected C coins using the observed acceptance positions. The
//! caller still owns the external fee coin, permission and submission.
use super::*;
mod batch;
pub(super) mod fee;
mod rotation;
use crate::positive_source::selected_relay_inputs;
use fee::FeeSource;
use kaspa_consensus_core::{
    mass::transaction_estimated_serialized_size,
    palw_native_resource_v1::NativeHeapV1,
    palw_positive_assignment_funds_v2::assignment_tx_precedes_v2,
    palw_positive_assignment_resources_v2::{AssignmentWorkQuantitiesV2, AssignmentWorkScheduleV2},
    palw_positive_court_v2::coordinator::assignment_body::scan_assignment_body_v2,
    palw_positive_source_read_v2::CaseRelayInputsV2,
};
use misaka_palw_positive_contract::{identity::Digest, rows::AcceptedOrigin};

fn capacity() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "Case relay archive exceeds the original replay or continuation budget")
}

/// The client only retains the referenced transactions, not a copy of
/// every block it walks. The largest temporary decode shares this heap.
struct Room {
    heap: u64,
    scratch: u64,
    bytes: u64,
    work: u64,
    units: u64,
}

impl Room {
    fn reserve(&mut self, heap: u64, scratch: u64, bytes: u64, work: u64, units: u64) -> io::Result<()> {
        let heap = self.heap.checked_sub(heap).ok_or_else(capacity)?;
        let scratch = self.scratch.max(scratch);
        if heap < scratch {
            return Err(capacity());
        }
        *self = Self {
            heap,
            scratch,
            bytes: self.bytes.checked_sub(bytes).ok_or_else(capacity)?,
            work: self.work.checked_sub(work).ok_or_else(capacity)?,
            units: self.units.checked_sub(units).ok_or_else(capacity)?,
        };
        Ok(())
    }

    fn retain(
        &mut self,
        tx: &Transaction,
        limits: AssignmentBodyLimitsV2,
        schedule: &AssignmentWorkScheduleV2,
        deposit: bool,
    ) -> io::Result<()> {
        let raw = tx.payload.strip_prefix(&[1, 0, 176]).ok_or_else(held)?;
        let summary = scan_assignment_body_v2(raw, limits).map_err(|_| held())?;
        let expected = if deposit { 9 } else { 12 };
        if summary.kind != expected || (!deposit && summary.receipt_entries == 0) {
            return Err(held());
        }
        let bytes = transaction_estimated_serialized_size(tx);
        let work = schedule
            .charge(AssignmentWorkQuantitiesV2 {
                codec_steps: summary.canonical_bytes,
                hash_bytes: bytes,
                signatures: summary.signatures,
                elements: summary.receipt_entries,
                terms: 0,
                io_bytes: bytes,
                controls: 1,
            })
            .map_err(|_| capacity())?;
        let heap = tx.native_heap_v1("selected Case relay carrier").bytes().ok_or_else(capacity)?;
        self.reserve(heap, summary.heap, bytes, work, summary.receipt_entries)
    }
}

fn reserve_read(room: &mut Room, schedule: &AssignmentWorkScheduleV2, bytes: usize) -> io::Result<()> {
    let bytes = u64::try_from(bytes).map_err(|_| capacity())?;
    room.reserve(0, bytes, bytes, schedule.source_preparation_read_work_v2(bytes).map_err(|_| capacity())?, 0)
}

// The bounded carriage reader authenticates each whole checkpoint.
// Budget the logical rows consumed here before decoding their bodies.
#[inline(never)]
fn committed_body(
    state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    room: &mut Room,
    schedule: &AssignmentWorkScheduleV2,
    key: misaka_palw_positive_contract::native::NativeRowKey,
) -> io::Result<misaka_palw_positive_contract::rows::NativeRowBody> {
    use misaka_palw_positive_contract::{native::KERNEL_AUX_TABLE, rows::NativeRowValue};
    let aux = &state.kernel_route_state_v1().ok_or_else(held)?.aux;
    let k = (KERNEL_AUX_TABLE, key.encode());
    let raw = aux.get(&k).ok_or_else(missing_history)?;
    reserve_read(room, schedule, k.1.len().checked_add(raw.len()).ok_or_else(capacity)?)?;
    NativeRowValue::decode(&k.1, raw).map(|r| r.body).map_err(|_| held())
}

fn checked_position(prior: AcceptedOrigin, origin: AcceptedOrigin, now: u64) -> io::Result<Position> {
    if origin.event_ordinal != 0
        || origin.accepted_tx_ordinal == 0
        || origin.accepted_daa > now
        || !assignment_tx_precedes_v2(prior, origin)
    {
        return Err(held());
    }
    Ok(Position {
        accepting_block: Hash64::from_bytes(origin.accepting_block.0),
        transaction: Hash64::from_bytes(origin.carrier_transaction.0),
        accepted_daa: origin.accepted_daa,
        accepted_blue_score: origin.accepted_blue_score,
        tx_ordinal: origin.accepted_tx_ordinal,
    })
}

fn check_deposit(input: &CaseRelayInputsV2, tx: &Transaction, limits: AssignmentBodyLimitsV2) -> io::Result<(Digest, Digest)> {
    let f = &input.funding;
    let body = decode_assignment_body_v2(tx.payload.get(3..).ok_or_else(held)?, limits).map_err(|_| held())?;
    let PositiveAssignmentNativeOperationV2::AdmitAssignedResult { assignment, payload } = body.operation else {
        return Err(held());
    };
    if assignment != input.assignment.id()
        || payload.result.id() != input.case.result
        || payload.result.case_id() != input.case.case
        || payload.service != input.case.service
        || payload.consent != f.consent
        || payload.basis != f.basis
        || payload.payer_signature != f.payer_signature
        || point(tx, payload.consent.funding_output_index) != f.original_outpoint
    {
        return Err(held());
    }
    payload.result.authenticate(&input.assignment.worker_key, &payload.miner_signature).map_err(|_| held())?;
    payload
        .consent
        .authenticate(
            &payload.result,
            &payload.service,
            &payload.basis,
            f.funding_origin.accepted_daa,
            &f.payer_key,
            &payload.payer_signature,
        )
        .map_err(|_| held())?;
    Ok((payload.result.artifact, payload.result.input))
}

// Use the original exclusive refund deadline. Limit registration and
// funding by the live fence without extending service or refund rights.
// Custody covers that entire deadline plus the adopted rollback margin.
pub(super) fn payer_window(
    now: u64,
    refund_before: u64,
    registration: u64,
    funding: u64,
    custody: u64,
    margin: u64,
    cap: u64,
) -> io::Result<CaseRelayWindow> {
    let remaining = refund_before.checked_sub(now).ok_or_else(held)?;
    let until = refund_before.checked_add(margin).ok_or_else(held)?;
    if cap == 0
        || cap == u64::MAX
        || remaining == 0
        || registration == 0
        || funding == 0
        || margin == 0
        || until == u64::MAX
        || until - now > custody
    {
        return Err(held());
    }
    let admission = funding.min(remaining);
    Ok(CaseRelayWindow {
        registration_daa: now,
        register_before_daa: now + registration.min(admission),
        funding_admission_before_daa: now + admission,
        custody_until_daa: until,
        max_metadata_fee: cap,
    })
}

#[derive(Clone, Copy)]
enum Request<'a> {
    Prepare(CaseRelayWindow),
    Automatic(u64),
    Reopen(Option<TransactionOutpoint>),
    Exact(TransactionOutpoint, &'a Transaction, u64),
}

impl Request<'_> {
    fn projections(self) -> u64 {
        if matches!(self, Self::Reopen(None)) { 2 } else { 1 }
    }
}

impl PaymentCandidate {
    /// Use the original payer's native address. Only the op12 fee and
    /// a finite metadata cap are proposed; no authority to sign or pay.
    pub async fn plan_selected_payer_relay(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        fee: u64,
        metadata_cap: u64,
    ) -> io::Result<CaseRelayPlan> {
        self.selected_relay(client, params, report, Request::Automatic(metadata_cap), FeeSource::CasePayer(None, fee)).await
    }

    /// Retain a nominated payer coin while deriving the live approval window.
    pub async fn plan_pinned_payer_relay(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        fee: u64,
        metadata_cap: u64,
        point: TransactionOutpoint,
    ) -> io::Result<CaseRelayPlan> {
        self.selected_relay(client, params, report, Request::Automatic(metadata_cap), FeeSource::CasePayer(Some(point), fee)).await
    }

    /// The approved spend ID identifies the exact pending outpoint at the
    /// first read. Rebuild the spend and compare the full accepted op14,
    /// including its literal input signature, mass and historical gross fee.
    pub async fn resume_pinned_case_registration(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        fee: u64,
        point: TransactionOutpoint,
        spend: Hash64,
        saved: &Transaction,
        cap: u64,
    ) -> io::Result<CaseRelayPlan> {
        let request = Request::Exact(TransactionOutpoint::new(spend, self.continuation_index()), saved, cap);
        self.selected_relay(client, params, report, request, FeeSource::CasePayer(Some(point), fee)).await
    }

    /// Rebuild a previously registered plan without a new time window or
    /// another coin from the payer's index.
    pub async fn resume_selected_payer_relay(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        fee: u64,
        point: TransactionOutpoint,
    ) -> io::Result<CaseRelayPlan> {
        self.selected_relay(client, params, report, Request::Reopen(None), FeeSource::CasePayer(Some(point), fee)).await
    }

    /// Fetch the selected Open, bound rows, original deposit and partial
    /// spends from the operator's node, then use the ordinary R2 planner.
    pub async fn prepare_selected_case_relay(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        window: CaseRelayWindow,
        external_fee: (TransactionOutpoint, &UtxoEntry, u64),
    ) -> io::Result<CaseRelayPlan> {
        self.selected_relay(client, params, report, Request::Prepare(window), FeeSource::Pinned(external_fee)).await
    }

    /// On restart derive the pending lookup from the original fee input
    /// and the actual continuing output. Never substitute a new registration.
    pub async fn reopen_selected_case_relay(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        external_fee: (TransactionOutpoint, &UtxoEntry, u64),
    ) -> io::Result<CaseRelayPlan> {
        self.selected_relay(client, params, report, Request::Reopen(None), FeeSource::Pinned(external_fee)).await
    }

    /// Reprice an approved window without substituting a different fee coin.
    pub async fn pinned_payer_relay(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        window: CaseRelayWindow,
        point: TransactionOutpoint,
        fee: u64,
    ) -> io::Result<CaseRelayPlan> {
        self.selected_relay(client, params, report, Request::Prepare(window), FeeSource::CasePayer(Some(point), fee)).await
    }

    async fn selected_relay(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        request: Request<'_>,
        fee: FeeSource<'_>,
    ) -> io::Result<CaseRelayPlan> {
        // Keep replay scratch and the two optional row images out of the
        // caller's future, including the CLI's nested pre-dispatch reads.
        Box::pin(self.plan_from_projection(client, params, report, request, fee)).await
    }

    async fn plan_from_projection(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        request: Request<'_>,
        fee: FeeSource<'_>,
    ) -> io::Result<CaseRelayPlan> {
        let s = report.status.as_ref().map_err(|_| held())?;
        let basis = s.basis.ok_or_else(held)?;
        if report.genesis != params.genesis.hash
            || !matches!(s.charge, Charge::Unpaid { .. })
            || Some(self.debit) != s.current
            || self.first_amount() != s.accounting()?.unit
            || self.amount > s.unpaid
            || self.amount > s.fee_remaining
            || self.input_amount != basis.current_locked
            || self.recipient != s.recipient
            || self.amount.checked_add(self.continuation) != Some(self.input_amount)
            || self.amount == 0
            || self.continuation == 0
            || !fee.possible(self, s.original)
        {
            return Err(held());
        }
        let known = match &request {
            Request::Prepare(window) => {
                window.check_fresh(s.close.now_daa)?;
                None
            }
            Request::Automatic(_) => None,
            Request::Reopen(point) => *point,
            Request::Exact(point, _, _) => Some(*point),
        };
        let input = Box::new(selected_relay_inputs(client, report, known).await?);
        let f = &input.funding;
        if s.assignment.as_bytes() != input.assignment.id().0.0
            || s.case.as_bytes() != input.case.case.0.0
            || report.query.result.as_bytes() != input.case.result.0.0
            || s.current != f.current_outpoint.map(native_assignment_outpoint_v2)
            || s.original != native_assignment_outpoint_v2(f.original_outpoint)
            || f.funding_origin.carrier_transaction != f.original_outpoint.transaction
            || input.spends.last().copied() != f.last_settlement.map(|m| m.origin)
            || f.last_settlement.is_some_and(|m| m.digest.0 != m.origin.carrier_transaction.0)
            || input.pending.as_ref().map(|(a, _, _)| native_assignment_outpoint_v2(a.terms.funding_outpoint)) != known
        {
            return Err(held());
        }
        let bytes = input.open_raw.len() as u64;
        let record = AssignmentJournalRecordViewV2::decode(&input.open_raw, bytes).map_err(|_| held())?;
        let frame = record.frame();
        let (open, _) =
            AssignmentAdmissionMaterialViewV2::from_selected_open_v2(&input.assignment, &frame, &record).map_err(|_| held())?;
        let AssignmentFundingRelayProfileV2::RequiresRelayV2 { policy, .. } = &open.material.funding_relay else {
            return Err(held());
        };
        let count = input.spends.len();
        if bytes > open.material.native_assignment_journal_storage_limit_v2()
            || count >= policy.max_account_continuations as usize
            || count as u64 > basis.paid.units
            || (count == 0) != (basis.paid.units == 0)
        {
            return Err(capacity());
        }
        let a = &open.material.assignment_policy;
        let c = &open.material.positive_policy;
        let physical = &open.material.native_preimages.physical;
        let limits = AssignmentBodyLimitsV2::from_policy(a).map_err(|_| held())?;
        let body = self.payload.strip_prefix(&[1, 0, 176]).ok_or_else(held)?;
        let candidate = scan_assignment_body_v2(body, limits).map_err(|_| held())?;
        if candidate.kind != 12
            || candidate.receipt_entries != u64::from(self.continuation_index())
            || candidate.receipt_entries > open.material.native_preimages.source_policy.max_responses
        {
            return Err(held());
        }
        let schedule = open.material.native_preimages.source_policy.work;
        let mut room = Room {
            heap: a.max_heap_bytes.min(c.max_case_heap_bytes).min(physical.max_heap_bytes),
            scratch: 0,
            bytes: a.max_replay_bytes.min(physical.max_replay_bytes),
            work: a.max_replay_work.min(c.max_case_work),
            units: basis.paid.units,
        };
        let positions = input.spends.capacity().checked_mul(size_of::<AcceptedOrigin>()).ok_or_else(capacity)?;
        let images = (size_of::<CaseRelayInputsV2>() as u64)
            .checked_add(input.open_raw.capacity() as u64)
            .and_then(|n| n.checked_add(positions as u64))
            .ok_or_else(capacity)?;
        let slots = count.checked_add(1).and_then(|n| n.checked_mul(size_of::<Transaction>())).ok_or_else(capacity)?;
        // A cold restart needs a second, point-specific projection. Reserve
        // both images before collecting any transaction for that lookup.
        let copies = request.projections();
        room.reserve(
            images.checked_mul(copies).and_then(|n| n.checked_add(slots as u64)).ok_or_else(capacity)?,
            0,
            bytes.checked_mul(copies).ok_or_else(capacity)?,
            schedule.source_preparation_read_work_v2(bytes).map_err(|_| capacity())?.checked_mul(copies).ok_or_else(capacity)?,
            0,
        )?;
        let window = match request {
            Request::Automatic(cap) => {
                let at = s.close.now_daa;
                let fence = params.palw_positive_funding_relay_v2_at(at).ok_or_else(held)?;
                let deadline = open.relay_open().ok_or_else(held)?.refund_before_daa();
                let p = &fence.policy;
                Some(payer_window(
                    at,
                    deadline,
                    p.register_window_daa,
                    p.funding_window_daa,
                    p.custody_window_daa,
                    p.rollback_margin_daa,
                    cap,
                )?)
            }
            Request::Prepare(window) => Some(window),
            Request::Reopen(_) | Request::Exact(..) => None,
        };
        let mut history =
            batch::History::new(s, f, open.material.native_preimages.source_policy, open.material.native_preimages.case_fees)?;
        let pin = (report.query.selected_parent, s.import_epoch, s.generation);
        let mut rotations = rotation::Trace::new(open.relay_open().ok_or_else(held)?, count, &mut room, &schedule)?;
        drop(open);
        let mut prior_spends = Vec::new();
        prior_spends.try_reserve_exact(count).map_err(|_| capacity())?;
        let mut deposit = None;
        let mut roots = None;
        let mut prior = input.assignment.origin;
        let mut adjacent = None;
        for (i, origin) in std::iter::once(f.funding_origin).chain(input.spends.iter().copied()).enumerate() {
            let location = checked_position(prior, origin, s.close.now_daa)?;
            let scope = (i != 0).then_some(InputScope::HistoricalCase(limits.max_body_bytes));
            let before = if i == 0 {
                None
            } else if let Some(verified) = adjacent.take() {
                Some(verified)
            } else {
                Some(Box::pin(sponsor::required_parent(client, params, &location)).await?)
            };
            let (_, _, (tx, receipts)) = accepted_with_scope(client, params, pin, &location, scope, |carrier, tx, entries| {
                if carrier.as_bytes() != origin.carrier_block.0 {
                    return Err(held());
                }
                room.retain(tx, limits, &schedule, i == 0)?;
                if i == 0 {
                    roots = Some(check_deposit(&input, tx, limits)?);
                    return Ok((tx.clone(), Vec::new()));
                }
                let body = decode_assignment_body_v2(tx.payload.get(3..).ok_or_else(held)?, limits).map_err(|_| held())?;
                let PositiveAssignmentNativeOperationV2::SettleAssignment { assignment, case: Some(case), receipts } = body.operation
                else {
                    return Err(held());
                };
                if assignment != input.assignment.id() || case != input.case.case {
                    return Err(held());
                }
                history.spend(
                    params,
                    &mut room,
                    tx,
                    entries,
                    before.as_deref().ok_or_else(missing_history)?,
                    (prior, origin),
                    &receipts,
                )?;
                Ok((tx.clone(), receipts))
            })
            .await?;
            if let Some(parent) = before {
                let old = rotations.read(params, &parent, &input, (prior, origin), &tx, receipts.len())?;
                drop(parent);
                Box::pin(sponsor::registered_carrier_with(client, params, pin, &old.0, &old.1, None, |registration, entries| {
                    rotation::reserve(&mut room, &schedule, registration, entries, &receipts)
                }))
                .await?;
            }
            if i == 0 {
                deposit = Some(tx);
                if count != 0 {
                    Box::pin(history.load_duties(client, params, pin, &mut room, &input, &rotations, roots.take().ok_or_else(held)?))
                        .await?;
                }
            } else {
                Box::pin(history.responses(client, params, pin, &mut room, (&tx, origin), &receipts)).await?;
                if let Some(&next) = input.spends.get(i) {
                    // i=0 is the initial deposit. Here i is also the
                    // zero-based index of the next op12, if any.
                    let (after, header) =
                        Box::pin(registration::after_with_header(client, params, location.accepting_block, location.accepted_daa))
                            .await?;
                    rotations.intermediate(&after, &input, &mut room, &schedule, origin, &tx, receipts.len())?;
                    history.check_postings(&after.state, &mut room, &input, &receipts)?;
                    if rotation::adjacent((header.hash, header.daa_score, header.blue_score), after.parent_daa, next)? {
                        adjacent = Some(Box::new(after));
                    }
                }
                prior_spends.push(tx);
            }
            prior = origin;
        }
        if room.units != 0 {
            return Err(held());
        }
        rotations.finish(&input)?;
        history.finish(f)?;
        let deposit = deposit.ok_or_else(held)?;
        let archive = CaseRelayArchive {
            assignment: &input.assignment,
            case: &input.case,
            funding: f,
            open_frame: &frame,
            open_record: &record,
            bound_authorization: &input.bound.0,
            bound_custody: &input.bound.1,
            bound_fees: input.bound.2,
            deposit: &deposit,
            prior_spends: &prior_spends,
        };
        let current = prior_spends.last().unwrap_or(&deposit);
        let coin = fee.resolve(client, params, report, self, current, &f.payer_key).await?;
        let external_fee = (coin.point, &coin.entry, coin.fee);
        let mut plan = match window {
            Some(window) => self.prepare_case_relay(client, params, report, &archive, window, external_fee).await,
            None => {
                let selected;
                let pending = if let Some(pending) = input.pending.as_ref() {
                    pending
                } else {
                    let spend = self.unsigned(current, external_fee.0, external_fee.1, external_fee.2)?;
                    let outpoint = TransactionOutpoint::new(spend.id(), self.continuation_index());
                    selected = Box::new(selected_relay_inputs(client, report, Some(outpoint)).await?);
                    if input.assignment != selected.assignment
                        || input.case != selected.case
                        || input.funding != selected.funding
                        || input.open_raw != selected.open_raw
                        || input.spends != selected.spends
                        || input.bound != selected.bound
                    {
                        return Err(held());
                    }
                    let pending = selected.pending.as_ref().ok_or_else(held)?;
                    if native_assignment_outpoint_v2(pending.0.terms.funding_outpoint) != outpoint {
                        return Err(held());
                    }
                    pending
                };
                let saved = match request {
                    Request::Exact(_, tx, cap) => Some((tx, cap)),
                    _ => None,
                };
                self.reopen_checked_relay(client, params, report, &archive, (&pending.0, &pending.1, pending.2), external_fee, saved)
                    .await
            }
        }?;
        coin.confirm(client, report, &plan.spend).await?;
        plan.storage = plan.spend.mass();
        Ok(plan)
    }
}

impl CaseRelayPlan {
    /// Only valid for plans whose external fee coin belongs to the C payer.
    pub fn payer_fee_coin(&self) -> io::Result<(TransactionOutpoint, &UtxoEntry, u64)> {
        self.fee_coin_for_signer(&self.key)
    }

    /// Recheck the selected, still pending pair without replacing the
    /// planned transaction or the caller's external fee selection.
    pub async fn check_selected_registration(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
    ) -> io::Result<()> {
        self.refresh_selected_registration(client, params, report, None).await
    }

    pub(super) async fn refresh_selected_registration(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        saved: Option<&Transaction>,
    ) -> io::Result<()> {
        let external = self.spend.inputs.get(1).ok_or_else(held)?.previous_outpoint;
        let point = TransactionOutpoint::new(self.spend.id(), self.candidate.continuation_index());
        let request =
            saved.map_or(Request::Reopen(Some(point)), |tx| Request::Exact(point, tx, kaspa_consensus_core::constants::MAX_SOMPI));
        let refreshed = self
            .candidate
            .selected_relay(client, params, report, request, FeeSource::Pinned((external, &self.fee_entry, self.external_fee)))
            .await?;
        if refreshed.terms != self.terms
            || refreshed.key != self.key
            || refreshed.quote != self.quote
            || refreshed.debit_entry != self.debit_entry
            || refreshed.spend.id() != self.spend.id()
        {
            return Err(held());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_positive_court_v2::coordinator::assignment_body::PositiveAssignmentNativeBodyV2;
    use misaka_palw_positive_contract::{
        assignment::AssignmentId,
        identity::{CaseId, Digest},
        rows::AcceptedMaterial,
    };

    #[test]
    fn pinned_case_resume_uses_one_projection_where_a_cold_search_needs_two() {
        let point = TransactionOutpoint::new(Hash64::from_u64_word(8), 1);
        let saved = Transaction::default();
        let fits = |request: Request<'_>| {
            let mut room = Room { heap: 120, scratch: 0, bytes: 80, work: 200, units: 1 };
            let n = request.projections();
            room.reserve(120 * n, 0, 80 * n, 200 * n, 0).is_ok()
        };
        assert!(fits(Request::Exact(point, &saved, 45)));
        assert!(fits(Request::Reopen(Some(point))));
        assert!(!fits(Request::Reopen(None)));
    }

    #[test]
    fn payer_relay_window_keeps_the_original_refund_and_bounds_both_admission_clocks() {
        let w = payer_window(20, 80, 6, 24, 64, 4, 700).unwrap();
        assert_eq!(
            (w.registration_daa, w.register_before_daa, w.funding_admission_before_daa, w.custody_until_daa, w.max_metadata_fee),
            (20, 26, 44, 84, 700)
        );
        let w = payer_window(72, 80, 20, 18, 12, 4, 700).unwrap();
        assert_eq!((w.register_before_daa, w.funding_admission_before_daa, w.custody_until_daa), (80, 80, 84));
        assert!(payer_window(80, 80, 6, 24, 64, 4, 700).is_err());
        assert!(payer_window(20, 80, 6, 24, 63, 4, 700).is_err());
        assert!(payer_window(20, 80, 6, 24, 64, 4, u64::MAX).is_err());
        assert!(payer_window(20, u64::MAX - 3, 6, 24, u64::MAX, 4, 700).is_err());
    }

    fn at(n: u32) -> AcceptedOrigin {
        AcceptedOrigin {
            accepting_block: NativeHash64([9; 64]),
            carrier_block: NativeHash64([10; 64]),
            carrier_transaction: NativeHash64([n as u8; 64]),
            accepted_tx_ordinal: n,
            event_ordinal: 0,
            accepted_daa: 33,
            accepted_blue_score: 40,
        }
    }

    #[test]
    fn relay_archive_keeps_only_later_literal_carriers_on_the_same_clock() {
        let first = at(1);
        let later = at(2);
        let valid = checked_position(first, later, 33).unwrap();
        assert_eq!(valid.accepting_block.as_bytes(), later.accepting_block.0);
        assert_eq!(valid.transaction.as_bytes(), later.carrier_transaction.0);
        assert_eq!(valid.tx_ordinal, 2);
        for invalid in [
            first,
            AcceptedOrigin { carrier_transaction: first.carrier_transaction, ..later },
            AcceptedOrigin { accepted_tx_ordinal: 1, ..later },
            AcceptedOrigin { event_ordinal: 1, ..later },
            AcceptedOrigin { accepted_blue_score: 41, ..later },
            AcceptedOrigin { accepting_block: NativeHash64([22; 64]), ..later },
        ] {
            assert!(checked_position(first, invalid, 33).is_err());
        }
        assert!(checked_position(first, later, 32).is_err());
    }

    #[test]
    fn selected_r2_heap_retains_transactions_and_only_reuses_decode_scratch() {
        let mut room = Room { heap: 55, scratch: 0, bytes: 60, work: 70, units: 3 };
        room.reserve(20, 25, 40, 60, 1).unwrap();
        for (heap, scratch, bytes, work, units) in
            [(11, 0, 20, 10, 2), (10, 26, 20, 10, 2), (10, 1, 21, 10, 2), (10, 1, 20, 11, 2), (10, 1, 20, 10, 3)]
        {
            assert!(room.reserve(heap, scratch, bytes, work, units).is_err());
        }
        room.reserve(10, 1, 20, 10, 2).unwrap();
        assert_eq!((room.heap, room.scratch, room.bytes, room.work, room.units), (25, 25, 0, 0, 0));
    }

    #[test]
    fn selected_r2_counts_batched_receipts_separately_from_prior_spends() {
        let receipt = |origin: AcceptedOrigin| AcceptedMaterial { digest: Digest(origin.carrier_transaction.0), origin };
        let mut payload = vec![1, 0, 176];
        let operation = PositiveAssignmentNativeOperationV2::SettleAssignment {
            assignment: AssignmentId(Digest([4; 64])),
            case: Some(CaseId(Digest([5; 64]))),
            receipts: vec![receipt(at(1)), receipt(at(2))],
        };
        borsh::to_writer(&mut payload, &PositiveAssignmentNativeBodyV2 { version: 2, revision: 1, operation }).unwrap();
        let tx = Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
        let limits = AssignmentBodyLimitsV2 {
            max_body_bytes: 4096,
            max_layout_bytes: 4096,
            max_layout_entries: 1,
            max_settlement_receipts: 2,
            max_outer_signatures: 3,
            // Include the scanner's eight typed body slots and both material copies.
            max_decode_heap: (8 * std::mem::size_of::<PositiveAssignmentNativeBodyV2>()
                + 4 * std::mem::size_of::<AcceptedMaterial>()) as u64,
        };
        let schedule = AssignmentWorkScheduleV2 {
            version: 2,
            revision: 1,
            per_codec_step: 1,
            per_hash_byte: 1,
            per_signature: 1,
            per_element: 1,
            per_term: 1,
            per_io_byte: 1,
            per_control: 1,
        };
        let raw = &tx.payload[3..];
        let summary = scan_assignment_body_v2(raw, limits).unwrap();
        assert_eq!(summary.heap, limits.max_decode_heap);
        assert!(scan_assignment_body_v2(raw, AssignmentBodyLimitsV2 {
            max_decode_heap: summary.heap - 1, ..limits
        }).is_err());
        let mut room = Room { heap: summary.heap + 65536, scratch: 0, bytes: 4096, work: 8192, units: 2 };
        assert!(room.retain(&tx, limits, &schedule, true).is_err());
        room.retain(&tx, limits, &schedule, false).unwrap();
        assert_eq!(room.units, 0);
        assert!(room.retain(&tx, limits, &schedule, false).is_err());
    }
}
