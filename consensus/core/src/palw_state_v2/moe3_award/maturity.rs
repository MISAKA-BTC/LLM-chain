//! Selected-state maturity sweep. The processor enables it only at the
//! separately pinned G05 boundary and commits PALW, UTXO and MuHash together.
use super::super::qf1_terminal_court::deferred_award_contract;
use super::maturity_progress::*;
use super::maturity_receipt::*;
use super::*;
use crate::{
    muhash::MuHashExtensions,
    tx::{TransactionOutpoint, UtxoEntry},
    utxo::{
        utxo_diff::UtxoDiff,
        utxo_view::{UtxoView, UtxoViewComposition},
    },
};
use kaspa_muhash::MuHash;

/// A paired effect for the candidate-local UTXO journal. All intermediate
/// service/reserve outpoints are retained in purpose records; only the final
/// remainder is present in the committed set.
pub(in crate::palw_state_v2) struct DeferredSourceDebit {
    input: TransactionOutpoint,
    entry: UtxoEntry,
    remainder: Option<(TransactionOutpoint, UtxoEntry)>,
}
impl DeferredSourceDebit {
    pub(super) fn from_custody(
        input: TransactionOutpoint,
        entry: UtxoEntry,
        remainder: Option<(TransactionOutpoint, UtxoEntry)>,
    ) -> Self {
        Self { input, entry, remainder }
    }
    pub(in crate::palw_state_v2) fn stage(
        self,
        base: &impl UtxoView,
        diff: &mut UtxoDiff,
        multiset: &mut MuHash,
    ) -> Result<(), PalwStateV2Error> {
        let bad = PalwStateV2Error::DeltaMismatch;
        if base.compose(&*diff).get(&self.input).as_ref() != Some(&self.entry) {
            return Err(bad("maturity input changed after source accounting"));
        }
        if let Some((outpoint, _)) = &self.remainder {
            if *outpoint == self.input
                || base.get(outpoint).is_some()
                || diff.add.contains_key(outpoint)
                || diff.remove.contains_key(outpoint)
            {
                return Err(bad("maturity remainder collides with an existing candidate outpoint"));
            }
        }
        let mut step = UtxoDiff::default();
        step.remove_utxo(&self.input, &self.entry).map_err(|_| bad("invalid maturity input diff"))?;
        if let Some((outpoint, entry)) = &self.remainder {
            step.add_utxo(*outpoint, entry.clone()).map_err(|_| bad("invalid maturity remainder diff"))?;
        }
        // UtxoDiff performs its error checks before the first mutation.
        diff.with_diff_in_place(&step).map_err(|_| bad("maturity UTXO diff cannot be composed"))?;
        multiset.remove_utxo(&self.input, &self.entry);
        if let Some((outpoint, entry)) = &self.remainder {
            multiset.add_utxo(outpoint, entry);
        }
        Ok(())
    }
}

/// Parse the nested source reservation before its Borsh vectors/maps can
/// allocate. A valid deferred source has one model (checked_source's existing
/// rule). Include allocation resolution's concrete temporary trees.
fn source_workspace(raw: &[u8]) -> Result<usize, &'static str> {
    use crate::palw_model_market_v1::moe3::{ModelBudget, reservation::SourceReservation};
    use crate::palw_native_resource_v1::typed::BTreeNodeEnvelopeV1;
    use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1};
    use std::collections::BTreeMap;
    let n = raw.get(345..349).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes).ok_or("missing custody source vector length")?
        as usize;
    let end = 349usize.checked_add(n).ok_or("custody source vector end overflows")?;
    let source = raw.get(349..end).ok_or("custody source vector exceeds frame")?;
    let weights = source.get(152..156).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes).ok_or("missing source model count")?;
    if weights != 1 {
        return Err("deferred source must retain exactly one original model");
    }
    type SourceWire = (Hash64, Hash64, u128, u64, Vec<(Hash64, u128)>, Option<BTreeMap<(u8, Hash64), u128>>);
    let mut reader = NativeWireReaderV1::new(source, source.len() as u64);
    let shape = SourceWire::scan_native_wire_v1(&mut reader).map_err(|_| "invalid nested maturity source codec")?;
    if reader.remaining() != 0 {
        return Err("maturity source codec has trailing bytes");
    }
    let heap = usize::try_from(shape.heap).map_err(|_| "maturity source heap overflows")?;
    let model_trees = 3 * std::mem::size_of::<BTreeNodeEnvelopeV1<Hash64, u128>>()
        + std::mem::size_of::<BTreeNodeEnvelopeV1<Hash64, ModelBudget>>()
        + 2 * std::mem::size_of::<(std::cmp::Reverse<u128>, Hash64)>();
    heap.checked_add(model_trees)
        .and_then(|n| n.checked_add(std::mem::size_of::<BTreeNodeEnvelopeV1<Hash64, SourceReservation>>()))
        .ok_or("maturity source resolution workspace overflows")
}

