//! Read-only cooperative A return. An op243 parent and a virtual coin
//! observation can price an R2, but never replace the native Open, close,
//! registration carrier or fee replay. No signatures are produced here.
pub(super) mod close;
pub(super) mod continuity;
mod join;
mod open;
use super::*;
use crate::positive_source::assignment::{
    VirtualCoins, committed_assignment_refund_quote, expected_refund_entry, observed_virtual_coins,
};
pub use join::{AssignmentJoinFull, AssignmentJoinObservation, observed_assignment_join};
use kaspa_consensus_core::{
    constants::MAX_SOMPI,
    mass::UtxoCell,
    palw_positive_assignment_funds_v2::check_assignment_relay_continuation_account_v2,
    palw_positive_rows_v2::PositiveRowsV2,
    palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    palw_state_v2::{UnusedAssignmentRefundQuoteV2, bound_poster_relay_v2},
};
use kaspa_rpc_core::RpcHeader;
use misaka_palw_positive_contract::{
    assignment::journal::AssignmentJournalEventKindV2,
    native::NativeRowKey,
    rows::{AcceptedOrigin, NativeRowBody},
};

#[derive(Clone, Copy)]
pub struct AssignmentRefundFees {
    pub point: TransactionOutpoint,
    pub spend_fee: u64,
    pub metadata_cap: u64,
}

pub struct AssignmentRefundDraft {
    pub quote: UnusedAssignmentRefundQuoteV2,
    /// Terminal refund horizon in the original Open, not the earlier
    /// journal cutoff used by this partial return.
    pub original_refund_before_daa: Option<u64>,
    pub virtual_daa: u64,
    pub debit_entry: UtxoEntry,
    pub fee_entry: UtxoEntry,
    pub spend: Transaction,
    pub successor: FundingRelayTermsV2,
    pub metadata: FundingRelayMoneyQuoteV2,
    /// Present only for an exact pending pair at the committed parent.
    pub registration: Option<Hash64>,
}

fn unavailable() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "unused Assignment return needs two current payer coins, selected Open/close and relay carriers, and sufficient fee bounds",
    )
}

// Size the two ordinary ALL unlocks, but return only an unsigned draft.
fn draft(
    params: &Params,
    now: u64,
    q: &UnusedAssignmentRefundQuoteV2,
    entries: &[UtxoEntry; 2],
    fees: AssignmentRefundFees,
    paid: Option<&Transaction>,
) -> io::Result<Transaction> {
    let [locked, fee] = entries;
    if now >= q.before_daa
        || now < q.receipt.origin.accepted_daa
        || q.continued == 0
        || fees.metadata_cap == 0
        || fees.metadata_cap == u64::MAX
        || !selected::fee::ordinary(params, now, fees.point, fee, q.recipient)
        || locked.amount.checked_add(fee.amount).is_none_or(|sum| sum > MAX_SOMPI)
    {
        return Err(unavailable());
    }
    let mut tx = unsigned_partial(
        (q.debit, locked.amount, &locked.script_public_key),
        (q.recipient, q.returned, q.continued),
        &q.partial_payload().map_err(|_| unavailable())?,
        (fees.point, fee, fees.spend_fee),
    )?;
    let inputs = [UtxoCell::from(locked), UtxoCell::from(fee)];
    let storage = match paid {
        Some(signed) => selected::fee::paid_partial_storage(params, &tx, inputs, signed),
        None => selected::fee::partial_storage(params, &mut tx, inputs, fees.spend_fee),
    }
    .ok_or_else(unavailable)?;
    tx.set_mass(storage);
    Ok(tx)
}

