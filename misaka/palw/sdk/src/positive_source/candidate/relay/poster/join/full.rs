//! Probe a selected terminal J debit. Never derive a payment or an
//! entitlement from a disappeared coin, a nominal quote, or a later tip.
mod lines;
use super::*;
use kaspa_consensus_core::{
    palw_positive_assignment_funds_v2::assignment_tx_precedes_v2,
    palw_positive_relay_signature_v2::{assignment_full_request_v2, assignment_relay_payload_v2},
};

pub struct AssignmentJoinFull {
    pub debit: TransactionOutpoint,
    pub at: AcceptedOrigin,
    pub ordered_carrier_index: Option<u32>,
    pub worker: Hash64,
    pub admission: AcceptedMaterial,
    pub services: Vec<(AcceptedMaterial, u64)>,
    pub fee_refund: u64,
    pub capital_refund: u64,
    pub surplus_refund: u64,
    pub returned: u64,
    pub external_fee: u64,
    /// Script checks are per input, including multiple inputs of one owner.
    /// The same-block reservations are not reconstructed by this reader.
    pub sponsor_inputs: usize,
    pub registered_sponsor_inputs: usize,
    /// Available only after verifying the original selected Open
    /// against its accepted op8 carrier and the committed frame.
    pub original_refund_before_daa: Option<u64>,
    pub metadata_check_window: Option<(u64, u64)>,
    pub within_original_refund_window: Option<bool>,
    pub within_relay_service_window: bool,
}

// RFC-0010 §11.4: the reserved inclusion window is finite. A delayed
// debit in the fixed terminal slot remains an observable payment, not
// evidence of on-time service or authority to make a fresh payment.
fn payment_timing(start: u64, end: Option<u64>, covered: u64, margin: u64, at: u64) -> io::Result<(Option<bool>, bool)> {
    let service_end = covered.checked_sub(margin).ok_or_else(missing)?;
    if at < start || service_end <= start || end.is_some_and(|e| e <= start || e > service_end) {
        return Err(missing());
    }
    Ok((end.map(|e| at < e), at < service_end))
}

#[test]
fn join_full_late_fixed_slot_keeps_the_payment_distinct_from_timely_inclusion() {
    let check = |at, end| payment_timing(30, end, 50, 5, at);
    assert!(check(29, Some(40)).is_err());
    assert_eq!(check(30, Some(40)).unwrap(), (Some(true), true));
    assert_eq!(check(40, Some(40)).unwrap(), (Some(false), true));
    assert_eq!(check(45, Some(40)).unwrap(), (Some(false), false));
    assert_eq!(check(51, None).unwrap(), (None, false));
    assert!(check(31, Some(46)).is_err());
    assert!(payment_timing(30, None, 10, 11, 45).is_err());
}

pub(super) fn funding(
    view: &PalwStateCarriageVerifiedV1,
    f: &AssignmentProverFundingRow,
) -> io::Result<Box<AssignmentProverFundingRow>> {
    let key = NativeRowKey::AssignmentProverFunding { assignment: f.assignment, prover: f.consent.prover };
    let rows = PositiveRowsV2::new(&view.state);
    let Some(NativeRowBody::AssignmentProverFunding(row)) = rows.read(key).map_err(|_| missing())?.map(|r| r.body) else {
        return Err(missing());
    };
    row.validate_shape().map_err(|_| missing())?;
    Ok(Box::new(row))
}

// Prefer frame zero even on unused, fully paid or retired accounts.
// Only an absent first page or pre-view operator may use the older C path.
pub(super) async fn original_open(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    view: &PalwStateCarriageVerifiedV1,
    a: &PositiveAssignmentRowsV2,
) -> io::Result<Option<open::Original>> {
    let rows = PositiveRowsV2::new(&view.state);
    let key = NativeRowKey::AssignmentJournalFrame { assignment: a.assignment.id(), ordinal: 0 };
    let Some(NativeRowBody::AssignmentJournalFrame(frame)) = rows.read(key).map_err(|_| missing())?.map(|r| r.body) else {
        return Err(missing());
    };
    let bytes = match Box::pin(open::selected(client, params, publication, &frame)).await? {
        Some(raw) => raw,
        None => match Box::pin(case_open(client, params, publication, a)).await? {
            Some(raw) => raw,
            None => return Ok(None),
        },
    };
    Box::pin(open::accepted(client, params, publication, &a.assignment, &frame, Some(&bytes), |_| true)).await
}