fn checked_charge(
    parent: &PalwChainStateV2,
    current: &PalwChainStateV2,
    claim: Hash64,
    budget: DeferredMaturityBudget,
) -> Result<DeferredMaturityCharge, &'static str> {
    let parent_route = parent.kernel_route.as_ref().ok_or("missing maturity charge parent")?;
    let terms = deferred_award_contract(parent_route, claim).ok_or("missing maturity charge contract")?;
    let (_, visits, search_max) = budget.bounds(terms.economic_depth)?;
    let mature_max = MaturityReceipt::max_bytes(terms.economic_depth)?;
    if mature_max > budget.max_custody_bytes {
        return Err("maturity receipt exceeds pinned custody storage");
    }
    let mature_max = if parent.gc2_original_source(claim).map_err(|_| "invalid maturity charge Original")?.is_some() {
        budget.max_custody_bytes
    } else {
        mature_max
    };
    let mut custody_bytes = 0usize;
    let mut decoded_heap = 0usize;
    let mut progress_read_bytes = 0usize;
    for state in [parent, current] {
        let route = state.kernel_route.as_ref().ok_or("missing maturity charge state")?;
        for key in [
            row(b'L', claim.as_byte_slice()),
            row(b'r', claim.as_byte_slice()),
            row(b'U', claim.as_byte_slice()),
            claim_key(MATURE, claim),
            debit_key(claim, 0),
            debit_key(claim, 1),
            debit_key(claim, 2),
            claim_key(TERMINAL, claim),
            claim_key(PRICE, claim),
            claim_key(super::worker_forfeiture::RECEIPT, claim),
            super::worker_forfeiture::TOTAL_D.to_vec(),
            super::super::qf1_terminal_court::key(b'F', claim.as_byte_slice()),
        ] {
            if let Some(raw) = route.aux.get(&(TABLE, key.clone())) {
                if raw.len() > budget.max_custody_bytes {
                    return Err("maturity custody record exceeds its byte bound");
                }
                custody_bytes = custody_bytes.checked_add(raw.len()).ok_or("maturity custody read charge overflows")?;
                use crate::palw_native_resource_v1::NativeWireReaderV1;
                let mut reader = NativeWireReaderV1::new(raw.as_slice(), raw.len() as u64);
                let shape = super::super::qf1_terminal_court::scan_row(&key, &mut reader)
                    .map_err(|_| "invalid maturity source codec during preflight")?;
                if reader.remaining() != 0 {
                    return Err("maturity source codec has trailing bytes");
                }
                let heap = usize::try_from(shape.heap).map_err(|_| "maturity typed heap does not fit native size")?;
                let header = std::mem::size_of::<LockedAward>()
                    .max(std::mem::size_of::<MaturityReceipt>())
                    .max(std::mem::size_of::<AwardReceipt>())
                    .max(std::mem::size_of::<DebitReceipt>());
                decoded_heap = decoded_heap
                    .checked_add(heap)
                    .and_then(|n| n.checked_add(header))
                    .ok_or("maturity decoded heap charge overflows")?;
                if key == row(b'L', claim.as_byte_slice()) {
                    decoded_heap =
                        decoded_heap.checked_add(source_workspace(raw)?).ok_or("maturity source workspace charge overflows")?;
                }
            }
        }
        let (authority_bytes, consumption_bytes) = super::super::gc2_original_receipt::forfeiture_sweep_preflight(route, claim)
            .map_err(|_| "invalid GC2 forfeiture authority or consumption preflight")?;
        custody_bytes = custody_bytes
            .checked_add(consumption_bytes)
            .and_then(|n| n.checked_add(authority_bytes))
            .ok_or("GC2 forfeiture authority read charge overflows")?;
        if authority_bytes > 0 {
            // Fixed authentication rows have no dynamic heap. A public
            // contract additionally retains its exact bounded activation row.
            let authority_bound = super::super::gc2_original_receipt::authorization_read_bound(route)
                .map_err(|_| "invalid public GC2 authority read bound")?;
            let fixed = std::mem::size_of::<super::super::gc2_original_receipt::Gc2ForfeitureAuthorization>()
                + std::mem::size_of::<super::super::gc2_original_receipt::OriginalSource>()
                + consumption_bytes
                + 2 * authority_bound;
            decoded_heap = decoded_heap.checked_add(fixed).ok_or("GC2 forfeiture native preflight overflows")?;
        }
        if let Some(raw) = route.aux.get(&(TABLE, MaturitySearch::key(claim))) {
            if raw.len() > search_max {
                return Err("maturity progress exceeds its original depth bound");
            }
            progress_read_bytes = progress_read_bytes.checked_add(raw.len()).ok_or("maturity progress read charge overflows")?;
        }
    }
    // Both the persistent candidate set and final receipt can coexist until
    // this candidate commits. Include debit/terminal/price writes and copied
    // custody input; callers also charge their standard row-journal overhead.
    use super::super::qf1_terminal_court::EconomicAnchorRow;
    use crate::palw_native_resource_v1::typed::BTreeNodeEnvelopeV1;
    let depth = usize::try_from(terms.economic_depth).map_err(|_| "maturity native depth overflows")?;
    let anchor_unit = 6 * std::mem::size_of::<EconomicAnchorRow>()
        + 6 * std::mem::size_of::<BTreeNodeEnvelopeV1<Hash64, ()>>()
        + 2 * std::mem::size_of::<BTreeNodeEnvelopeV1<u64, ()>>();
    // Six simultaneous decoded custody/receipt views cover the selected
    // opening, final gate, nomination, quote and final invariant check.
    // Serialized write buffers and typed candidate sets are separate terms.
    let keep_bytes = decoded_heap
        .checked_mul(6)
        .and_then(|n| n.checked_add(depth.checked_mul(anchor_unit)?))
        .and_then(|n| n.checked_add(progress_read_bytes))
        .and_then(|n| n.checked_add(search_max))
        .and_then(|n| n.checked_add(mature_max))
        .and_then(|n| n.checked_add(6 * std::mem::size_of::<DebitReceipt>() + 2 * DEBIT_MAX_BYTES + TERMINAL_BYTES + PRICE_BYTES + 64))
        .and_then(|n| {
            n.checked_add(
                6 * std::mem::size_of::<super::worker_forfeiture::ForfeitureReceipt>()
                    + 2 * super::worker_forfeiture::RECEIPT_MAX_BYTES
                    + 2 * 16,
            )
        })
        .ok_or("maturity keep-memory charge overflows")?;
    Ok(DeferredMaturityCharge {
        anchor_visits: visits,
        custody_bytes,
        progress_read_bytes,
        progress_write_bytes: search_max,
        keep_bytes,
    })
}