pub(super) fn selected_pair(
    params: &Params,
    auth: &Authorization,
    custody: &Custody,
    key: &[u8; PUBKEY_BYTES],
    parent_daa: u64,
) -> io::Result<()> {
    let at = auth.origin.accepted_daa;
    let scope = params.palw_positive_funding_relay_rule_scope_v2_at(at).ok_or_else(unavailable)?;
    let fence = params.palw_positive_funding_relay_v2_at(at).ok_or_else(unavailable)?;
    if at > parent_daa
        || auth.origin.event_ordinal != 0
        || auth.terms.relay_ruleset != scope.ruleset()
        || auth.policy != fence.policy
        || auth.physical != fence.physical
        || auth.fees != fence.fees
        || &auth.payer_key != key
    {
        return Err(unavailable());
    }
    custody.check_pair(auth).map_err(|_| unavailable())?;
    check_signatures(&custody.registration_body(auth), key)
}

pub(super) fn position(publication: &PositionPublication, at: AcceptedOrigin) -> io::Result<((Hash64, u64, u64), Position)> {
    if at.event_ordinal != 0 {
        return Err(unavailable());
    }
    let pin = (
        publication.selected_block(),
        publication.import_epoch().ok_or_else(unavailable)?,
        publication.virtual_generation().ok_or_else(unavailable)?,
    );
    let position = Position {
        accepting_block: Hash64::from_bytes(at.accepting_block.0),
        transaction: Hash64::from_bytes(at.carrier_transaction.0),
        accepted_daa: at.accepted_daa,
        accepted_blue_score: at.accepted_blue_score,
        tx_ordinal: at.accepted_tx_ordinal,
    };
    Ok((pin, position))
}

// An observed UTXO is not evidence of the selected acceptance of a
// registration or cancellation. Use the same ordered carrier proof as C.
pub(super) async fn reopen(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    at: AcceptedOrigin,
    check: impl FnOnce(&Transaction) -> bool,
) -> io::Result<()> {
    reopen_matching(client, params, publication, at, None, check).await
}

// A saved plan may predate a reorg. An ALL signature does not pin the
// DAA or coinbase flag of either the registration or payment input.
fn same_inputs(expected: &[UtxoEntry], accepted: &[UtxoEntry], at: u64) -> bool {
    (1..=2).contains(&expected.len()) && expected == accepted && accepted.iter().all(|coin| coin.block_daa_score <= at)
}

pub(super) async fn reopen_matching(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    publication: &PositionPublication,
    at: AcceptedOrigin,
    expected: Option<&[UtxoEntry]>,
    check: impl FnOnce(&Transaction) -> bool,
) -> io::Result<()> {
    let (pin, position) = position(publication, at)?;
    // The saved registration uses one ordinary input. The payer return
    // uses two, including the locked A account; do not relabel input 0.
    let before = if expected.is_some() { Some(Box::pin(sponsor::required_parent(client, params, &position)).await?) } else { None };
    accepted_with_inputs(client, params, pin, &position, expected.map(|coins| coins.len()), |source, tx, entries| {
        match expected {
            Some([_]) => {
                sponsor::wallet_registration(params, before.as_deref().ok_or_else(missing_history)?, at.accepted_daa, tx, &entries)?
            }
            Some(_) => {
                let parent = before.as_deref().ok_or_else(missing_history)?;
                parent.state.check_assignment_debit_points_v2(tx, Some(point(tx, 1))).map_err(|_| unavailable())?;
                sponsor::wallet_debit(params, parent, at.accepted_daa, tx, &entries)?
            }
            None => {}
        }
        (source.as_bytes() == at.carrier_block.0
            && expected.is_none_or(|coins| same_inputs(coins, &entries, at.accepted_daa))
            && check(tx))
        .then_some(())
        .ok_or_else(unavailable)
    })
    .await
    .map_err(|e| history_context(e, unavailable))?;
    Ok(())
}

/// Prepare the exact unsigned op12 and the corresponding R2 terms together.
/// The caller pins selection before fetching the carriage and rechecks its
/// publication and read session after the operation. Never submit a quote.
pub async fn plan_assignment_refund(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    view: &PalwStateCarriageVerifiedV1,
    selected: &RpcHeader,
    assignment: Hash64,
    publication: &PositionPublication,
    fees: AssignmentRefundFees,
) -> io::Result<AssignmentRefundDraft> {
    Ok(selected_refund(client, params, view, selected, assignment, publication, fees, None).await?.0)
}

