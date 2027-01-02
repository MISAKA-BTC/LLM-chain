//! Reconcile the ordinary op14 input independently of both inner signatures
//! and of the op12 fee. An accepted relay need not have been paid by the
//! owner of C. A CLI grant can require that narrower condition.
use super::*;
use kaspa_consensus_core::{palw_positive_assignment_funds_v2::case_funding_coin_matches_v2, palw_positive_rows_v2::PositiveRowsV2};
use misaka_palw_positive_contract::{native::NativeRowKey, rows::NativeRowBody};

pub(in crate::positive_source::candidate::relay) mod posted;

struct Prior {
    auth: Authorization,
    custody: Custody,
    funds: FundingRow,
    receipt: posted::Original,
    prior: Box<(Authorization, Custody)>,
}
// Do not price an old carrier at the current mempool minimum. Reconstruct
// its exact fee partition and compare it to the retained charge material.
pub(super) fn spent_fee(
    params: &Params,
    at: u64,
    tx: &Transaction,
    entries: &[UtxoEntry],
    metadata: u64,
    excluded: [TransactionOutpoint; 5],
) -> io::Result<Fees> {
    spent_fee_by(params, at, tx, entries, metadata, excluded, None)
}

// C can be sponsored. The cooperative A return requires the original
// payer on the registration input as well as on both partial inputs.
pub(super) fn spent_fee_by(
    params: &Params,
    at: u64,
    tx: &Transaction,
    entries: &[UtxoEntry],
    metadata: u64,
    excluded: [TransactionOutpoint; 5],
    payer: Option<&[u8; PUBKEY_BYTES]>,
) -> io::Result<Fees> {
    let ([input], [entry]) = (tx.inputs.as_slice(), entries) else { return Err(held()) };
    let point = input.previous_outpoint;
    let (sponsor, _) = all_unlock(&input.signature_script)?;
    if payer.is_some_and(|key| key != sponsor)
        || excluded.contains(&point)
        || !ordinary(params, at, point, entry, blake2b_512_address_payload(sponsor))
        || !tx.payload.starts_with(&[1, 0, 176, 2, 0, 1, 0, FUNDING_RELAY_OPERATION_V2])
    {
        return Err(invalid());
    }
    let change = match tx.outputs.as_slice() {
        [] => 0,
        [out] if out.value != 0 && out.script_public_key == entry.script_public_key => out.value,
        _ => return Err(invalid()),
    };
    // One ordinary input. No bonds, escrows or additional service charges.
    let gross = entry.amount.checked_sub(change).ok_or_else(invalid)?;
    let fees = Fees::new(gross, 0, gross, gross).and_then(|f| f.plan_registration_charge(metadata)).map_err(|_| invalid())?;
    let unsigned = Transaction::new(
        TX_VERSION,
        vec![TransactionInput::new(point, vec![], 0, 1)],
        tx.outputs.clone(),
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE,
        0,
        tx.payload.clone(),
    );
    let storage = MassCalculator::new_with_consensus_params(params)
        .calc_contextual_masses(&PopulatedTransaction::new(&unsigned, vec![entry.clone()]))
        .ok_or_else(invalid)?
        .storage_mass;
    unsigned.set_mass(storage);
    CaseRelayRegistration { tx: unsigned, entry: entry.clone(), key: *sponsor, fees, storage }.verify_signed(tx)?;
    Ok(fees)
}

pub(in crate::positive_source::candidate::relay) fn observed(
    params: &Params,
    s: &Selected,
    auth: &Authorization,
    debit: TransactionOutpoint,
    external: TransactionOutpoint,
    tx: &Transaction,
    entries: &[UtxoEntry],
) -> io::Result<Fees> {
    let next = native_assignment_outpoint_v2(auth.terms.funding_outpoint);
    let excluded = [s.original, debit, external, next, native_assignment_outpoint_v2(auth.terms.payer_bond)];
    let fees = spent_fee(params, auth.origin.accepted_daa, tx, entries, auth.quote.fee, excluded)?;
    if tx.inputs.first().ok_or_else(held)?.previous_outpoint.transaction_id == next.transaction_id
        || auth.carrier_charge_material(fees).map_err(|_| invalid())? != auth.metadata_charge
    {
        return Err(invalid());
    }
    Ok(fees)
}

