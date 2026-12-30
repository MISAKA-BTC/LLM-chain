//! Reopen a selected cooperative return after restart. Both fee coins
//! may already have moved. No current balance or cached plan is authority.
use super::*;
use crate::positive_source::assignment::{committed_assignment_clock, committed_assignment_refund_quote, expected_refund_entry};
use crate::state_carriage_rpc::fetch_state_carriage_v1;
use kaspa_consensus_core::palw_state_v2::UnusedAssignmentRefundQuoteV2;
use kaspa_wrpc_client::KaspaRpcClient;
use misaka_palw_positive_contract::{
    assignment::{
        AssignmentId,
        rows::{AssignmentSettlementFundingV2, AssignmentSettlementLegV2, AssignmentSettlementRow},
    },
    identity::Digest,
    native::NativeRowKey,
    rows::NativeRowBody,
};

/// Observation at one publication only. Never export signing capability
/// or allow the selected amounts to become a new approval.
pub struct AssignmentRefundReceipt {
    pub quote: UnusedAssignmentRefundQuoteV2,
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

fn actual_fee(tx: &Transaction, entries: &[UtxoEntry]) -> io::Result<u64> {
    if entries.len() != tx.inputs.len()
        || entries.is_empty()
        || entries.iter().any(|e| e.amount == 0)
        // A single registration input can pay the exact gross charge.
        // SavedAssignmentRegistration::check separately rebuilds the
        // signed op14 and rejects any overpayment or missing change.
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
    .map_err(|_| missing())?;
    Ok(populated)
}

// Header H commits the state of its selected parent. Do not silently
// replace an unavailable historical checkpoint with the latest state.
async fn checkpoint(client: &KaspaRpcClient, params: &Params, block: Hash64) -> io::Result<(PalwStateCarriageVerifiedV1, RpcHeader)> {
    let raw = client.get_block(block, false).await.map_err(|_| missing())?;
    let info = raw.verbose_data.ok_or_else(missing)?;
    if !info.is_chain_block
        || info.hash != block
        || raw.header.hash != block
        || Header::try_from(&raw.header).map_err(|_| invalid())?.hash != block
    {
        return Err(missing());
    }
    let mut view = fetch_state_carriage_v1(client, params, block).await.map_err(|_| missing())?;
    if view.parent != info.selected_parent_hash || view.committed_root != raw.header.palw_state_root {
        return Err(missing());
    }
    // Only the decoded view is used below. Release the transfer buffer.
    view.carriage = Vec::new();
    Ok((view, raw.header))
}

// Compare the original refund rows with the current committed journal.
// Later payments may advance the cursor. They cannot change an old row.
fn receipt_rows(
    view: &PalwStateCarriageVerifiedV1,
    assignment: AssignmentId,
    expected: Hash64,
) -> io::Result<Vec<AssignmentSettlementRow>> {
    let rows = PositiveRowsV2::new(&view.state);
    let a = rows.assignment(assignment).map_err(|_| missing())?;
    let payer = a.funding.authorization.payer;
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
        payments.push(payment);
    }
    Ok(payments)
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
    if !publication.matches_params(params)
        || publication.selected_block() != tip.hash
        || publication.selected_daa().is_some_and(|d| d != tip.daa_score)
        || expected == Hash64::default()
    {
        return Err(invalid());
    }
    committed_assignment_clock(params, &latest, tip, assignment)?;
    let id = AssignmentId(Digest(assignment.as_bytes()));
    let retained = receipt_rows(&latest, id, expected)?;
    let payment = retained.first().ok_or_else(missing)?.origin;
    let accepting = Hash64::from_bytes(payment.accepting_block.0);
    drop(latest);
    let (signed, entries, spend_fee) = populated::<2>(client, params, publication, payment).await?;
    let (before, header) = checkpoint(client, params, accepting).await?;
    let q = committed_assignment_refund_quote(params, &before, &header, assignment)?;
    if header.daa_score != payment.accepted_daa || entries[0] != expected_refund_entry(&before, assignment, &q)? {
        return Err(invalid());
    }
    let continuation = TransactionOutpoint::new(expected, 1);
    let key = NativeRowKey::FundingRelayAuthorization { funding: point(&signed, 1), purpose: RelayFundingPurposeV2::PosterA };
    let Some(NativeRowBody::FundingRelayAuthorization(auth)) =
        PositiveRowsV2::new(&before.state).read(key).map_err(|_| missing())?.map(|r| r.body)
    else {
        return Err(missing());
    };
    let registration = auth.origin;
    let (registered, [coin], registration_fee) = populated::<1>(client, params, publication, registration).await?;
    // These values only replay the already accepted amounts. They never
    // grant a fee allowance or produce a spend request for the caller.
    let saved = SavedAssignmentRegistration { signed: &registered, entry: &coin, gross_cap: registration_fee };
    let fees =
        AssignmentRefundFees { point: signed.inputs[1].previous_outpoint, spend_fee, metadata_cap: auth.terms.max_metadata_fee };
    // Both spent inputs and the registration coin were just fetched in
    // full. No caller-supplied coin to reopen. restored_spend requires the
    // same pending registration and payment_at replays both consents.
    let (draft, payer) =
        Box::pin(poster::rebuild(client, params, &before, publication, q, payment.accepted_daa, entries, fees, None)).await?;
    let spend = restored_spend(&before, draft, payer, fees, saved)?;
    let predecessor_root = before.committed_root;
    drop(before);

    // A later settlement can rotate the current cursor again. Reconcile
    // the original two tranches at the first committed post-state only.
    let path = client.get_virtual_chain_from_block(accepting, false, Some(0)).await.map_err(|_| missing())?;
    if !path.removed_chain_block_hashes.is_empty() {
        return Err(missing());
    }
    let child = path.added_chain_block_hashes.first().copied().ok_or_else(missing)?;
    let (after, child_header) = checkpoint(client, params, child).await?;
    if after.parent != accepting
        || after.parent_daa != payment.accepted_daa
        || receipt_rows(&after, id, expected)? != retained
        || spend.payment_at(params, &after, &child_header, publication, &signed)? != (payment, registration)
        || &crate::resident_job::live_publication(client, params, publication.selected_block()).await? != publication
    {
        return Err(missing());
    }
    Ok(AssignmentRefundReceipt {
        quote: q,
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