pub(super) async fn selected_refund(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    view: &PalwStateCarriageVerifiedV1,
    selected: &RpcHeader,
    assignment: Hash64,
    publication: &PositionPublication,
    fees: AssignmentRefundFees,
    saved: Option<&SavedAssignmentRegistration<'_>>,
) -> io::Result<(AssignmentRefundDraft, [u8; PUBKEY_BYTES])> {
    let q = committed_assignment_refund_quote(params, view, selected, assignment)?;
    let expected = expected_refund_entry(view, assignment, &q)?;
    let VirtualCoins::Read { virtual_daa: now, entries } =
        observed_virtual_coins(client, params, selected, publication, &[q.debit, fees.point]).await?
    else {
        return Err(unavailable());
    };
    let [Some(debit), Some(fee)] = entries.as_slice() else { return Err(unavailable()) };
    if debit != &expected || now < selected.daa_score {
        return Err(unavailable());
    }
    rebuild(client, params, view, publication, q, now, [expected, fee.clone()], fees, RegistrationSource::Lookup(saved)).await
}

// Only the historical reader can pass both Full carriers from the same
// selected publication. Local packets must still go through Lookup.
pub(super) enum RegistrationSource<'a> {
    Lookup(Option<&'a SavedAssignmentRegistration<'a>>),
    Historical { origin: AcceptedOrigin, registration: &'a Transaction, payment: &'a Transaction },
}

