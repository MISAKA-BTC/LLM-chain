//! Observe a personal J account, including after its role is retired.
//! The selected ledger records charges. Neither a missing coin nor a
//! changed cursor is a receipt for a particular worker or service.
mod full;
mod partial;
mod relay_history;
use super::*;
use crate::positive_source::assignment::{AssignmentRefundCoin, committed_assignment_clock, compare};
use borsh::BorshDeserialize;
pub use full::AssignmentJoinFull;
use kaspa_consensus_core::{
    palw_positive_assignment_funds_v2::retained_join_owner_at_use_v2, palw_positive_rows_v2::assignment::PositiveAssignmentRowsV2,
};
use misaka_palw_positive_contract::{assignment::rows::AssignmentSettlementRow, rows::AcceptedMaterial};
use misaka_palw_positive_contract::{
    assignment::{
        AssignmentId, AssignmentRoleV2, journal::ASSIGNMENT_JOURNAL_HEADER_BYTES_V2, role_actions::AssignmentProverJoinV2,
        rows::AssignmentProverFundingRow,
    },
    identity::Digest,
};

pub struct AssignmentJoinObservation {
    pub bond: TransactionOutpoint,
    pub retired: bool,
    pub owner: Hash64,
    pub original: TransactionOutpoint,
    pub joined: AcceptedOrigin,
    /// Available on GC2. Otherwise the Join is an own-node observation.
    pub ordered_carrier_index: Option<u32>,
    pub initial: u64,
    pub service_paid: u64,
    /// Literal nonterminal payments, including those preceding Full.
    pub partial_payments: Option<Vec<AssignmentSettlementRow>>,
    pub full: Option<AssignmentJoinFull>,
    pub earned_due: u64,
    pub liability_floor: u64,
    pub remaining: u64,
    pub last: Option<AcceptedOrigin>,
    /// None only if the committed funding row has no remaining output.
    pub current: Option<(TransactionOutpoint, AssignmentRefundCoin)>,
}

fn missing() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "selected J account needs its original Join, role and funding history on one publication",
    )
}

// The committed root pins all these rows. Recompute the frame links,
// ordinal order and head using the same bounds as the unused A reader.
fn journal(view: &PalwStateCarriageVerifiedV1, assignment: AssignmentId) -> io::Result<PositiveAssignmentRowsV2> {
    let rows = PositiveRowsV2::new(&view.state);
    let a = rows.assignment(assignment).map_err(|_| missing())?;
    continuity::visible(view, &a.funding)?;
    let keys = view.state.kernel_route_state_v1().ok_or_else(missing)?.aux.len();
    let limit = u64::try_from(keys).map_err(|_| missing())?.min(u64::from(u32::MAX));
    let record = u64::from(u32::MAX) + ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
    // The prover may have retired. The fixed-service worker is still
    // the original role on the signed Open, including at the Full cut.
    let key = NativeRowKey::AssignmentRole { assignment, role: AssignmentRoleV2::Worker, bond: a.assignment.bundle.terms.worker };
    let Some(NativeRowBody::AssignmentRole(worker)) = rows.read(key).map_err(|_| missing())?.map(|r| r.body) else {
        return Err(missing());
    };
    if worker.retired
        || worker.funding.is_some()
        || worker.admission != a.assignment.admission_material
        || worker.lease != a.assignment.reservation
        || a.journal.origin != a.assignment.last_event
        || a.journal.origin.accepted_daa > view.parent_daa
    {
        return Err(missing());
    }
    worker.authenticate(&a.assignment).map_err(|_| missing())?;
    rows.assignment_journal_extent_v2(&a.journal, a.assignment.origin, limit, record, u64::MAX).map_err(|_| missing())?;
    Ok(a)
}

fn frame_for(
    rows: &PositiveRowsV2<'_>,
    a: &PositiveAssignmentRowsV2,
    tx: Hash64,
    kind: AssignmentJournalEventKindV2,
) -> io::Result<(AssignmentJournalFrameRow, bool)> {
    let assignment = a.assignment.id();
    select_frame(
        tx,
        kind,
        (1..a.journal.next_ordinal).map(|ordinal| {
            let key = NativeRowKey::AssignmentJournalFrame { assignment, ordinal };
            match rows.read(key).map_err(|_| missing())?.map(|v| v.body) {
                Some(NativeRowBody::AssignmentJournalFrame(frame)) => Ok(frame),
                _ => Err(missing()),
            }
        }),
    )
}

