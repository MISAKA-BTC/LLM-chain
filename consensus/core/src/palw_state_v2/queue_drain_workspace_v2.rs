//! The actual pre-object queue drain. Its key buffers precede the individually
//! admitted row writers; neither writer admission covers these earlier copies.
use super::*;

pub(in crate::palw_state_v2) fn reserve_consumed_queue_workspace_v2(
    builder: &mut TransitionBuilder<'_>,
) -> Result<(), PalwStateV2Error> {
    if !builder.native_writers_tracking_v1() {
        return Ok(());
    }
    let payouts = builder.state.pending_payouts.len().min(PALW_V2_MAX_PAYOUTS_PER_BLOCK);
    let settlements = builder.state.evm_settlements.len();
    let mut quote = native_writers::NativeWriteQuoteV1::new("pre-object consumed queue keys");
    quote.exact::<Hash64>(payouts as u64)?.exact::<u32>(settlements as u64)?;
    // The buffers are sequential, but this conservative phase sum stays in the
    // construction owner through ACK, journal consumption and output splitting.
    // Each row writer still admits its own mutations and journal slots.
    builder.admit_native_write_v1(quote)
}

fn keys<T>(count: usize) -> Result<Vec<T>, PalwStateV2Error> {
    let mut out = Vec::new();
    out.try_reserve_exact(count).map_err(|why| {
        PalwStateV2Error::NativeResource(crate::palw_native_resource_v1::NativeCoverageV1::unsupported::<Vec<T>>(
            "pre-object consumed queue keys",
            &why.to_string(),
        ))
    })?;
    Ok(out)
}

pub(in crate::palw_state_v2) fn drain_consumed_queues_v2(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
) -> Result<(), PalwStateV2Error> {
    reserve_consumed_queue_workspace_v2(builder)?;
    let count = builder.state.pending_payouts.len().min(PALW_V2_MAX_PAYOUTS_PER_BLOCK);
    let mut payouts = keys::<Hash64>(count)?;
    payouts.extend(builder.state.pending_payouts.keys().copied().take(PALW_V2_MAX_PAYOUTS_PER_BLOCK));
    for claim_id in payouts {
        let first = builder.entries.len();
        builder.write_payout(claim_id, None)?;
        // This exact validated coinbase prefix owns a physical cash deletion;
        // the queue may coalesce several claims and ordinary user funds.
        palw_claim_local_material_projection_v2::mark(
            builder,
            Hash64::default(),
            palw_claim_local_material_projection_v2::FamilyEventV2::ConsumedCashQueue(claim_id),
            first,
        )?;
    }
    // Dedicated checker fee/refund ACK reads only this exact consumed prefix;
    // principal refunds do not depend on an R engine being active.
    palw_source_verifier_economics_fold_v2::acknowledge_consumed_prefix(builder, ctx)?;
    palw_court_family_supplier_fold_v1::acknowledge_family_fee_payments_v1(builder, ctx)?;
    // ADR-0089 D6: the parent's list was consumed by THIS block's EVM step,
    // before this block can enqueue its own settlements. Preserve key order.
    let mut settlements = keys::<u32>(builder.state.evm_settlements.len())?;
    settlements.extend(builder.state.evm_settlements.keys().copied());
    for seq in settlements {
        builder.write_evm_settlement(seq, None)?;
    }
    Ok(())
}

