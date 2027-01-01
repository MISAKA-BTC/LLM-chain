//! The observed J and its poster A have at most two fixed service
//! outputs apiece. A can also have one worker decision. Other accounts
//! can interleave ordinals, and ordinals restart for a different leg.
use super::*;
mod poster_debit;
mod rotation;
pub(super) mod tail;
mod unused;
use kaspa_consensus_core::{
    palw_positive_assignment_funds_v2::{
        assignment_payment_follows_v2, assignment_tx_precedes_v2, fixed_service_purpose_v2, record_fixed_service_purpose_v2,
    },
    palw_state_v2::{AssignmentControlBoundaryV2, assignment_settlement_prefix_v2, validate_assignment_once_reference_v2},
};
use misaka_palw_positive_contract::{
    assignment::{
        journal::AssignmentMetadataPurposeV2,
        rows::{AssignmentSettlementFundingV2, AssignmentSettlementLegV2},
    },
    identity::principal,
    native::KERNEL_AUX_TABLE,
    rows::NativeRowValue,
};

#[derive(Default)]
pub(super) struct Charges {
    pub(super) personal: Vec<AssignmentSettlementRow>,
    pub(super) poster: Vec<AssignmentSettlementRow>,
}

pub(super) fn lines(
    view: &PalwStateCarriageVerifiedV1,
    a: &PositiveAssignmentRowsV2,
    f: &AssignmentProverFundingRow,
    admission: AcceptedMaterial,
) -> io::Result<Charges> {
    let aux = &view.state.kernel_route_state_v1().ok_or_else(missing)?.aux;
    let rows = PositiveRowsV2::new(&view.state);
    let prefix = assignment_settlement_prefix_v2(f.assignment);
    let party = principal(&a.assignment.worker_key);
    let recipient = Digest(kaspa_hashes::blake2b_512_address_payload(&a.assignment.worker_key).as_bytes());
    let mut charges = Charges::default();
    let mut decision = Vec::new();
    let (mut personal, mut poster) = ([false; 2], [false; 2]);
    for ((table, key), bytes) in aux.range((KERNEL_AUX_TABLE, prefix.clone())..) {
        if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
            break;
        }
        let NativeRowBody::AssignmentSettlement(s) = NativeRowValue::decode(key, bytes).map_err(|_| missing())?.body else {
            return Err(missing());
        };
        let (selected, seen, accepted) = match s.funding {
            AssignmentSettlementFundingV2::Prover(p) if p == f.consent.prover => (&mut charges.personal, &mut personal, admission),
            AssignmentSettlementFundingV2::Poster if s.leg == AssignmentSettlementLegV2::ServiceFee => {
                (&mut charges.poster, &mut poster, a.assignment.admission_material)
            }
            AssignmentSettlementFundingV2::Poster
                if matches!(s.leg, AssignmentSettlementLegV2::WorkerPayment | AssignmentSettlementLegV2::Refund) =>
            {
                if decision.len() == 2
                    || s.assignment != f.assignment
                    || s.amount == 0
                    || (a.use_row.is_none() && s.leg != AssignmentSettlementLegV2::Refund)
                {
                    return Err(missing());
                }
                validate_assignment_once_reference_v2(aux, &s).map_err(|_| missing())?;
                decision.push(s);
                continue;
            }
            AssignmentSettlementFundingV2::Poster => return Err(missing()),
            AssignmentSettlementFundingV2::Prover(_) => continue,
        };
        if selected.len() == 2
            || s.assignment != f.assignment
            || s.leg != AssignmentSettlementLegV2::ServiceFee
            || s.party != party
            || s.recipient != recipient
            || s.amount == 0
        {
            return Err(missing());
        }
        validate_assignment_once_reference_v2(aux, &s).map_err(|_| missing())?;
        if let Some(ordinal) = s.ordinal.checked_sub(1) {
            let key = NativeRowKey::AssignmentSettlement { assignment: f.assignment, leg: s.leg, party, ordinal };
            let Some(NativeRowBody::AssignmentSettlement(previous)) = rows.read(key).map_err(|_| missing())?.map(|v| v.body) else {
                return Err(missing());
            };
            tail::check(&previous, &s)?;
            validate_assignment_once_reference_v2(aux, &previous).map_err(|_| missing())?;
        }
        let purpose = fixed_service_purpose_v2(accepted, &s).ok_or_else(missing)?;
        if !record_fixed_service_purpose_v2(seen, purpose) {
            return Err(missing());
        }
        if purpose == AssignmentMetadataPurposeV2::FixedMetadataRetention {
            let txid = Hash64::from_bytes(s.receipt.origin.carrier_transaction.0);
            if frame_for(&rows, a, txid, AssignmentJournalEventKindV2::MetadataReceipt)?.0.payload != s.receipt {
                return Err(missing());
            }
        }
        selected.push(s);
    }
    charges.personal.sort_unstable_by_key(|s| s.ordinal);
    charges.poster.sort_unstable_by_key(|s| s.ordinal);
    insert_decision(&mut charges.poster, decision)?;
    Ok(charges)
}