// A second event can share a transaction but cannot replace the
// original role signature or name a second payment.
fn select_frame(
    tx: Hash64,
    kind: AssignmentJournalEventKindV2,
    frames: impl IntoIterator<Item = io::Result<AssignmentJournalFrameRow>>,
) -> io::Result<(AssignmentJournalFrameRow, bool)> {
    let mut found = None;
    let mut retired = false;
    for result in frames {
        let frame = result?;
        let origin = frame.header.origin;
        // Derive retirement from a subsequent accepted op13. Passing
        // role.retired back to the role reader would only compare a
        // stored flag to itself. Admission metadata is not a new tenure.
        if kind == AssignmentJournalEventKindV2::JoinProver
            && found.is_some()
            && frame.header.kind == kind
            && origin.event_ordinal == 0
        {
            retired = true;
        }
        if origin.carrier_transaction.0 != tx.as_bytes() || origin.event_ordinal != 0 {
            continue;
        }
        if frame.header.kind != kind || found.is_some() {
            return Err(missing());
        }
        found = Some(frame);
    }
    Ok((found.ok_or_else(missing)?, retired))
}

fn output_matches(tx: &Transaction, point: NativeOutpoint, owner: Hash64, amount: u64) -> bool {
    tx.id_is_current()
        && tx.id().as_bytes() == point.transaction.0
        && tx
            .outputs
            .get(point.index as usize)
            .is_some_and(|o| o.value == amount && amount > 0 && p2pkh_mldsa87_payload(&o.script_public_key) == Some(owner))
}

// Read only fixed-size consent fields until the canonical contract reader
// compares the whole signed body against the selected role and funding.
#[inline(never)]
fn account(
    rows: &PositiveRowsV2<'_>,
    a: &PositiveAssignmentRowsV2,
    frame: &AssignmentJournalFrameRow,
    retired: bool,
    tx: &Transaction,
) -> io::Result<(Box<AssignmentProverFundingRow>, bool, Hash64, AcceptedMaterial)> {
    let raw = tx.payload.strip_prefix(&[1, 0, 176]).ok_or_else(missing)?;
    let mut bytes = raw.strip_prefix(&[2, 0, 1, 0, 13]).ok_or_else(missing)?;
    let join = AssignmentProverJoinV2::deserialize_reader(&mut bytes).map_err(|_| missing())?;
    let assignment = a.assignment.id();
    if join.assignment != assignment || !close::inner_extent(frame, raw) {
        return Err(missing());
    }
    let read = |key| rows.read(key).ok().flatten().map(|v| v.body);
    let role_key = NativeRowKey::AssignmentRole { assignment, role: AssignmentRoleV2::Prover, bond: join.prover };
    let NativeRowBody::AssignmentRole(role) = read(role_key).ok_or_else(missing)? else { return Err(missing()) };
    let NativeRowBody::AssignmentProverFunding(f) =
        read(NativeRowKey::AssignmentProverFunding { assignment, prover: join.prover }).ok_or_else(missing)?
    else {
        return Err(missing());
    };
    let owner = kaspa_hashes::blake2b_512_address_payload(&f.payer_key);
    if retained_join_owner_at_use_v2(&frame.header, raw, &a.assignment, a.use_row.as_ref(), retired, read) != Some(f.fee.initial)
        || !output_matches(tx, f.original_outpoint, owner, f.initial_locked)
    {
        return Err(missing());
    }
    role.authenticate(&a.assignment).map_err(|_| missing())?;
    Ok((Box::new(f), role.retired, owner, role.admission))
}

