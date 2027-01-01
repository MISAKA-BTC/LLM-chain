//! Reopen a selected cooperative return after restart. Both fee coins
//! may already have moved. No current balance or cached plan is authority.
use super::*;
use crate::positive_source::assignment::{committed_assignment_clock, committed_assignment_refund_quote, expected_refund_entry};
use kaspa_consensus_core::palw_state_v2::UnusedAssignmentRefundQuoteV2;
use kaspa_wrpc_client::KaspaRpcClient;
use misaka_palw_positive_contract::{
    assignment::{
        AssignmentId,
        rows::{AssignmentFundingRow, AssignmentSettlementFundingV2, AssignmentSettlementLegV2, AssignmentSettlementRow},
    },
    identity::Digest,
    native::NativeRowKey,
    rows::NativeRowBody,
};

/// Observation at one publication only. Never export signing capability
/// or allow the selected amounts to become a new approval.
pub struct AssignmentRefundReceipt {
    pub quote: UnusedAssignmentRefundQuoteV2,
    pub original_refund_before_daa: Option<u64>,
    pub payment: AcceptedOrigin,
    pub registration: AcceptedOrigin,
    pub spend_fee: u64,
    pub registration_fee: u64,
    pub metadata_fee: u64,
    pub continuation: TransactionOutpoint,
    pub predecessor_root: Hash64,
    pub payment_root: Hash64,
}

fn missing() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "selected refund requires its original accepted transactions, inputs and committed history",
    )
}

pub(super) fn actual_fee(tx: &Transaction, entries: &[UtxoEntry]) -> io::Result<u64> {
    if entries.len() != tx.inputs.len()
        || entries.is_empty()
        || entries.iter().any(|e| e.amount == 0)
        // A single registration input can pay the exact gross charge.
        // SavedAssignmentRegistration::check separately rebuilds the
        // signed op14, its actual fee partition and capped gross charge.
        || (tx.outputs.is_empty() && !(entries.len() == 1
            && tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
            && tx.payload.starts_with(&[1, 0, 176, 2, 0, 1, 0, FUNDING_RELAY_OPERATION_V2])))
        || tx.outputs.iter().any(|o| o.value == 0)
    {
        return Err(invalid());
    }
    let input = entries.iter().try_fold(0u64, |sum, e| sum.checked_add(e.amount)).filter(|&n| n <= MAX_SOMPI).ok_or_else(invalid)?;
    tx.outputs.iter().try_fold(input, |left, o| left.checked_sub(o.value)).filter(|&n| n != 0).ok_or_else(invalid)
}

async fn populated<const N: usize>(
    client: &KaspaRpcClient,
    params: &Params,
    publication: &PositionPublication,
    origin: AcceptedOrigin,
) -> io::Result<(Transaction, [UtxoEntry; N], u64)> {
    let (pin, position) = poster::position(publication, origin)?;
    let (_, _, populated) = accepted_with_inputs(client, params, pin, &position, Some(N), |source, tx, entries| {
        if source.as_bytes() != origin.carrier_block.0 || entries.iter().any(|e| e.block_daa_score > origin.accepted_daa) {
            return Err(invalid());
        }
        let fee = actual_fee(tx, &entries)?;
        Ok((tx.clone(), entries.try_into().map_err(|_| invalid())?, fee))
    })
    .await
    .map_err(|e| history_context(e, missing))?;
    Ok(populated)
}

#[derive(PartialEq, Eq)]
struct RetainedReturn {
    status: misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2,
    payments: Vec<AssignmentSettlementRow>,
    evidence: poster::close::Evidence,
}