async fn case_open(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    a: &PositiveAssignmentRowsV2,
) -> io::Result<Option<Vec<u8>>> {
    use crate::positive_source::{Hold, NextQuery, selected_next_source_payment, selected_relay_inputs};
    let Some(used) = a.use_row.as_ref() else { return Ok(None) };
    let query = NextQuery { selected_parent: publication.selected_block(), result: Hash64::from_bytes(used.result.0.0) };
    let next = match Box::pin(selected_next_source_payment(client, params.genesis.hash, query)).await {
        Ok(next) => next,
        Err(e) if matches!(e.kind(), io::ErrorKind::Other | io::ErrorKind::Unsupported | io::ErrorKind::NotFound) => return Ok(None),
        Err(_) => return Err(missing()),
    };
    let report = match next.status {
        Ok(Some(report)) => report,
        Err(Hold::Mismatch | Hold::Changed | Hold::OutOfRange) => return Err(missing()),
        Ok(None) | Err(_) => return Ok(None),
    };
    let selected = report.status.as_ref().map_err(|_| missing())?;
    if Some(selected.generation) != publication.virtual_generation()
        || Some(selected.import_epoch) != publication.import_epoch()
        || selected.case.as_bytes() != used.case.0.0
        || selected.assignment.as_bytes() != a.assignment.id().0.0
    {
        return Err(missing());
    }
    // Once an old projection did supply a selected unpaid item, require
    // its complete matching original. A changed page cannot erase it.
    let input = Box::pin(selected_relay_inputs(client, &report, None)).await.map_err(|_| missing())?;
    if input.assignment != a.assignment || input.case.result != used.result || input.case.case != used.case {
        return Err(missing());
    }
    Ok(Some(input.open_raw))
}

fn payments(
    tx: &Transaction,
    entries: &[UtxoEntry],
    owner: Hash64,
    worker: Hash64,
    services: &[(AcceptedMaterial, u64)],
    returned: u64,
) -> io::Result<u64> {
    let total = entries.iter().try_fold(0u64, |sum, entry| sum.checked_add(entry.amount)).ok_or_else(missing)?;
    if total > MAX_SOMPI || tx.inputs.len() != entries.len() || services.len() > 2 {
        return Err(missing());
    }
    let locked = entries.first().ok_or_else(missing)?.amount;
    let mut left = locked;
    for (i, (_, n)) in services.iter().enumerate() {
        if !output_matches(tx, point(tx, i as u32), worker, *n) {
            return Err(missing());
        }
        left = left.checked_sub(*n).ok_or_else(missing)?;
    }
    let mut first_change = services.len();
    if left != returned {
        return Err(missing());
    }
    if returned != 0 {
        if !output_matches(tx, point(tx, first_change as u32), owner, returned) {
            return Err(missing());
        }
        first_change += 1;
    }
    tx.outputs[first_change..]
        .iter()
        .try_fold(total - locked, |fee, o| fee.checked_sub(o.value).filter(|_| o.value > 0))
        .ok_or_else(missing)
}