/// Re-read by original op13 transaction ID on each tip or import. The
/// caller also holds its session across the carriage and this observation.
/// Check literal partial and terminal payments. This does not replay
/// entitlement, metadata performance, or ordinary sponsor eligibility.
pub async fn observed_assignment_join(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    view: &PalwStateCarriageVerifiedV1,
    selected: &RpcHeader,
    assignment: Hash64,
    publication: &PositionPublication,
    join_txid: Hash64,
) -> io::Result<AssignmentJoinObservation> {
    committed_assignment_clock(params, view, selected, assignment)?;
    if !publication.matches_params(params)
        || publication.selected_block() != selected.hash
        || publication.selected_daa().is_some_and(|daa| daa != selected.daa_score)
        || join_txid == Hash64::default()
    {
        return Err(missing());
    }
    let rows = PositiveRowsV2::new(&view.state);
    let a = Box::new(journal(view, AssignmentId(Digest(assignment.as_bytes())))?);
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    if a.assignment.bundle.terms.network.0 != network.as_bytes() {
        return Err(missing());
    }
    let (frame, was_retired) = frame_for(&rows, &a, join_txid, AssignmentJournalEventKindV2::JoinProver)?;
    let (pin, slot) = position(publication, frame.header.origin).map_err(|_| missing())?;
    let (_, ordered_carrier_index, (f, retired, owner, admission)) =
        Box::pin(accepted_with_inputs(client, params, pin, &slot, None, |source, tx, _| {
            if source.as_bytes() != frame.header.origin.carrier_block.0 {
                return Err(missing());
            }
            account(&rows, &a, &frame, was_retired, tx)
        }))
        .await
        .map_err(|e| history_context(e, missing))?;
    let remaining = f.remaining().map_err(|_| missing())?;
    let creation = f.last_settlement.map_or(f.funding_origin, |m| m.origin);
    if creation.accepted_daa > view.parent_daa {
        return Err(missing());
    }
    let (partial_payments, full) = if f.current_outpoint.is_some() {
        // An unspent Join can already be R-backed. Observe the actual
        // pair even before its first debit. Keep pre-relay observations
        // independent of today's network activation.
        let registered = f.last_settlement.is_some() || relay_history::pair(view, f.original_outpoint)?.is_some();
        let open = if registered {
            Box::pin(full::original_open(client, params, publication, view, &a)).await?
        } else {
            Box::pin(relay_history::unregistered(client, params, publication, view, &a)).await?;
            None
        };
        let checked = Box::pin(partial::check(client, params, publication, view, &a, &f, admission, open)).await?;
        if registered && checked.current.is_none() {
            Box::pin(relay_history::read(
                client,
                params,
                publication,
                view,
                &a.assignment,
                &f,
                f.original_outpoint,
                open.map(|o| o.relay.refund_before_daa()),
            ))
            .await?;
        }
        if let Some(o) = open {
            relay_history::check_period(
                o.relay.refund_before_daa(),
                o.refund_window_daa,
                o.check_window_daa,
                a.assignment.source_consent.budget.retention_until,
                admission.origin.accepted_daa,
                checked.lines.iter().filter(|s| s.receipt != admission).map(|s| s.receipt.origin.accepted_daa),
            )?;
        }
        for (auth, hold) in &checked.spent {
            relay_history::retained(view, auth, hold, false)?;
        }
        (Some(checked.lines), None)
    } else {
        let event = f.last_settlement.ok_or_else(missing)?;
        // Full has a separate terminal slot, no partial frame. Its
        // ledger cursor carries source_material (the native tx ID).
        if event.digest.0 != creation.carrier_transaction.0 || remaining != 0 {
            return Err(missing());
        }
        let (prior, paid) = Box::pin(full::check(client, params, publication, view, &a, &f, admission, event))
            .await
            .map_err(|e| history_context(e, missing))?;
        (Some(prior), Some(paid))
    };
    let current = if let Some(point) = f.current_outpoint {
        let point = native_assignment_outpoint_v2(point);
        let expected = UtxoEntry::new(remaining, p2pkh_mldsa87_spk(&owner.as_bytes()), creation.accepted_daa, false);
        let coins = observed_virtual_coins(client, params, selected, publication, &[point]).await?;
        Some((point, compare(coins, expected)))
    } else {
        None
    };
    if &crate::resident_job::live_publication(client, params, selected.hash).await? != publication {
        return Err(missing());
    }
    Ok(AssignmentJoinObservation {
        bond: native_assignment_outpoint_v2(f.consent.prover),
        retired,
        owner,
        original: native_assignment_outpoint_v2(f.original_outpoint),
        joined: f.funding_origin,
        ordered_carrier_index,
        initial: f.initial_locked,
        service_paid: f.fee.paid,
        partial_payments,
        full,
        earned_due: f.earned_service_due,
        liability_floor: f.liability_floor,
        remaining,
        last: f.last_settlement.map(|m| m.origin),
        current,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use AssignmentJournalEventKindV2 as Kind;
    use misaka_palw_positive_contract::assignment::journal::assignment_frame_v2;

    #[test]
    fn join_lookup_rejects_substituted_duplicate_and_incomplete_selected_history() {
        let tx = Hash64::from_u64_word(4);
        let at = AcceptedOrigin {
            carrier_block: NativeHash64([2; 64]),
            accepting_block: NativeHash64([3; 64]),
            carrier_transaction: NativeHash64(tx.as_bytes()),
            accepted_tx_ordinal: 1,
            event_ordinal: 0,
            accepted_daa: 9,
            accepted_blue_score: 8,
        };
        let frame =
            assignment_frame_v2(AssignmentId(Digest([1; 64])), 1, Digest([5; 64]), Kind::JoinProver, at, &[2, 0, 1, 0, 13], 1024)
                .unwrap();
        let mut attached = frame;
        attached.header.kind = Kind::MetadataReceipt;
        attached.header.origin.event_ordinal = 1;
        attached.payload.origin = attached.header.origin;
        assert_eq!(select_frame(tx, Kind::JoinProver, [Ok(frame), Ok(attached)]).unwrap(), (frame, false));
        assert!(select_frame(tx, Kind::JoinProver, [Ok(attached)]).is_err());
        assert!(select_frame(tx, Kind::JoinProver, [Ok(frame), Ok(frame)]).is_err());
        assert!(select_frame(tx, Kind::Settlement, [Ok(frame)]).is_err());
        assert!(select_frame(tx, Kind::JoinProver, [Ok(frame), Err(missing())]).is_err());
        assert!(select_frame(Hash64::from_u64_word(7), Kind::JoinProver, [Ok(frame)]).is_err());
    }

    #[test]
    fn join_retirement_follows_the_next_accepted_join_not_a_payment_or_metadata() {
        let at = |n: u8| AcceptedOrigin {
            carrier_block: NativeHash64([2; 64]),
            accepting_block: NativeHash64([3; 64]),
            carrier_transaction: NativeHash64([n; 64]),
            accepted_tx_ordinal: u32::from(n),
            event_ordinal: 0,
            accepted_daa: 9,
            accepted_blue_score: 8,
        };
        let id = AssignmentId(Digest([4; 64]));
        let frame = |n: u8, kind| {
            let op = if kind == Kind::Settlement { 12 } else { 13 };
            assignment_frame_v2(id, u64::from(n), Digest([5; 64]), kind, at(n), &[2, 0, 1, 0, op], 1024).unwrap()
        };
        let a = frame(1, Kind::JoinProver);
        let b = frame(2, Kind::Settlement);
        let c = frame(3, Kind::JoinProver);
        let tx = |n| Hash64::from_bytes(at(n).carrier_transaction.0);
        assert_eq!(select_frame(tx(1), Kind::JoinProver, [Ok(a), Ok(b)]).unwrap(), (a, false));
        assert_eq!(select_frame(tx(1), Kind::JoinProver, [Ok(a), Ok(b), Ok(c)]).unwrap(), (a, true));
        assert_eq!(select_frame(tx(3), Kind::JoinProver, [Ok(a), Ok(b), Ok(c)]).unwrap(), (c, false));
    }

    #[test]
    fn join_original_and_continuation_require_the_literal_owner_amount_and_outpoint() {
        let h = Hash64::from_u64_word;
        let owner = h(5);
        let mut tx = Transaction::new(
            TX_VERSION,
            vec![],
            vec![TransactionOutput::new(75, p2pkh_mldsa87_spk(&owner.as_bytes()))],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![1, 0, 176, 2, 0, 1, 0, 13],
        );
        let original = point(&tx, 0);
        assert!(output_matches(&tx, original, owner, 75));
        assert!(!output_matches(&tx, point(&tx, 1), owner, 75));
        assert!(!output_matches(&tx, original, owner, 76));
        assert!(!output_matches(&tx, original, h(6), 75));
        tx.payload[7] = 12;
        assert!(!output_matches(&tx, original, owner, 75));
        tx.finalize();
        assert!(!output_matches(&tx, original, owner, 75));
        assert!(output_matches(&tx, point(&tx, 0), owner, 75));
    }
}