/// GC2 is fixed by the original admission, not the current activation clock.
/// The existing preflight already charges this bounded source/profile read set.
/// New signed contracts require the separately verified selected-work proof.
/// Previously issued legacy contracts retain their original maturity path.
pub(super) fn gc2_maturity_pending(
    parent: &PalwChainStateV2,
    current: &PalwChainStateV2,
    claim: Hash64,
) -> Result<bool, &'static str> {
    Ok(original_maturity_source(parent, current, claim)?.is_some())
}

fn original_maturity_source(
    parent: &PalwChainStateV2,
    current: &PalwChainStateV2,
    claim: Hash64,
) -> Result<Option<super::super::gc2_original_receipt::OriginalSource>, &'static str> {
    let source = parent.gc2_original_source(claim).map_err(|_| "invalid original GC2 maturity source")?;
    let current_source = current.gc2_original_source(claim).map_err(|_| "invalid current GC2 maturity source")?;
    if source != current_source {
        return Err("GC2 maturity source changed within the candidate");
    }
    Ok(source)
}

/// Called once, after all Court/frontier changes and before either commitment.
/// A None result can still contain deterministic cursor/search/PALW writes.
/// Any error discards the enclosing candidate's PALW and UTXO journals.
#[cfg(test)]
pub(in crate::palw_state_v2) fn advance_deferred_maturity(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    selected_parent: Hash64,
    candidate: Hash64,
    genesis: Hash64,
    budget: DeferredMaturityBudget,
    charge: impl FnMut(DeferredMaturityCharge) -> Result<(), PalwStateV2Error>,
    ancestry: impl FnMut(Hash64, Hash64) -> Result<bool, &'static str>,
    composed: &impl UtxoView,
) -> Result<Option<DeferredSourceDebit>, PalwStateV2Error> {
    advance_deferred_maturity_with_gc2(
        builder,
        parent,
        selected_parent,
        candidate,
        genesis,
        budget,
        charge,
        ancestry,
        composed,
        |_| {
            Ok(super::gc2_confirmation::Gc2ConfirmationOutcomeV1::Pending(
                super::gc2_confirmation::Gc2ConfirmationPendingV1::BoundedPositiveWitnessBelowThreshold,
            ))
        },
    )
}