// Reopen only the pair live at the debit. A subsequently collected
// registration need not exist in the current projection.
pub(in crate::positive_source::candidate::relay) fn predecessor(
    params: &Params,
    before: &PalwStateCarriageVerifiedV1,
    funds: &FundingRow,
    next: &FundingRelayTermsV2,
    amount: u64,
) -> io::Result<Box<(Authorization, Custody)>> {
    let rows = PositiveRowsV2::new(&before.state);
    let read = |key| rows.read(key).map_err(|_| held())?.map(|row| row.body).ok_or_else(held);
    let funding = funds.current_outpoint.ok_or_else(held)?;
    let purpose = RelayFundingPurposeV2::CaseC;
    let NativeRowBody::FundingRelayAuthorization(auth) = read(NativeRowKey::FundingRelayAuthorization { funding, purpose })? else {
        return Err(held());
    };
    let NativeRowBody::FundingRelayCustody(custody) = read(NativeRowKey::FundingRelayCustody { funding, purpose })? else {
        return Err(held());
    };
    let created = funds.last_settlement.map_or(funds.funding_origin, |m| m.origin);
    if !auth.origin.in_earlier_block_than(created) {
        return Err(held());
    }
    check_predecessor_package_v2(next, &auth, &custody, &funds.payer_key, created, amount).map_err(|_| held())?;
    poster::selected_pair(params, &auth, &custody, &funds.payer_key, before.parent_daa)?;
    Ok(Box::new((auth, custody)))
}

// The registration must be in an earlier accepting block. Its pending
// pair survives in the state committed by the op12 header, even when the
// continuation has since moved and today's projection has another pair.
fn pending(
    params: &Params,
    before: &PalwStateCarriageVerifiedV1,
    report: &Observation,
    settlement: &Position,
    (spend, locked, index): (&Transaction, &UtxoEntry, u32),
    terms_id: Hash64,
    delivery: &Delivery,
) -> io::Result<Box<Prior>> {
    let s = report.status.as_ref().map_err(|_| held())?;
    let rows = PositiveRowsV2::new(&before.state);
    let read = |key| rows.read(key).map_err(|_| held())?.map(|row| row.body).ok_or_else(held);
    let funding = point(spend, index);
    before.state.check_assignment_debit_points_v2(spend, Some(funding)).map_err(|_| held())?;
    let purpose = RelayFundingPurposeV2::CaseC;
    let NativeRowBody::FundingRelayAuthorization(auth) = read(NativeRowKey::FundingRelayAuthorization { funding, purpose })? else {
        return Err(held());
    };
    let NativeRowBody::FundingRelayCustody(custody) = read(NativeRowKey::FundingRelayCustody { funding, purpose })? else {
        return Err(held());
    };
    let t = auth.terms;
    let a = rows.assignment(t.assignment).map_err(|_| held())?;
    let used = a.use_row.as_ref().ok_or_else(held)?;
    let NativeRowBody::Funding(current) = read(NativeRowKey::Funding(used.case))? else { return Err(held()) };
    let debit = spend.inputs.first().ok_or_else(held)?;
    let (payer, _) = all_unlock(&debit.signature_script)?;
    check_legs(s, &current)?;
    let at = auth.origin;
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    if t.id().0 != terms_id.as_bytes()
        || a.assignment.bundle.terms.network.0 != network.as_bytes()
        || s.recipient != blake2b_512_address_payload(&a.assignment.worker_key)
        || s.original != native_assignment_outpoint_v2(current.original_outpoint)
        || t.assignment.0.0 != s.assignment.as_bytes()
        || used.case.0.0 != s.case.as_bytes()
        || used.result.0.0 != report.query.result.as_bytes()
        || current.payer_key != *payer
        || !case_funding_coin_matches_v2(&current, debit.previous_outpoint, locked)
        || auth.fees.registration_quote(&auth.policy, &auth.physical, &t, at.accepted_daa).map_err(|_| held())? != auth.quote
        || at.accepting_block.0 == settlement.accepting_block.as_bytes()
        || at.accepted_blue_score >= settlement.accepted_blue_score
        || before.parent_daa > settlement.accepted_daa
        || !custody.pending_slot_occupied(&auth, settlement.accepted_daa).map_err(|_| held())?
    {
        return Err(held());
    }
    check_registered_at(at.accepted_daa, settlement.accepted_daa, t.register_before_daa, t.funding_admission_before_daa)?;
    check_case_relay_continuation_account_v2(&t, &a.assignment, &current, at).map_err(|_| held())?;
    let prior = predecessor(params, before, &current, &t, locked.amount)?;
    poster::selected_pair(params, &auth, &custody, payer, before.parent_daa)?;
    let receipt = posted::original(&before.state, report, delivery, &a.assignment)?;
    Ok(Box::new(Prior { auth, custody, funds: current, receipt, prior }))
}