// Compare the original refund rows with the current committed journal.
// Later payments may advance the cursor. They cannot change an old row.
fn receipt_rows(
    view: &PalwStateCarriageVerifiedV1,
    assignment: AssignmentId,
    expected: Hash64,
) -> io::Result<(RetainedReturn, Box<AssignmentFundingRow>)> {
    let rows = PositiveRowsV2::new(&view.state);
    let a = rows.assignment(assignment).map_err(|_| missing())?;
    poster::continuity::visible(view, &a.funding)?;
    let payer = a.funding.authorization.payer;
    let aux = &view.state.kernel_route_state_v1().ok_or_else(missing)?.aux;
    let mut payments = Vec::with_capacity(2);
    for ordinal in 0..2 {
        let key = NativeRowKey::AssignmentSettlement { assignment, leg: AssignmentSettlementLegV2::Refund, party: payer, ordinal };
        let Some(NativeRowBody::AssignmentSettlement(payment)) = rows.read(key).map_err(|_| missing())?.map(|r| r.body) else {
            break;
        };
        if payment.origin.carrier_transaction.0 != expected.as_bytes() {
            break;
        }
        if payment.funding != AssignmentSettlementFundingV2::Poster
            || payment.debit != a.funding.original_outpoint
            || payment.origin.accepted_daa > view.parent_daa
            || payment.assignment != assignment
            || payment.party != payer
            || payment.ordinal != ordinal
            || payment.leg != AssignmentSettlementLegV2::Refund
        {
            return Err(missing());
        }
        // A later debit may have moved the cursor. The original marker
        // still has to agree with this refund and the cumulative tranche.
        kaspa_consensus_core::palw_state_v2::validate_assignment_once_reference_v2(aux, &payment).map_err(|_| missing())?;
        payments.push(payment);
    }
    let first = payments.first().ok_or_else(missing)?;
    if payments.iter().any(|r| r.origin != first.origin || r.receipt != first.receipt)
        || a.use_row.is_some()
        || a.journal.origin != a.assignment.last_event
    {
        return Err(missing());
    }
    let evidence = poster::close::selected(view, &a.journal, first.receipt, Some(first.origin))?;
    Ok((RetainedReturn { status: a.assignment.status, payments, evidence }, Box::new(a.funding)))
}

/// Inspect a specific historical transaction in the caller's current read
/// session. An unavailable proof never means unpaid. In particular it must
/// not cause an automatic retry of op14 or op12.
pub async fn selected_assignment_refund_receipt(
    client: &KaspaRpcClient,
    params: &Params,
    latest: PalwStateCarriageVerifiedV1,
    tip: &RpcHeader,
    assignment: Hash64,
    expected: Hash64,
    publication: &PositionPublication,
) -> io::Result<AssignmentRefundReceipt> {
    selected(client, params, latest, tip, assignment, expected, publication, None).await
}

struct Originals<'a> {
    registration: &'a Transaction,
    coin: &'a UtxoEntry,
    payment: &'a Transaction,
}

impl Originals<'_> {
    fn matches(&self, registration: &Transaction, coin: &UtxoEntry, payment: &Transaction) -> io::Result<()> {
        if self.coin != coin {
            return Err(invalid());
        }
        execution::exact(self.registration, registration)?;
        execution::exact(self.payment, payment)
    }
}

impl AssignmentRefundReceipt {
    /// Match both complete signed packets and the original registration
    /// input against the same two Full reads used for receipt replay.
    /// Neither the transaction ID nor the current UTXO set binds them.
    pub async fn from_saved(
        client: &KaspaRpcClient,
        params: &Params,
        latest: PalwStateCarriageVerifiedV1,
        tip: &RpcHeader,
        assignment: Hash64,
        publication: &PositionPublication,
        registration: &Transaction,
        coin: &UtxoEntry,
        payment: &Transaction,
    ) -> io::Result<Self> {
        let originals = Originals { registration, coin, payment };
        selected(client, params, latest, tip, assignment, payment.id(), publication, Some(originals)).await
    }
}