pub(super) async fn check(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    latest: &PalwStateCarriageVerifiedV1,
    a: &PositiveAssignmentRowsV2,
    f: &AssignmentProverFundingRow,
    admission: AcceptedMaterial,
    event: AcceptedMaterial,
) -> io::Result<(Vec<AssignmentSettlementRow>, AssignmentJoinFull)> {
    let at = event.origin;
    let accepting = Hash64::from_bytes(at.accepting_block.0);
    let open = Box::pin(original_open(client, params, publication, latest, a)).await?;
    let end = open.map(|o| o.relay.refund_before_daa());
    let (before, header) = Box::pin(registration::checkpoint(client, params, accepting)).await?;
    if at.accepted_daa != header.daa_score || at.accepted_blue_score != header.blue_score {
        return Err(missing());
    }
    let old = funding(&before, f)?;
    let established = Box::new(journal(&before, f.assignment)?);
    if established.assignment != a.assignment || established.use_row != a.use_row || established.journal != a.journal {
        return Err(missing());
    }
    let checked = Box::pin(partial::check(client, params, publication, &before, &established, &old, admission, open)).await?;
    let prior = checked.lines;
    // Do not let a prior payment disappear or change in the selected
    // projection after Full. The original carriers were opened above.
    let selected = partial::lines(latest, a, f, admission)?;
    if selected.personal != prior || selected.poster != checked.poster {
        return Err(missing());
    }
    for group in prior
        .chunk_by(|left, right| left.origin == right.origin)
        .chain(checked.poster.chunk_by(|left, right| left.origin == right.origin))
    {
        partial::tail::retained(&before, latest, group, true)?;
    }
    let lines = lines::collect(&before, latest, &established, &old, f, admission, &prior, event)?;
    let returned = lines.refunds.into_iter().try_fold(0u64, u64::checked_add).ok_or_else(missing)?;
    let funding_point = old.current_outpoint.ok_or_else(missing)?;
    let debit = native_assignment_outpoint_v2(funding_point);
    let created = old.last_settlement.map_or(old.funding_origin, |m| m.origin);
    let owner = kaspa_hashes::blake2b_512_address_payload(&old.payer_key);
    let worker = kaspa_hashes::blake2b_512_address_payload(&a.assignment.worker_key);
    let locked = old.remaining().map_err(|_| missing())?;
    let metadata_check_window = open
        .map(|o| {
            relay_history::check_period(
                o.relay.refund_before_daa(),
                o.refund_window_daa,
                o.check_window_daa,
                a.assignment.source_consent.budget.retention_until,
                admission.origin.accepted_daa,
                prior
                    .iter()
                    .map(|s| s.receipt)
                    .chain(lines.services.iter().map(|(r, _)| *r))
                    .filter(|r| *r != admission)
                    .map(|r| r.origin.accepted_daa),
            )
        })
        .transpose()?;
    let (auth, c) = match checked.current {
        Some(pair) => pair,
        None => Box::pin(relay_history::read(client, params, publication, &before, &a.assignment, &old, funding_point, end)).await?,
    };
    relay_history::retained(latest, &auth, &c, true)?;
    // A collected predecessor was already opened at its actual debit.
    // Check any surviving rollback copies, including an intermediate R2.
    let mut retained = Vec::with_capacity(checked.spent.len());
    for (previous, custody) in &checked.spent {
        let present = relay_history::retained(&before, previous, custody, false)?;
        let still_present = relay_history::retained(latest, previous, custody, false)?;
        if !present && still_present {
            return Err(missing());
        }
        retained.push((present, still_present));
    }
    let (within_original_refund_window, within_relay_service_window) = payment_timing(
        a.assignment.source_consent.budget.retention_until,
        end,
        c.covered_until_daa(&auth),
        auth.policy.rollback_margin_daa,
        at.accepted_daa,
    )?;
    if auth.terms.expected_amount != locked
        || auth.terms.funding_outpoint != funding_point
        || c.binding.is_none_or(|b| b.origin != created || b.predecessor != prior.last().map(|s| s.debit))
        || !assignment_tx_precedes_v2(created, at)
    {
        return Err(missing());
    }
    let template = signature_template(&auth.terms, &old.payer_key)?;
    let (pin, slot) = position(publication, at)?;
    let scope = Some(InputScope::HistoricalCase((assignment_relay_payload_v2(f.assignment).len() - 3) as u64));
    let (_, ordered_carrier_index, (external_fee, sponsor_inputs, registered_sponsor_inputs)) =
        Box::pin(accepted_with_scope(client, params, pin, &slot, scope, |source, tx, entries| {
            let first = entries.first().ok_or_else(missing)?;
            if source.as_bytes() != at.carrier_block.0
                || assignment_full_request_v2(tx) != Some(f.assignment)
                || tx.inputs.first().is_none_or(|i| i.previous_outpoint != debit)
                || first.amount != locked
                || first.is_coinbase
                || first.block_daa_score != created.accepted_daa
                || p2pkh_mldsa87_payload(&first.script_public_key) != Some(owner)
                || tx.inputs[0].signature_script != template.unlock_script(&c.relay_signature).map_err(|_| missing())?
            {
                return Err(missing());
            }
            template.verify_spend_signature(tx, first, &c.relay_signature).map_err(|_| missing())?;
            before.state.check_assignment_debit_points_v2(tx, None).map_err(|_| missing())?;
            let fee = payments(tx, &entries, owner, worker, &lines.services, returned)?;
            let (count, registered) =
                sponsor::verify(params, Some(&before), at.accepted_daa, tx, entries, sponsor::Inputs::BoundRelay)?;
            Ok((fee, count, registered))
        }))
        .await?;
    drop(before);
    if latest.parent == accepting {
        continuity::across_join(&established.funding, &a.funding, at)?;
        if latest.parent_daa != at.accepted_daa {
            return Err(missing());
        }
    } else {
        let after = Box::pin(registration::after_settlement(client, params, accepting, at.accepted_daa)).await?;
        let poster = continuity::read(&after, f.assignment)?;
        continuity::across_join(&established.funding, &poster, at)?;
        continuity::retained(&poster, at, &a.funding)?;
        if funding(&after, f)?.as_ref() != f {
            return Err(missing());
        }
        let installed = partial::lines(&after, &established, f, admission)?;
        if installed.personal != prior || installed.poster != checked.poster {
            return Err(missing());
        }
        for group in prior
            .chunk_by(|left, right| left.origin == right.origin)
            .chain(checked.poster.chunk_by(|left, right| left.origin == right.origin))
        {
            partial::tail::retained(&after, latest, group, true)?;
        }
        lines.confirm(&after, funding_point, at.accepted_daa)?;
        relay_history::retained(&after, &auth, &c, true)?;
        for ((previous, custody), (present, still_present)) in checked.spent.iter().zip(retained) {
            let then = relay_history::retained(&after, previous, custody, still_present)?;
            if then && !present {
                return Err(missing());
            }
        }
    }
    let [fee_refund, capital_refund, surplus_refund] = lines.refunds;
    Ok((
        prior,
        AssignmentJoinFull {
            debit,
            at,
            ordered_carrier_index,
            worker,
            admission,
            services: lines.services,
            fee_refund,
            capital_refund,
            surplus_refund,
            returned,
            external_fee,
            sponsor_inputs,
            registered_sponsor_inputs,
            original_refund_before_daa: end,
            metadata_check_window,
            within_original_refund_window,
            within_relay_service_window,
        },
    ))
}

