//! The observed J and its poster A have at most two fixed service
//! outputs apiece. Allow other accounts to interleave ordinals.
use super::*;
mod poster_debit;
mod rotation;
pub(super) mod tail;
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
            _ => continue,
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
    Ok(charges)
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
        for (i, line) in group.iter().enumerate() {
            let recipient = Hash64::from_bytes(line.recipient.0);
            if line.origin != at || line.debit != self.debit || !output_matches(tx, point(tx, i as u32), recipient, line.amount) {
                return Err(missing());
            }
            remaining = remaining.checked_sub(line.amount).ok_or_else(missing)?;
        }
        let next = NativeOutpoint { transaction: at.carrier_transaction, index: group.len() as u32 };
        if !output_matches(tx, next, owner, remaining) {
            return Err(missing());
        }
        // The suffix can draw only on ordinary inputs, never on J capital.
        let mut external = total.checked_sub(self.amount).ok_or_else(missing)?;
        for out in &tx.outputs[group.len() + 1..] {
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

// A and J have different account writers but the same ordered fixed
// service outputs, one locked continuation and ordinary sponsor suffix.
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