async fn selected(
    client: &KaspaRpcClient,
    params: &Params,
    latest: PalwStateCarriageVerifiedV1,
    tip: &RpcHeader,
    assignment: Hash64,
    expected: Hash64,
    publication: &PositionPublication,
    originals: Option<Originals<'_>>,
) -> io::Result<AssignmentRefundReceipt> {
    if !publication.matches_params(params)
        || publication.selected_block() != tip.hash
        || publication.selected_daa().is_some_and(|d| d != tip.daa_score)
        || expected == Hash64::default()
    {
        return Err(invalid());
    }
    committed_assignment_clock(params, &latest, tip, assignment)?;
    let id = AssignmentId(Digest(assignment.as_bytes()));
    let (retained, selected_funding) = receipt_rows(&latest, id, expected)?;
    let payment = retained.payments.first().ok_or_else(missing)?.origin;
    let accepting = Hash64::from_bytes(payment.accepting_block.0);
    drop(latest);
    let (signed, entries, spend_fee) = populated::<2>(client, params, publication, payment).await?;
    let (before, header) = checkpoint(client, params, accepting).await?;
    let q = committed_assignment_refund_quote(params, &before, &header, assignment)?;
    if header.daa_score != payment.accepted_daa
        || q.status != retained.status
        || q.receipt != retained.evidence.close.payload
        || entries[0] != expected_refund_entry(&before, assignment, &q)?
    {
        return Err(invalid());
    }
    before.state.check_assignment_debit_points_v2(&signed, Some(point(&signed, 1))).map_err(|_| invalid())?;
    sponsor::wallet_debit(params, &before, payment.accepted_daa, &signed, &entries)?;
    let continuation = TransactionOutpoint::new(expected, 1);
    let key = NativeRowKey::FundingRelayAuthorization { funding: point(&signed, 1), purpose: RelayFundingPurposeV2::PosterA };
    let Some(NativeRowBody::FundingRelayAuthorization(auth)) =
        PositiveRowsV2::new(&before.state).read(key).map_err(|_| missing())?.map(|r| r.body)
    else {
        return Err(missing());
    };
    let registration = auth.origin;
    let (registered, [coin], registration_fee) = populated::<1>(client, params, publication, registration).await?;
    if let Some(local) = originals {
        local.matches(&registered, &coin, &signed)?;
    }
    // These values only replay the already accepted amounts. They never
    // grant a fee allowance or produce a spend request for the caller.
    let saved = SavedAssignmentRegistration { signed: &registered, entry: &coin, gross_cap: registration_fee };
    let fees =
        AssignmentRefundFees { point: signed.inputs[1].previous_outpoint, spend_fee, metadata_cap: auth.terms.max_metadata_fee };
    // Both spent inputs and the registration coin were just fetched in
    // full. No caller-supplied coin to reopen. restored_spend requires the
    // same pending registration and payment_at replays both consents.
    let (draft, payer) = Box::pin(poster::rebuild(
        client,
        params,
        &before,
        publication,
        q,
        payment.accepted_daa,
        entries,
        fees,
        poster::RegistrationSource::Historical { origin: registration, registration: &registered, payment: &signed },
    ))
    .await?;
    let original_refund_before_daa = draft.original_refund_before_daa;
    let spend = restored_spend(&before, draft, payer, fees, saved)?;
    let predecessor_root = before.committed_root;
    drop(before);
    {
        let (_, slot) = poster::position(publication, registration)?;
        let parent = Box::pin(sponsor::required_parent(client, params, &slot)).await?;
        sponsor::wallet_registration(params, &parent, registration.accepted_daa, &registered, std::slice::from_ref(&coin))?;
    }

    // A later settlement can rotate the current cursor again. Reconcile
    // the original two tranches at the first committed post-state only.
    let (after, child_header) = Box::pin(after_with_header(client, params, accepting, payment.accepted_daa)).await?;
    let (posted, paid_funding) = receipt_rows(&after, id, expected)?;
    poster::continuity::retained(&paid_funding, payment, &selected_funding)?;
    if posted != retained
        || spend.payment_at(params, &after, &child_header, publication, &signed)? != (payment, registration)
        || &crate::resident_job::live_publication(client, params, publication.selected_block()).await? != publication
    {
        return Err(missing());
    }
    Ok(AssignmentRefundReceipt {
        quote: q,
        original_refund_before_daa,
        payment,
        registration,
        spend_fee,
        registration_fee,
        metadata_fee: auth.quote.fee,
        continuation,
        predecessor_root,
        payment_root: after.committed_root,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_rpc_core::{RpcOptionalTransaction, RpcOptionalTransactionInputVerboseData};

    fn accepted() -> (Transaction, [UtxoEntry; 2], RpcOptionalTransaction) {
        let h = Hash64::from_u64_word;
        let owner = p2pkh_mldsa87_spk(&h(8).as_bytes());
        let inputs = [1, 2].map(|n| TransactionInput::new(TransactionOutpoint::new(h(n), 0), vec![n as u8; 5], 0, 1)).to_vec();
        let tx = Transaction::new(
            TX_VERSION,
            inputs,
            vec![
                TransactionOutput::new(125, owner.clone()),
                TransactionOutput::new(50, owner.clone()),
                TransactionOutput::new(7, owner.clone()),
            ],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![1, 0, 176, 2, 0, 1, 0, 12],
        );
        tx.set_mass(7);
        let coins = [UtxoEntry::new(175, owner.clone(), 10, false), UtxoEntry::new(10, owner, 12, false)];
        let mut row = RpcOptionalTransaction::from(&tx);
        for (input, e) in row.inputs.iter_mut().zip(&coins) {
            input.verbose_data = Some(RpcOptionalTransactionInputVerboseData { utxo_entry: Some(e.clone().into()) });
        }
        (tx, coins, row)
    }

    #[test]
    fn saved_refund_binds_both_signed_packets_and_the_original_registration_coin() {
        let (payment, [coin, _], _) = accepted();
        let mut registration = payment.clone();
        registration.inputs.truncate(1);
        registration.payload[7] = FUNDING_RELAY_OPERATION_V2;
        registration.finalize();
        let saved = Originals { registration: &registration, coin: &coin, payment: &payment };
        saved.matches(&registration, &coin, &payment).unwrap();
        let mut fork = coin.clone();
        fork.block_daa_score += 1;
        assert!(saved.matches(&registration, &fork, &payment).is_err());
        fork = coin.clone();
        fork.is_coinbase = true;
        assert!(saved.matches(&registration, &fork, &payment).is_err());
        let mut other = registration.clone();
        other.inputs[0].signature_script[0] ^= 1;
        assert!(saved.matches(&other, &coin, &payment).is_err());
        let other = payment.clone();
        other.set_mass(payment.mass() + 1);
        assert!(saved.matches(&registration, &coin, &other).is_err());
    }

    #[test]
    fn incomplete_full_coins_can_be_reread_but_changed_signed_packets_cannot() {
        let (tx, coins, mut row) = accepted();
        let mut incomplete = row.clone();
        incomplete.inputs[1].verbose_data.as_mut().unwrap().utxo_entry.as_mut().unwrap().block_daa_score = None;
        let error = history_context(require_history_coins(&incomplete).unwrap_err(), missing);
        assert!(source_history_unavailable(&error));
        require_history_coins(&row).unwrap();
        assert_eq!(populated_entries(row.clone(), &tx).unwrap(), coins);
        row.inputs[0].signature_script.as_mut().unwrap()[0] ^= 1;
        assert!(!source_history_unavailable(&history_context(populated_entries(row, &tx).unwrap_err(), missing)));
    }

    #[test]
    fn refund_history_requires_complete_spent_inputs_and_the_exact_signed_carrier() {
        let (tx, coins, row) = accepted();
        assert_eq!(populated_entries(row.clone(), &tx).unwrap(), coins);
        for i in 0..2 {
            let mut bad = row.clone();
            bad.inputs[i].verbose_data = None;
            assert!(populated_entries(bad, &tx).is_err());
            for j in 0..4 {
                let mut bad = row.clone();
                let entry = bad.inputs[i].verbose_data.as_mut().unwrap().utxo_entry.as_mut().unwrap();
                match j {
                    0 => entry.block_daa_score = None,
                    1 => entry.is_coinbase = None,
                    2 => entry.amount = None,
                    _ => entry.script_public_key = None,
                }
                assert!(source_history_unavailable(&require_history_coins(&bad).unwrap_err()));
                assert!(populated_entries(bad, &tx).is_err());
            }
        }
        let mut changed = row.clone();
        changed.inputs[1].signature_script.as_mut().unwrap()[0] ^= 1;
        assert!(populated_entries(changed, &tx).is_err());
        let mut swapped = row.clone();
        swapped.inputs.swap(0, 1);
        assert!(populated_entries(swapped, &tx).is_err());
        let mut mass = row;
        mass.mass = Some(8);
        assert!(populated_entries(mass, &tx).is_err());
    }

    #[test]
    fn exact_registration_charge_has_no_change_but_a_refund_cannot_omit_its_outputs() {
        use kaspa_consensus_core::config::params::SIMNET_PARAMS;
        let params = SIMNET_PARAMS;
        let key = [7; PUBKEY_BYTES];
        let point = |n| TransactionOutpoint::new(Hash64::from_u64_word(n), 0);
        let request = Registration {
            params: &params,
            now: 90,
            excluded: [1, 2, 3, 4, 5].map(point),
            key: &key,
            payload: &[1, 0, 176, 2, 0, 1, 0, FUNDING_RELAY_OPERATION_V2],
            metadata: 1_000_000,
            cap: 1_000_000,
        };
        let coin = UtxoEntry::new(request.metadata, p2pkh_mldsa87_spk(&blake2b_512_address_payload(&key).as_bytes()), 60, false);
        let carrier = request.quote(point(6), &coin).unwrap();
        let mut tx = carrier.transaction().clone();
        assert!(tx.outputs.is_empty());
        assert_eq!(actual_fee(&tx, std::slice::from_ref(&coin)).unwrap(), carrier.gross_fee());
        tx.inputs.push(TransactionInput::new(point(7), vec![], 0, 1));
        let entries = [coin.clone(), coin];
        assert!(actual_fee(&tx, &entries).is_err());
        tx.payload[7] = 12;
        assert!(actual_fee(&tx, &entries).is_err());
        tx.inputs.truncate(1);
        assert!(actual_fee(&tx, &entries[..1]).is_err());
    }

    #[test]
    fn selected_refund_prices_only_the_external_difference_and_rejects_missing_or_excess_capital() {
        let (tx, mut coins, _) = accepted();
        assert_eq!(actual_fee(&tx, &coins).unwrap(), 3);
        assert!(actual_fee(&tx, &coins[..1]).is_err());
        for n in [0, 6, 7, MAX_SOMPI, u64::MAX] {
            coins[1].amount = n;
            assert!(actual_fee(&tx, &coins).is_err());
        }
    }
}