// The live planner and historical receipt reader supply different inputs.
// Share the exact spend, original role checks and R2 admission rules.
pub(super) async fn rebuild(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    view: &PalwStateCarriageVerifiedV1,
    publication: &PositionPublication,
    q: UnusedAssignmentRefundQuoteV2,
    now: u64,
    entries: [UtxoEntry; 2],
    fees: AssignmentRefundFees,
    source: RegistrationSource<'_>,
) -> io::Result<(AssignmentRefundDraft, [u8; PUBKEY_BYTES])> {
    view.state.gc2_court_ordinary_input_v3(fees.point)?;
    let payment = match &source {
        RegistrationSource::Lookup(_) => None,
        RegistrationSource::Historical { payment, .. } => Some(*payment),
    };
    let spend = draft(params, now, &q, &entries, fees, payment)?;
    let next = q.check_draft(&view.state, now, &spend, &entries, fees.spend_fee).map_err(|_| unavailable())?;
    let rows = PositiveRowsV2::new(&view.state);
    let rooted = rows.assignment(q.assignment).map_err(|_| unavailable())?;
    let (a, f) = (&rooted.assignment, &rooted.funding);
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    if a.bundle.terms.network.0 != network.as_bytes() {
        return Err(unavailable());
    }
    let (old, prior) = bound_poster_relay_v2(&view.state, a, f).map_err(|_| unavailable())?;
    selected_pair(params, &old, &prior, &f.payer_key, view.parent_daa)?;
    let (output, target) = continuation(&spend, f.original_outpoint, f.original_outpoint, a.bundle.id(), q.continued)?;
    if output != next {
        return Err(unavailable());
    }
    let purpose = RelayFundingPurposeV2::PosterA;
    let read = |key| rows.read(key).map(|v| v.map(|row| row.body)).map_err(|_| unavailable());
    let Some(NativeRowBody::AssignmentJournalFrame(open)) =
        read(NativeRowKey::AssignmentJournalFrame { assignment: q.assignment, ordinal: 0 })?
    else {
        return Err(unavailable());
    };
    if open.header.kind != AssignmentJournalEventKindV2::Open || open.header.origin != a.origin || f.funding_origin != a.origin {
        return Err(unavailable());
    }
    let close = close::selected(view, &rooted.journal, q.receipt, None)?.close;
    let open_raw = Box::pin(open::selected(client, params, publication, &open)).await?;
    let original = Box::pin(open::accepted(client, params, publication, a, &open, open_raw.as_deref(), |tx| {
        tx.outputs
            .get(q.debit.index as usize)
            .is_some_and(|out| out.value == entries[0].amount && out.script_public_key == entries[0].script_public_key)
    }))
    .await?;
    let original = original.map(|o| o.relay);
    drop(open_raw);
    reopen(client, params, publication, close.header.origin, |tx| {
        tx.payload.strip_prefix(&[1, 0, 176]).is_some_and(|raw| {
            close::inner_extent(&close, raw)
                && kaspa_consensus_core::palw_positive_assignment_funds_v2::authenticated_return_close_v2(
                    &close.header,
                    a,
                    raw,
                    &f.payer_key,
                )
        })
    })
    .await?;
    let (pin, _) = position(publication, old.origin)?;
    Box::pin(sponsor::registered_carrier(client, params, pin, &old, &prior, None)).await?;
    let reserve = a.bundle.terms.reserve_until_daa;
    let (successor, metadata, registration, margin) = match (
        read(NativeRowKey::FundingRelayAuthorization { funding: next, purpose })?,
        read(NativeRowKey::FundingRelayCustody { funding: next, purpose })?,
    ) {
        (None, None) if matches!(source, RegistrationSource::Lookup(None)) => {
            let fence = params.palw_positive_funding_relay_v2_at(now).ok_or_else(unavailable)?;
            let p = &fence.policy;
            // Keep the whole A reservation, but never allow a partial
            // spend to enter at or beyond the original journal cutoff.
            let mut window = selected::payer_window(
                now,
                reserve,
                p.register_window_daa,
                p.funding_window_daa,
                p.custody_window_daa,
                p.rollback_margin_daa,
                fees.metadata_cap,
            )?;
            window.funding_admission_before_daa = window.funding_admission_before_daa.min(q.before_daa);
            window.register_before_daa = window.register_before_daa.min(window.funding_admission_before_daa);
            let terms = successor_terms(params, &old, window, purpose, next, target, q.continued)?;
            check_case_relay_minimum_replay_v2(&terms, &fence.physical, open.header.payload_bytes).map_err(|_| unavailable())?;
            view.state.check_poster_registration_room_v2(now, &terms, fence).map_err(|_| unavailable())?;
            let cost = fence.fees.registration_quote(p, &fence.physical, &terms, now).map_err(|_| unavailable())?;
            (terms, cost, None, p.rollback_margin_daa)
        }
        (Some(NativeRowBody::FundingRelayAuthorization(auth)), Some(NativeRowBody::FundingRelayCustody(custody))) => {
            let t = auth.terms;
            selected_pair(params, &auth, &custody, &f.payer_key, view.parent_daa)?;
            check_registered_at(auth.origin.accepted_daa, now, t.register_before_daa, t.funding_admission_before_daa)?;
            check_assignment_relay_continuation_account_v2(&t, a, f, auth.origin).map_err(|_| unavailable())?;
            check_case_relay_minimum_replay_v2(&t, &auth.physical, open.header.payload_bytes).map_err(|_| unavailable())?;
            if !custody.pending_slot_occupied(&auth, now).map_err(|_| unavailable())?
                || custody.binding.is_some()
                || t.target != target
                || t.funding_outpoint != next
                || t.expected_amount != q.continued
                || auth.quote.fee > fees.metadata_cap
                || t.custody_until_daa.checked_sub(auth.policy.rollback_margin_daa).is_none_or(|end| end < reserve)
            {
                return Err(unavailable());
            }
            let matches_body = |tx: &Transaction| funding_relay_carrier_matches_v2(&custody.registration_body(&auth), &tx.payload);
            match source {
                RegistrationSource::Lookup(Some(saved)) => {
                    reopen_matching(client, params, publication, auth.origin, Some(std::slice::from_ref(saved.entry)), |tx| {
                        matches_body(tx) && saved.check(params, &auth, &custody, tx, q.debit, fees.point).is_ok()
                    })
                    .await?;
                }
                RegistrationSource::Lookup(None) => {
                    Box::pin(sponsor::registered_carrier(client, params, pin, &auth, &custody, None)).await?;
                }
                RegistrationSource::Historical { origin, registration, .. } => {
                    if origin != auth.origin || !matches_body(registration) {
                        return Err(unavailable());
                    }
                }
            }
            (t, auth.quote, Some(Hash64::from_bytes(auth.origin.carrier_transaction.0)), auth.policy.rollback_margin_daa)
        }
        _ => return Err(unavailable()),
    };
    if let Some(original) = original {
        original.check_poster_predecessor_v2(a, f, &successor, margin, &old, &prior).map_err(|_| unavailable())?;
    }
    check_predecessor_package_v2(&successor, &old, &prior, &f.payer_key, f.funding_origin, f.initial_locked)
        .map_err(|_| unavailable())?;
    if &crate::resident_job::live_publication(client, params, publication.selected_block()).await? != publication {
        return Err(unavailable());
    }
    let [debit_entry, fee_entry] = entries;
    Ok((
        AssignmentRefundDraft {
            quote: q,
            original_refund_before_daa: original.map(|r| r.refund_before_daa()),
            virtual_daa: now,
            debit_entry,
            fee_entry,
            spend,
            successor,
            metadata,
            registration,
        },
        f.payer_key,
    ))
}