// A decision has a distinct ordinal space. It cannot split the two
// service rows of a single debit or share either transaction with them.
fn insert_decision(services: &mut Vec<AssignmentSettlementRow>, mut decision: Vec<AssignmentSettlementRow>) -> io::Result<()> {
    decision.sort_unstable_by_key(|s| s.ordinal);
    let Some(first) = decision.first() else { return Ok(()) };
    match decision.as_slice() {
        [row] if row.leg == AssignmentSettlementLegV2::WorkerPayment && row.ordinal == 0 => (),
        [row] if row.leg == AssignmentSettlementLegV2::Refund => (),
        [one, two] if one.leg == AssignmentSettlementLegV2::Refund && one.origin == two.origin && one.receipt == two.receipt => {
            tail::check(one, two)?;
        }
        _ => return Err(missing()),
    }
    let at = first.origin;
    let i = services.iter().take_while(|row| assignment_tx_precedes_v2(row.origin, at)).count();
    if services[i..].iter().any(|row| !assignment_tx_precedes_v2(at, row.origin)) {
        return Err(missing());
    }
    services.splice(i..i, decision);
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Cursor {
    debit: NativeOutpoint,
    at: AcceptedOrigin,
    amount: u64,
}

impl Cursor {
    fn advance(self, group: &[AssignmentSettlementRow], tx: &Transaction, entries: &[UtxoEntry], owner: Hash64) -> io::Result<Self> {
        let at = group.first().ok_or_else(missing)?.origin;
        let total = entries.iter().try_fold(0u64, |sum, e| sum.checked_add(e.amount)).ok_or_else(missing)?;
        if !assignment_tx_precedes_v2(self.at, at)
            || group.len() > 2
            || tx.inputs.len() != entries.len()
            || total > MAX_SOMPI
            || tx.inputs.first().is_none_or(|i| i.previous_outpoint != native_assignment_outpoint_v2(self.debit))
            || entries.first().is_none_or(|e| {
                e.amount != self.amount
                    || e.is_coinbase
                    || e.block_daa_score != self.at.accepted_daa
                    || p2pkh_mldsa87_payload(&e.script_public_key) != Some(owner)
            })
            || entries.iter().any(|e| e.block_daa_score > at.accepted_daa || e.amount == 0)
        {
            return Err(missing());
        }
        let mut remaining = self.amount;
        let refund = group[0].leg == AssignmentSettlementLegV2::Refund;
        for (i, line) in group.iter().enumerate() {
            let recipient = Hash64::from_bytes(line.recipient.0);
            if line.origin != at
                || line.debit != self.debit
                || line.amount == 0
                || line.leg != group[0].leg
                || (refund && (line.funding != AssignmentSettlementFundingV2::Poster || recipient != owner))
                || (!refund && !output_matches(tx, point(tx, i as u32), recipient, line.amount))
            {
                return Err(missing());
            }
            remaining = remaining.checked_sub(line.amount).ok_or_else(missing)?;
        }
        // Two source-specific return markers still create one payer output.
        if refund && !output_matches(tx, point(tx, 0), owner, self.amount - remaining) {
            return Err(missing());
        }
        let outputs = if refund { 1 } else { group.len() };
        let next = NativeOutpoint { transaction: at.carrier_transaction, index: outputs as u32 };
        if !output_matches(tx, next, owner, remaining) {
            return Err(missing());
        }
        // The suffix can draw only on ordinary inputs, never on A or J capital.
        let mut external = total.checked_sub(self.amount).ok_or_else(missing)?;
        for out in &tx.outputs[outputs + 1..] {
            external = external.checked_sub(out.value).filter(|_| out.value != 0).ok_or_else(missing)?;
        }
        Ok(Self { debit: next, at, amount: remaining })
    }
}

pub(super) struct Checked {
    pub(super) lines: Vec<AssignmentSettlementRow>,
    pub(super) poster: Vec<AssignmentSettlementRow>,
    pub(super) spent: Vec<relay_history::Pair>,
    pub(super) current: Option<relay_history::Pair>,
}

// A's proof is relative to Open, not this prover's later Join. A
// worker decision or Cancel/Expire is not a retention confirmation.
fn poster_period(
    end: u64,
    refund_width: u64,
    check_width: u64,
    retention: u64,
    admission: AcceptedMaterial,
    poster: &[AssignmentSettlementRow],
) -> io::Result<()> {
    let checks = poster
        .iter()
        .filter(|s| s.leg == AssignmentSettlementLegV2::ServiceFee && s.receipt != admission)
        .map(|s| s.receipt.origin.accepted_daa);
    relay_history::check_period(end, refund_width, check_width, retention, admission.origin.accepted_daa, checks)?;
    Ok(())
}

pub(super) async fn check(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    view: &PalwStateCarriageVerifiedV1,
    a: &PositiveAssignmentRowsV2,
    f: &AssignmentProverFundingRow,
    admission: AcceptedMaterial,
    open: Option<open::Original>,
) -> io::Result<Checked> {
    let Charges { personal: lines, poster } = lines(view, a, f, admission)?;
    if let Some(o) = open {
        poster_period(
            o.relay.refund_before_daa(),
            o.refund_window_daa,
            o.check_window_daa,
            a.assignment.source_consent.budget.retention_until,
            a.assignment.admission_material,
            &poster,
        )?;
    }
    Box::pin(poster_debit::check(client, params, publication, view, a, &poster, open)).await?;
    let owner = kaspa_hashes::blake2b_512_address_payload(&f.payer_key);
    let mut cursor = Cursor { debit: f.original_outpoint, at: f.funding_origin, amount: f.initial_locked };
    let mut last = None;
    let mut trace = rotation::Trace::default();
    for group in lines.chunk_by(|left, right| left.origin == right.origin) {
        let (before, frame, next) = Box::pin(debit(client, params, publication, view, a, group, owner, |_| Ok(cursor))).await?;
        Box::pin(trace.step(client, params, publication, before, view, a, f, open, cursor, next, frame, group)).await?;
        cursor = next;
        last = Some(frame.payload);
    }
    if last != f.last_settlement
        || Some(cursor.debit) != f.current_outpoint
        || f.initial_locked.checked_sub(cursor.amount) != Some(f.fee.paid)
        || f.remaining().ok() != Some(cursor.amount)
    {
        return Err(missing());
    }
    Box::pin(trace.finish(client, params, publication, view, a, f, open, Charges { personal: lines, poster })).await
}

// Both account writers retain one locked continuation before any ordinary sponsor suffix.
#[allow(clippy::too_many_arguments)]
async fn debit(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    view: &PalwStateCarriageVerifiedV1,
    a: &PositiveAssignmentRowsV2,
    group: &[AssignmentSettlementRow],
    owner: Hash64,
    cursor: impl FnOnce(&PalwStateCarriageVerifiedV1) -> io::Result<Cursor>,
) -> io::Result<(Box<PalwStateCarriageVerifiedV1>, AssignmentJournalFrameRow, Cursor)> {
    let rows = PositiveRowsV2::new(&view.state);
    let at = group.first().ok_or_else(missing)?.origin;
    let (frame, _) = frame_for(&rows, a, Hash64::from_bytes(at.carrier_transaction.0), AssignmentJournalEventKindV2::Settlement)?;
    if frame.header.origin != at {
        return Err(missing());
    }
    let (pin, slot) = position(publication, at).map_err(|_| missing())?;
    let scope = Some(InputScope::HistoricalCase(u64::from(frame.header.payload_bytes)));
    let before = Box::pin(sponsor::required_parent(client, params, &slot)).await?;
    let cursor = cursor(&before)?;
    let (_, _, next) = Box::pin(accepted_with_scope(client, params, pin, &slot, scope, |source, tx, entries| {
        let raw = tx.payload.strip_prefix(&[1, 0, 176]).ok_or_else(missing)?;
        if source.as_bytes() != at.carrier_block.0 || !close::inner_extent(&frame, raw) {
            return Err(missing());
        }
        AssignmentControlBoundaryV2::check_retained_receipts_v2(
            &frame.header,
            raw,
            a.use_row.as_ref(),
            group.iter().copied().map(Some),
        )
        .map_err(|_| missing())?;
        let next = cursor.advance(group, tx, &entries, owner)?;
        before.state.check_assignment_debit_points_v2(tx, Some(next.debit)).map_err(|_| missing())?;
        sponsor::verify(params, Some(&before), at.accepted_daa, tx, entries, sponsor::Inputs::All)?;
        Ok(next)
    }))
    .await
    .map_err(|e| history_context(e, missing))?;
    Ok((before, frame, next))
}

#[cfg(test)]
#[test]
fn joined_partial_keeps_the_first_coin_worker_outputs_and_external_change_separate() {
    let owner = Hash64::from_u64_word(1);
    let worker = Hash64::from_u64_word(2);
    let spk = |p: Hash64| p2pkh_mldsa87_spk(&p.as_bytes());
    let first = AcceptedOrigin {
        carrier_block: NativeHash64([3; 64]),
        accepting_block: NativeHash64([4; 64]),
        carrier_transaction: NativeHash64([5; 64]),
        accepted_tx_ordinal: 1,
        event_ordinal: 0,
        accepted_daa: 5,
        accepted_blue_score: 4,
    };
    let debit = NativeOutpoint { transaction: first.carrier_transaction, index: 0 };
    let current = Cursor { debit, at: first, amount: 100 };
    let sponsor = TransactionOutpoint::new(Hash64::from_u64_word(8), 0);
    let tx = Transaction::new(
        TX_VERSION,
        vec![TransactionInput::new(native_assignment_outpoint_v2(debit), vec![], 0, 1), TransactionInput::new(sponsor, vec![], 0, 1)],
        vec![
            TransactionOutput::new(7, spk(worker)),
            TransactionOutput::new(3, spk(worker)),
            TransactionOutput::new(90, spk(owner)),
            TransactionOutput::new(4, spk(owner)),
        ],
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        vec![1, 0, 176, 2, 0, 1, 0, 12],
    );
    let at = AcceptedOrigin { accepted_tx_ordinal: 3, carrier_transaction: NativeHash64(tx.id().as_bytes()), ..first };
    let service = |ordinal, amount, id| AssignmentSettlementRow {
        assignment: AssignmentId(Digest([6; 64])),
        funding: AssignmentSettlementFundingV2::Prover(NativeOutpoint { transaction: NativeHash64([7; 64]), index: 0 }),
        leg: AssignmentSettlementLegV2::ServiceFee,
        party: principal(&[9; PUBKEY_BYTES]),
        ordinal,
        debit,
        recipient: Digest(worker.as_bytes()),
        amount,
        receipt: AcceptedMaterial { origin: first, digest: Digest([id; 64]) },
        once: AcceptedMaterial { origin: at, digest: Digest([id; 64]) },
        origin: at,
    };
    let lines = [service(255, 7, 10), service(256, 3, 11)];
    let mut entries = [UtxoEntry::new(100, spk(owner), 5, false), UtxoEntry::new(5, spk(owner), 5, false)];
    let advance = |group: &[AssignmentSettlementRow], coins: &[UtxoEntry]| current.advance(group, &tx, coins, owner);
    let next = advance(&lines, &entries).unwrap();
    assert_eq!(next.debit, point(&tx, 2));
    assert_eq!(next.amount, 90);
    assert!(advance(&[lines[1], lines[0]], &entries).is_err());
    let mut wrong = lines;
    wrong[0].recipient = Digest(owner.as_bytes());
    assert!(advance(&wrong, &entries).is_err());
    assert!(advance(&lines, &entries[..1]).is_err());
    entries[1].amount = 3;
    assert!(advance(&lines, &entries).is_err());
    entries[1].amount = 5;
    entries[0].block_daa_score = 4;
    assert!(advance(&lines, &entries).is_err());
}

#[test]
fn joined_poster_refund_merges_two_sources_into_one_output_in_selected_order() {
    let owner = Hash64::from_u64_word(17);
    let spk = || p2pkh_mldsa87_spk(&owner.as_bytes());
    let mark = |n: u8| AcceptedOrigin {
        carrier_block: NativeHash64([n + 20; 64]),
        accepting_block: NativeHash64([n; 64]),
        carrier_transaction: NativeHash64([n + 10; 64]),
        accepted_tx_ordinal: 1,
        event_ordinal: 0,
        accepted_daa: 5,
        accepted_blue_score: u64::from(n),
    };
    let debit = NativeOutpoint { transaction: mark(2).carrier_transaction, index: 1 };
    let current = Cursor { debit, at: mark(2), amount: 24 };
    let transaction = |values: &[u64]| {
        Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(native_assignment_outpoint_v2(debit), vec![], 0, 1)],
            values.iter().map(|n| TransactionOutput::new(*n, spk())).collect(),
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![1, 0, 176, 2, 0, 1, 0, 12],
        )
    };
    let tx = transaction(&[10, 14]);
    let at = AcceptedOrigin { carrier_transaction: NativeHash64(tx.id().as_bytes()), ..mark(3) };
    let refund = |ordinal, amount, id| AssignmentSettlementRow {
        assignment: AssignmentId(Digest([6; 64])),
        funding: AssignmentSettlementFundingV2::Poster,
        leg: AssignmentSettlementLegV2::Refund,
        party: principal(&[9; PUBKEY_BYTES]),
        ordinal,
        debit,
        recipient: Digest(owner.as_bytes()),
        amount,
        receipt: AcceptedMaterial { origin: mark(1), digest: Digest([19; 64]) },
        once: AcceptedMaterial { origin: at, digest: Digest([id; 64]) },
        origin: at,
    };
    let lines = [refund(255, 7, 10), refund(256, 3, 11)];
    let entries = [UtxoEntry::new(24, spk(), 5, false)];
    let next = current.advance(&lines, &tx, &entries, owner).unwrap();
    assert_eq!(next.debit, point(&tx, 1));
    assert_eq!(next.amount, 14);
    assert!(current.advance(&lines[..1], &tx, &entries, owner).is_err());
    let split = transaction(&[7, 3, 14]);
    let mut wrong = lines;
    for row in &mut wrong {
        row.origin.carrier_transaction = NativeHash64(split.id().as_bytes());
    }
    assert!(current.advance(&wrong, &split, &entries, owner).is_err());
    let service = |n| AssignmentSettlementRow { origin: mark(n), leg: AssignmentSettlementLegV2::ServiceFee, ..lines[0] };
    let mut ordered = vec![service(2), service(4)];
    insert_decision(&mut ordered, vec![lines[1], lines[0]]).unwrap();
    assert_eq!(&ordered[1..3], &lines);
    assert!(insert_decision(&mut ordered, lines.to_vec()).is_err());
    let mut service_only = vec![service(2), service(4)];
    let payment = AssignmentSettlementRow { leg: AssignmentSettlementLegV2::WorkerPayment, ordinal: 0, ..lines[0] };
    insert_decision(&mut service_only, vec![payment]).unwrap();
    assert_eq!(service_only[1], payment);
    assert!(insert_decision(&mut Vec::new(), vec![payment, lines[0]]).is_err());
}