/// Full journal replay only. A row's old value alone cannot distinguish a
/// deletion in the payable prefix from one in the unpaid tail. On disconnect
/// the parent is available only after undo, so both directions use it here.
/// The same key may be credited again *after* the drain in the same block.
pub(in crate::palw_state_v2) fn check_replayed_payouts(
    parent: &PalwChainStateV2,
    delta: &PalwStateDeltaV2,
) -> Result<(), PalwStateV2Error> {
    if !delta.entries.iter().rev().any(|entry| matches!(entry, PalwDeltaEntryV2::LastPoint { new: Some(_), .. })) {
        // A component journal without a point transition is not a block.
        return Ok(());
    }
    let mismatch = PalwStateV2Error::DeltaMismatch("payout journal differs from selected parent coinbase prefix");
    moe3_award::service_replay::check_parent_debit(parent, &delta.entries)?;
    let mut expected_count_change = None;
    let mut payable = parent.pending_payouts_iter().take(PALW_V2_MAX_PAYOUTS_PER_BLOCK).peekable();
    // drain_refunds transfers only the oldest parent rows before any
    // new order can reserve a refund. Only open the index on a transfer.
    let mut deferred = None;
    let mut moved = [Hash64::default(); PALW_V2_MAX_PAYOUTS_PER_BLOCK];
    let mut n = 0;
    let mut reserving = false;
    for (i, entry) in delta.entries.iter().enumerate() {
        match entry {
            PalwDeltaEntryV2::Payout { key, old: Some(row), new: None } => {
                if payable.next() != Some((key, row)) {
                    return Err(mismatch);
                }
            }
            PalwDeltaEntryV2::Payout { key, old, new: Some(row) } => {
                if payable.peek().is_some() || moved[..n].contains(key) {
                    return Err(mismatch);
                }
                if let Some(prior) = old
                    && key.as_byte_slice()[0] == PALW_STATE_V2_PANEL_PAYOUT_KEY_PREFIX
                    && (*key == palw_panel_payout_key_v1(&prior.payload) || *key == palw_panel_payout_key_v1(&row.payload))
                    && (prior.payload != row.payload || prior.amount >= row.amount)
                {
                    // Panel, BFT and fee reimbursements can share an
                    // address. Only a physical prefix drain reduces it.
                    return Err(mismatch);
                }
            }
            PalwDeltaEntryV2::Payout { old: None, new: None, .. } => return Err(mismatch),
            PalwDeltaEntryV2::KernelRouteRow { table: qf1_terminal_court::TABLE, key, old, new }
                if key.as_slice() == moe3_order::DEFERRED_COUNT =>
            {
                let before = refund_count(old.as_deref())?;
                let after = refund_count(new.as_deref())?;
                if expected_count_change.take() != Some(after - before) {
                    return Err(PalwStateV2Error::DeltaMismatch("funded refund count changed without its reservation"));
                }
            }
            PalwDeltaEntryV2::KernelRouteRow { table: qf1_terminal_court::TABLE, key, old, new }
                if key.starts_with(moe3_order::DEFERRED) =>
            {
                let bad = PalwStateV2Error::DeltaMismatch("deferred refund differs from its queued payment");
                let suffix = &key[moe3_order::DEFERRED.len()..];
                if expected_count_change.is_some() || suffix.len() != 8 + 64 {
                    return Err(bad);
                }
                let (bytes, change) = match (old, new) {
                    (Some(bytes), None) => (bytes, -1),
                    (None, Some(bytes)) => (bytes, 1),
                    _ => return Err(bad),
                };
                let txid = Hash64::from_slice(&suffix[8..]);
                let refund = palw_model_refund_payout_key_v1(&txid);
                let row: PalwPayoutV2 = borsh::from_slice(bytes).map_err(|_| bad.clone())?;
                if row.amount == 0 || parent.pending_payout(&refund).is_some() || moved[..n].contains(&refund) {
                    return Err(bad);
                }
                if change < 0 {
                    let first = deferred.get_or_insert_with(|| moe3_order::pending_refunds(parent).take(PALW_V2_MAX_PAYOUTS_PER_BLOCK));
                    let Some(((_, original), value)) = first.next() else { return Err(bad) };
                    if reserving || original != key || value != bytes {
                        return Err(bad);
                    }
                    moved[n] = refund;
                    n += 1;
                } else {
                    if suffix[..8] != delta.point.blue_score.to_be_bytes() {
                        return Err(bad);
                    }
                    reserving = true;
                }
                // A retirement transfers one immutable obligation immediately
                // into the queue. It is not a coinbase payout in this block.
                if change < 0 && !matches!(
                    delta.entries[..i].last(),
                    Some(PalwDeltaEntryV2::Payout { key, old: None, new: Some(queued) }) if *key == refund && *queued == row
                ) {
                    return Err(bad);
                }
                expected_count_change = Some(change);
            }
            _ => {}
        }
    }
    if expected_count_change.is_some() {
        return Err(PalwStateV2Error::DeltaMismatch("missing funded refund count update"));
    }
    if payable.next().is_some() {
        return Err(mismatch);
    }
    Ok(())
}

fn refund_count(bytes: Option<&[u8]>) -> Result<i64, PalwStateV2Error> {
    // Zero is represented by deleting the counter, as in the snapshot reader.
    let Some(bytes) = bytes else { return Ok(0) };
    borsh::from_slice::<u32>(bytes)
        .ok()
        .filter(|count| *count > 0 && *count as usize <= PALW_V2_MAX_PENDING_PAYOUTS)
        .map(i64::from)
        .ok_or(PalwStateV2Error::DeltaMismatch("invalid funded refund count"))
}