pub(in crate::palw_state_v2) fn advance_deferred_maturity_with_gc2(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    selected_parent: Hash64,
    candidate: Hash64,
    genesis: Hash64,
    budget: DeferredMaturityBudget,
    mut charge: impl FnMut(DeferredMaturityCharge) -> Result<(), PalwStateV2Error>,
    mut ancestry: impl FnMut(Hash64, Hash64) -> Result<bool, &'static str>,
    composed: &impl UtxoView,
    mut confirmation: impl FnMut(
        &super::gc2_confirmation::Gc2ConfirmationRequestV1<'_>,
    ) -> std::io::Result<super::gc2_confirmation::Gc2ConfirmationOutcomeV1>,
) -> Result<Option<DeferredSourceDebit>, PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    let point = builder.state.last_point().copied().ok_or(bad("missing candidate maturity point"))?;
    if point.block != candidate || candidate == selected_parent || parent.last_point().is_none_or(|p| p.block != selected_parent) {
        return Err(bad("maturity sweep differs from selected candidate edge"));
    }
    // Includes GC2 source/profile/slot keys (maximum 137 bytes) and the
    // absence-only OriginalOpening reverse lookup (89 bytes, no value decode).
    // Reserve bounded key workspace before constructing preflight arrays.
    builder.native_reservation.grow_v1((32 * 160 * std::mem::size_of::<u8>()) as u64).map_err(PalwStateV2Error::NativeResource)?;
    let Some(claim) = next_claim(parent).map_err(bad)? else { return Ok(None) };
    let cost = checked_charge(parent, &builder.state, claim, budget).map_err(bad)?;
    charge(cost)?;
    let workspace = u64::try_from(cost.keep_bytes).map_err(|_| bad("maturity native workspace overflows"))?;
    builder.native_reservation.grow_v1(workspace).map_err(PalwStateV2Error::NativeResource)?;
    let (locked, receipt, depth, visits, search_max) = selected_contract(parent, claim, budget).map_err(bad)?;
    builder.write_kernel_row_encoded_v1(TABLE, CURSOR, Some(&claim))?;
    let route = parent.kernel_route.as_ref().ok_or(bad("missing maturity opening parent"))?;
    let funding = parent.moe3_issued_funding(claim).ok_or(bad("missing maturity source funding"))?;
    let opening = custody_opening(route, claim, &locked, &receipt, &funding).map_err(bad)?;
    match super::worker_forfeiture_fold::advance(
        builder,
        parent,
        selected_parent,
        candidate,
        genesis,
        claim,
        &locked,
        &receipt,
        &funding,
        composed,
        &mut ancestry,
    )? {
        super::worker_forfeiture_fold::ForfeitureOutcome::Closed(effect) => return Ok(effect),
        super::worker_forfeiture_fold::ForfeitureOutcome::NotApplicable => {}
    }
    // A separately authorized D-only loss remains actionable before this gate.
    // No service queue, market reserve, POSITION or expiry debit is unlocked by
    // an incomplete GC2 confirmation context, even after own Gate C is present.
    let original = original_maturity_source(parent, &builder.state, claim).map_err(bad)?;
    if original.as_ref().is_some_and(|source| !crate::palw_gc2::registration::funds_court_fault(source.version)) {
        return Ok(None);
    }
    if receipt.market_terminal.is_some() || !builder.state.qf1_v5_release_court_ready(claim, point.daa_score).map_err(bad)? {
        return Ok(None);
    }
    let prior_maturity = opening.maturity;
    let is_gc2 = original.is_some();
    let issued_gc2 = prior_maturity.as_ref().is_some_and(|row| row.version == 2);
    let proof = if is_gc2 && !issued_gc2 {
        use super::gc2_confirmation::{Gc2ConfirmationOpeningV1, Gc2ConfirmationOutcomeV1, prepare_gc2_confirmation_v1};
        let native_error = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::NotFound | std::io::ErrorKind::OutOfMemory => {
                PalwStateV2Error::NativeContextUnavailable(
                    crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
                )
            }
            _ => bad("invalid selected GC2 confirmation evidence"),
        };
        let request = match prepare_gc2_confirmation_v1(parent, &builder.state, search_max, claim, point, budget.max_custody_bytes)
            .map_err(native_error)?
        {
            Gc2ConfirmationOpeningV1::Prepared(request) => request,
            Gc2ConfirmationOpeningV1::Pending(_) => return Ok(None),
            Gc2ConfirmationOpeningV1::Legacy => return Err(bad("GC2 maturity source disappeared")),
        };
        match confirmation(&request).map_err(native_error)? {
            Gc2ConfirmationOutcomeV1::Pending(_) => return Ok(None),
            Gc2ConfirmationOutcomeV1::Progress(progress) => {
                let raw = borsh::to_vec(&progress).map_err(|_| bad("cannot encode GC2 confirmation progress"))?;
                if raw.len() > search_max {
                    return Err(bad("GC2 search exceeds the original progress allowance"));
                }
                let key = MaturitySearch::key(claim);
                if builder.state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key.clone()))) != Some(&raw) {
                    builder.write_kernel_row(TABLE, key, Some(raw))?;
                }
                return Ok(None);
            }
            Gc2ConfirmationOutcomeV1::Satisfied(proof) => {
                proof.check_candidate(parent, &builder.state, claim).map_err(native_error)?;
                if super::gc2_settlement::extent(proof.item_count()).is_none_or(|n| n > budget.max_custody_bytes) {
                    return Ok(None);
                }
                Some(proof)
            }
        }
    } else {
        None
    };
    let anchors = if is_gc2 {
        Vec::new()
    } else if let Some(maturity) = &prior_maturity {
        maturity.anchors.clone()
    } else {
        let search = match route.aux.get(&(TABLE, MaturitySearch::key(claim))) {
            Some(raw) => MaturitySearch::decode(raw, receipt.block, locked.policy, depth as u64, search_max).map_err(bad)?,
            None => MaturitySearch::new(receipt.block, locked.policy, depth as u64),
        };
        let search = advance_search(
            parent,
            &builder.state,
            selected_parent,
            candidate,
            claim,
            locked.award_blue,
            search,
            visits,
            &mut ancestry,
        )
        .map_err(bad)?;
        let encoded = borsh::to_vec(&search).map_err(|_| bad("cannot encode bounded maturity progress"))?;
        if builder.state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, MaturitySearch::key(claim)))) != Some(&encoded) {
            builder.write_kernel_row(TABLE, MaturitySearch::key(claim), Some(encoded))?;
        }
        search.anchors
    };
    if !is_gc2 && anchors.len() != depth {
        return Ok(None);
    }
    let close = parent.qf1_source_close(claim).ok_or(bad("missing maturity EXEC close"))?;
    let intake = parent.qf1_panel_intake(close, selected_parent).ok_or(bad("missing maturity EXEC intake"))?;
    let slot = super::paired_fill::unique_settlement_slot(claim, intake)?.ok_or(bad("missing maturity Original slot"))?;
    let Some(candidate_opening) = builder
        .state
        .settlement_candidate_with_evidence(
            parent,
            selected_parent,
            candidate,
            claim,
            slot,
            &anchors,
            depth,
            budget.max_custody_bytes,
            proof.as_ref(),
            issued_gc2,
            &mut ancestry,
        )
        .map_err(bad)?
    else {
        return Ok(None);
    };
    let (input, input_amount) = opening.current.ok_or(bad("pending mature source has no custody remainder"))?;
    let entry = composed.get(&input).ok_or(bad("maturity source is absent from composed UTXO"))?;
    if !entry.is_coinbase
        || entry.amount != input_amount
        || entry.script_public_key != deferred_source_script(genesis, candidate_opening.reference)
        || prior_maturity.as_ref().is_some_and(|m| m.funding_utxo_daa != entry.block_daa_score)
    {
        return Err(bad("maturity source differs from authenticated custody"));
    }
    let first = prior_maturity.is_none();
    let maturity = prior_maturity.unwrap_or_else(|| {
        let (frontier_blue, frontier) = if is_gc2 { (0, Hash64::default()) } else { parent.safe_frontier() };
        MaturityReceipt {
            version: if is_gc2 { 2 } else { 1 },
            award: receipt.block,
            subject: locked.subject,
            policy: locked.policy,
            matured_at: candidate,
            matured_daa: point.daa_score,
            funding_outpoint: funding.outpoint,
            funding_value: funding.output_value,
            funding_utxo_daa: entry.block_daa_score,
            source_daa: funding.source_daa,
            expiry_source: funding.expiry_close_slot.is_some(),
            close,
            slot,
            frontier_blue,
            frontier,
            anchors,
        }
    });
    let mut updated = receipt;
    let mut current = Some((input, input_amount));
    let mut debits = Vec::with_capacity(2);
    if first {
        let service =
            locked.service.iter().try_fold(0u64, |n, (_, amount)| n.checked_add(*amount)).ok_or(bad("maturity service overflow"))?;
        if service > 0 {
            let debit =
                DebitReceipt::new(0, claim, &maturity, candidate, point.daa_score, input, input_amount, service).map_err(bad)?;
            current = debit.remainder;
            debits.push(debit);
        }
        updated.bft_paid = locked.bft_service_planned;
    }
    let market_cash = updated.purchase.checked_add(updated.lp_cash).ok_or(bad("maturity market overflow"))?;
    let mut terminal = None;
    let mut quote = None;
    let mut price_attempt = false;
    if point.daa_score > updated.deadline {
        let kind = if funding.expiry_close_slot.is_some() { 2 } else { 3 };
        if kind == 2 {
            let (outpoint, amount) = current.ok_or(bad("missing original expiry allocation"))?;
            let debit =
                DebitReceipt::new(2, claim, &maturity, candidate, point.daa_score, outpoint, amount, market_cash).map_err(bad)?;
            current = debit.remainder;
            debits.push(debit);
        }
        updated.market_terminal = Some(candidate);
        updated.unallocated_cash = market_cash;
        terminal = Some(TerminalReceipt { version: 1, kind, at: candidate, daa: point.daa_score });
    } else if point.daa_score >= locked.market.offer.valid_from
        && builder.state.market_retry_authorized(claim, &updated, point.daa_score, builder.extras.current_protocol_cut)?
    {
        let last = parent
            .kernel_route
            .as_ref()
            .and_then(|r| r.aux.get(&(TABLE, claim_key(PRICE, claim))))
            .map(|raw| {
                if raw.len() != PRICE_BYTES {
                    return Err(bad("invalid maturity pricing clock"));
                }
                borsh::from_slice::<(Hash64, u64)>(raw).map_err(|_| bad("malformed maturity pricing clock"))
            })
            .transpose()?;
        if last.is_some_and(|(_, daa)| daa > point.daa_score) {
            return Err(bad("maturity pricing clock is in the future"));
        }
        if last.is_none_or(|(_, daa)| daa < point.daa_score) {
            price_attempt = true;
            let live = builder.state.read_moe3_market(updated.model)?.ok_or(bad("missing mature market"))?;
            let book = locked.market.checked_source(&updated).map_err(bad)?;
            let reservation = book.get(updated.source).ok_or(bad("missing mature source reservation"))?;
            if let Some(priced) = market_quote(reservation, &locked.market.offer, &locked.market.anchor, &live, true)? {
                if live.real_cash.checked_add(u128::from(market_cash)) != Some(priced.after.real_cash) {
                    return Err(bad("maturity quote reserve differs from source debit"));
                }
                builder
                    .state
                    .position_value::<u128>(&position(updated.model, updated.miner))?
                    .checked_add(priced.miner_atoms)
                    .ok_or(bad("maturity miner POSITION overflows"))?;
                let (outpoint, amount) = current.ok_or(bad("missing mature market allocation"))?;
                let debit =
                    DebitReceipt::new(1, claim, &maturity, candidate, point.daa_score, outpoint, amount, market_cash).map_err(bad)?;
                current = debit.remainder;
                debits.push(debit);
                terminal = Some(TerminalReceipt { version: 1, kind: 1, at: candidate, daa: point.daa_score });
                quote = Some(priced);
            }
        }
    }
    // Reject collisions even for an intermediate purpose outpoint which is
    // consumed again within this same atomic candidate.
    for debit in &debits {
        if let Some((outpoint, _)) = debit.remainder
            && (outpoint == input || composed.get(&outpoint).is_some())
        {
            return Err(bad("maturity intermediate remainder collides with UTXO"));
        }
    }
    if first {
        if let Some(proof) = &proof {
            let opening_route = builder.state.kernel_route.as_ref().ok_or(bad("missing GC2 issuance state"))?;
            let record = super::gc2_settlement::Record::issue(&maturity, claim, opening_route, &locked, &updated, &funding, proof)
                .map_err(bad)?;
            builder.write_kernel_row_encoded_v1(TABLE, &claim_key(MATURE, claim), Some(&record))?;
        } else {
            builder.write_kernel_row_encoded_v1(TABLE, &claim_key(MATURE, claim), Some(&maturity))?;
        }
        builder.write_kernel_row(TABLE, MaturitySearch::key(claim), None)?;
        for (payee, amount) in &locked.service {
            if *amount > 0 {
                builder.add_panel_payout(*payee, *amount)?;
            }
        }
    }
    if let Some(priced) = quote {
        install_market(builder, candidate, &mut updated, priced)?;
    }
    for debit in &debits {
        builder.write_kernel_row_encoded_v1(TABLE, &debit_key(claim, debit.kind), Some(debit))?;
        if debit.kind == 2 {
            let burn = market_expiry::MarketBurn {
                claim,
                outpoint: debit.input,
                reference: candidate_opening.reference,
                input_sompi: debit.input_amount,
                burned_sompi: debit.debit,
                deadline: updated.deadline,
                source_daa: funding.source_daa,
            };
            let total = builder
                .state
                .moe3_total_market_burn()?
                .checked_add(u128::from(debit.debit))
                .ok_or(bad("maturity burn total overflows"))?;
            builder.write_kernel_row_encoded_v1(TABLE, market_expiry::TOTAL, Some(&total))?;
            builder.write_kernel_row_encoded_v1(TABLE, &claim_key(market_expiry::BURN, claim), Some(&(candidate, burn)))?;
        }
    }
    if let Some(terminal) = terminal {
        builder.write_kernel_row_encoded_v1(TABLE, &claim_key(TERMINAL, claim), Some(&terminal))?;
    }
    if price_attempt {
        builder.write_kernel_row_encoded_v1(TABLE, &claim_key(PRICE, claim), Some(&(candidate, point.daa_score)))?;
    }
    updated.check_conservation().map_err(bad)?;
    builder.write_kernel_row_encoded_v1(TABLE, &row(b'r', claim.as_byte_slice()), Some(&updated))?;
    let final_opening = custody_opening(
        builder.state.kernel_route.as_ref().ok_or(bad("missing mature candidate ledger"))?,
        claim,
        &locked,
        &updated,
        &funding,
    )
    .map_err(bad)?;
    if final_opening.current != current {
        return Err(bad("maturity planned remainder differs from receipts"));
    }
    super::exec_credit::issue_on_first_maturity(builder, parent, claim, &updated, &final_opening)?;
    if debits.is_empty() {
        return Ok(None);
    }
    let remainder = current.map(|(outpoint, amount)| {
        (outpoint, UtxoEntry::new(amount, entry.script_public_key.clone(), entry.block_daa_score, entry.is_coinbase))
    });
    Ok(Some(DeferredSourceDebit { input, entry, remainder }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::ScriptPublicKey;
    use crate::utxo::utxo_collection::UtxoCollection;

    #[test]
    fn partial_source_debit_is_atomic_and_preserves_actual_utxo_attributes() {
        let h = Hash64::from_u64_word;
        let source = TransactionOutpoint::new(h(1), 0);
        let target = TransactionOutpoint::new(h(2), 0);
        let original = UtxoEntry::new(107, ScriptPublicKey::default(), 19, true);
        let retained = UtxoEntry::new(12, original.script_public_key.clone(), 19, true);
        let mut base = UtxoCollection::default();
        base.insert(source, original.clone());
        let mut hash = MuHash::from_utxo(&source, &original);
        let before = hash.clone().finalize();
        let mut diff = UtxoDiff::default();
        let effect = || DeferredSourceDebit { input: source, entry: original.clone(), remainder: Some((target, retained.clone())) };
        let mut collision = base.clone();
        collision.insert(target, retained.clone());
        assert!(effect().stage(&collision, &mut diff, &mut hash).is_err());
        assert_eq!(before, hash.clone().finalize());
        assert_eq!(diff, UtxoDiff::default());
        effect().stage(&base, &mut diff, &mut hash).unwrap();
        assert_eq!((&base).compose(&diff).get(&target), Some(retained.clone()));
        assert_eq!(hash.clone().finalize(), MuHash::from_utxo(&target, &retained).finalize());
        assert!(effect().stage(&base, &mut diff, &mut hash).is_err());
        assert_eq!(diff.with_diff(&diff.as_reversed()).unwrap(), UtxoDiff::default());
    }
}