#[test]
fn joined_poster_window_distinguishes_retention_from_decisions_and_open() {
    let proof = |n: u8| AcceptedMaterial {
        origin: AcceptedOrigin {
            carrier_block: NativeHash64([n; 64]),
            accepting_block: NativeHash64([n + 1; 64]),
            carrier_transaction: NativeHash64([n + 2; 64]),
            accepted_tx_ordinal: 1,
            event_ordinal: 0,
            accepted_daa: u64::from(n),
            accepted_blue_score: u64::from(n),
        },
        digest: Digest([n + 3; 64]),
    };
    let line = |leg, n| AssignmentSettlementRow {
        assignment: AssignmentId(Digest([4; 64])),
        funding: AssignmentSettlementFundingV2::Poster,
        leg,
        party: principal(&[9; PUBKEY_BYTES]),
        ordinal: 0,
        debit: NativeOutpoint { transaction: proof(1).origin.carrier_transaction, index: 0 },
        recipient: Digest([11; 64]),
        amount: 1,
        receipt: proof(n),
        once: proof(101),
        origin: proof(101).origin,
    };
    use AssignmentSettlementLegV2::{Refund, ServiceFee, WorkerPayment};
    let check = |rows: &[AssignmentSettlementRow]| poster_period(110, 10, 5, 100, proof(1), rows);
    check(&[line(WorkerPayment, 40), line(ServiceFee, 1), line(ServiceFee, 95)]).unwrap();
    check(&[line(Refund, 40), line(ServiceFee, 99)]).unwrap();
    assert!(check(&[line(WorkerPayment, 40), line(ServiceFee, 94)]).is_err());
    assert!(check(&[line(ServiceFee, 100)]).is_err());
}