pub(in crate::positive_source::candidate::relay) async fn reopen(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    report: &Observation,
    (delivery, payment_carrier): (&Delivery, Hash64),
    settlement: &Position,
    (spend, entries, index, total): (&Transaction, &[UtxoEntry], u32, u64),
    saved: &Transaction,
    terms_id: Hash64,
) -> io::Result<(FundingRelayTermsV2, Fees, bool)> {
    let s = report.status.as_ref().map_err(|_| held())?;
    let [debit, external] = spend.inputs.as_slice() else { return Err(held()) };
    let pair = {
        let (before, header) = Box::pin(checkpoint(client, params, settlement.accepting_block)).await?;
        if header.daa_score != settlement.accepted_daa || header.blue_score != settlement.accepted_blue_score {
            return Err(held());
        }
        let [locked, _] = entries else { return Err(held()) };
        sponsor::wallet_debit(params, &before, settlement.accepted_daa, spend, entries)?;
        pending(params, &before, report, settlement, (spend, locked, index), terms_id, delivery)?
    };
    Box::pin(posted::confirm(client, params, report, payment_carrier, &pair, total)).await?;
    let Prior { auth, custody, .. } = &*pair;
    let at = auth.origin;
    let position = Position {
        accepting_block: Hash64::from_bytes(at.accepting_block.0),
        transaction: Hash64::from_bytes(at.carrier_transaction.0),
        accepted_daa: at.accepted_daa,
        accepted_blue_score: at.accepted_blue_score,
        tx_ordinal: at.accepted_tx_ordinal,
    };
    let pin = (report.query.selected_parent, s.import_epoch, s.generation);
    Box::pin(sponsor::registered_carrier(client, params, pin, &pair.prior.0, &pair.prior.1, None)).await?;
    let before = Box::pin(sponsor::required_parent(client, params, &position)).await?;
    let (_, _, fees) = accepted_with_inputs(client, params, pin, &position, Some(1), |carrier, tx, entries| {
        let body = custody.registration_body(auth);
        if carrier.as_bytes() != at.carrier_block.0 || !funding_relay_carrier_matches_v2(&body, &tx.payload) {
            return Err(held());
        }
        sponsor::wallet_registration(params, &before, at.accepted_daa, tx, &entries)?;
        let fees = observed(params, s, auth, debit.previous_outpoint, external.previous_outpoint, tx, &entries)?;
        execution::check_saved_carrier(saved, tx, fees, MAX_SOMPI)?;
        Ok(fees)
    })
    .await?;
    let (sponsor, _) = all_unlock(&saved.inputs.first().ok_or_else(held)?.signature_script)?;
    Ok((auth.terms, fees, sponsor == &auth.payer_key))
}