#[cfg(test)]
#[test]
fn poster_draft_keeps_one_close_receipt_and_rebinds_the_successor_to_fee_change() {
    use kaspa_consensus_core::{config::params::SIMNET_PARAMS, palw_positive_relay_signature_v2::assignment_full_request_v2};
    let (q, mut coins, fees) = poster_inputs();
    let sender = q.recipient;
    let debit = q.debit;
    let coin = |amount| UtxoEntry::new(amount, p2pkh_mldsa87_spk(&sender.as_bytes()), 10, false);
    let h = Hash64::from_u64_word;
    let build = |now, coins, fees| draft(&SIMNET_PARAMS, now, &q, coins, fees, None);
    let spend = build(30, &coins, fees).unwrap();
    assert_eq!(spend.outputs.iter().map(|o| o.value).collect::<Vec<_>>(), [20_000_000, 70_000_000, 9_000_000]);
    assert!(spend.inputs.iter().all(|input| input.signature_script.is_empty()));
    assert!(assignment_full_request_v2(&spend).is_none());
    assert_eq!(&spend.payload[72..77], &[0, 1, 0, 0, 0]);
    assert_eq!(spend.payload[77..], borsh::to_vec(&q.receipt).unwrap());
    let other = build(30, &coins, AssignmentRefundFees { spend_fee: 2_000_000, ..fees }).unwrap();
    assert_ne!(point(&spend, 1), point(&other, 1));
    assert!(build(40, &coins, fees).is_err());
    assert!(build(30, &coins, AssignmentRefundFees { point: debit, ..fees }).is_err());
    coins[1] = coin(fees.spend_fee + 1);
    assert!(build(30, &coins, fees).is_err());
    coins[1] = coin(fees.spend_fee);
    assert_eq!(build(30, &coins, fees).unwrap().outputs.len(), 2);
    coins[1].script_public_key = p2pkh_mldsa87_spk(&h(19).as_bytes());
    assert!(build(30, &coins, fees).is_err());
}