#[cfg(test)]
#[test]
fn join_full_checks_literal_service_order_combined_refund_and_sponsor_change() {
    let owner = Hash64::from_u64_word(1);
    let worker = Hash64::from_u64_word(2);
    let spk = |p: Hash64| p2pkh_mldsa87_spk(&p.as_bytes());
    let source = |id| AcceptedMaterial {
        origin: AcceptedOrigin {
            carrier_block: NativeHash64([3; 64]),
            accepting_block: NativeHash64([4; 64]),
            carrier_transaction: NativeHash64([id; 64]),
            accepted_tx_ordinal: 1,
            event_ordinal: 0,
            accepted_daa: 5,
            accepted_blue_score: 4,
        },
        digest: Digest([id; 64]),
    };
    let tx = Transaction::new(
        TX_VERSION,
        vec![
            TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(6), 0), vec![], 0, 1),
            TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(7), 0), vec![], 0, 1),
        ],
        vec![
            TransactionOutput::new(7, spk(worker)),
            TransactionOutput::new(3, spk(worker)),
            TransactionOutput::new(90, spk(owner)),
            TransactionOutput::new(4, spk(owner)),
        ],
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        assignment_relay_payload_v2(AssignmentId(Digest([8; 64]))).to_vec(),
    );
    let lines = [(source(10), 7), (source(11), 3)];
    let mut entries = [UtxoEntry::new(100, spk(owner), 5, false), UtxoEntry::new(5, spk(owner), 5, false)];
    assert_eq!(payments(&tx, &entries, owner, worker, &lines, 90).unwrap(), 1);
    assert!(payments(&tx, &entries, worker, worker, &lines, 90).is_err());
    assert!(payments(&tx, &entries, owner, worker, &[lines[1], lines[0]], 90).is_err());
    assert!(payments(&tx, &entries, owner, worker, &lines, 94).is_err());
    entries[1].amount = 3;
    assert!(payments(&tx, &entries, owner, worker, &lines, 90).is_err());
}