#[cfg(test)]
#[test]
fn paid_poster_return_replays_both_inputs_without_requiring_a_fresh_relay_quote() {
    use kaspa_consensus_core::{
        config::params::SIMNET_PARAMS,
        mass::{MLDSA87_P2PKH_UNLOCK_BYTES, calc_storage_mass},
    };
    let (q, coins, mut fees) = poster_inputs();
    fees.spend_fee = 1;
    let replay = |paid: Option<&Transaction>| draft(&SIMNET_PARAMS, 30, &q, &coins, fees, paid);
    assert!(replay(None).is_err());
    let mut signed = unsigned_partial(
        (q.debit, coins[0].amount, &coins[0].script_public_key),
        (q.recipient, q.returned, q.continued),
        &q.partial_payload().unwrap(),
        (fees.point, &coins[1], fees.spend_fee),
    )
    .unwrap();
    // The stand-ins model mass only. payment_at must authenticate
    // both ALL unlocks before returning a receipt.
    for input in &mut signed.inputs {
        input.signature_script.resize(MLDSA87_P2PKH_UNLOCK_BYTES, 1);
    }
    signed.finalize();
    let storage = calc_storage_mass(
        false,
        coins.iter().map(UtxoCell::from),
        signed.outputs.iter().map(Into::into),
        SIMNET_PARAMS.storage_mass_parameter,
    )
    .unwrap();
    signed.set_mass(storage);
    assert_eq!(replay(Some(&signed)).unwrap().mass(), storage);
    signed.set_mass(storage + 1);
    assert!(replay(Some(&signed)).is_err());
    signed.set_mass(storage);
    signed.outputs[2].value -= 1;
    signed.finalize();
    assert!(replay(Some(&signed)).is_err());
}

#[cfg(test)]
fn poster_inputs() -> (UnusedAssignmentRefundQuoteV2, [UtxoEntry; 2], AssignmentRefundFees) {
    use misaka_palw_positive_contract::{
        assignment::{AssignmentId, rows::AssignmentStatusV2},
        identity::Digest,
        rows::{AcceptedMaterial, AcceptedOrigin},
    };
    let h = Hash64::from_u64_word;
    let sender = h(10);
    let debit = TransactionOutpoint::new(h(11), 0);
    let close = AcceptedOrigin {
        accepting_block: NativeHash64(h(12).as_bytes()),
        carrier_block: NativeHash64(h(13).as_bytes()),
        carrier_transaction: NativeHash64(h(14).as_bytes()),
        accepted_tx_ordinal: 1,
        event_ordinal: 0,
        accepted_daa: 20,
        accepted_blue_score: 15,
    };
    let q = UnusedAssignmentRefundQuoteV2 {
        assignment: AssignmentId(Digest(h(16).as_bytes())),
        status: AssignmentStatusV2::Cancelled,
        debit,
        recipient: sender,
        worker: 16_000_000,
        surplus: 4_000_000,
        returned: 20_000_000,
        continued: 70_000_000,
        before_daa: 40,
        receipt: AcceptedMaterial { origin: close, digest: Digest(h(17).as_bytes()) },
    };
    let coin = |amount| UtxoEntry::new(amount, p2pkh_mldsa87_spk(&sender.as_bytes()), 10, false);
    let coins = [coin(90_000_000), coin(10_000_000)];
    let fees = AssignmentRefundFees { point: TransactionOutpoint::new(h(18), 0), spend_fee: 1_000_000, metadata_cap: 10_000 };
    (q, coins, fees)
}

#[cfg(test)]
#[test]
fn resumed_poster_payment_reopens_the_registration_and_both_payment_inputs_after_selection_changes() {
    let coin = |n| UtxoEntry::new(100, p2pkh_mldsa87_spk(&[9; 64]), n, false);
    let pair = [coin(10), coin(11)];
    for saved in [&pair[..1], &pair[..]] {
        assert!(same_inputs(saved, saved, 11));
        assert!(!same_inputs(saved, saved, 9));
        assert!(!same_inputs(saved, &[], 11));
        for index in 0..saved.len() {
            let mut other = saved.to_vec();
            other[index].is_coinbase = true;
            assert!(!same_inputs(saved, &other, 11));
            other[index].is_coinbase = false;
            other[index].block_daa_score -= 1;
            assert!(!same_inputs(saved, &other, 11));
        }
    }
    assert!(!same_inputs(&pair, &[coin(11), coin(10)], 11));
}
