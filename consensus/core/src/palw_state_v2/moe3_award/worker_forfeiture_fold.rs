//! The forfeiture arm shares G05's one-Claim cursor and atomic UTXO effect.
//! It runs before the successful-Claim maturity gate: a refutation authorizes
//! only its separately signed worker-loss leg, never service maturity.
use super::super::gc2_original_receipt::{consumption_matches_source, forfeiture_contract};
use super::maturity_progress::MaturitySearch;
use super::maturity_receipt::{MATURE, PRICE, TERMINAL, claim_key};
use super::worker_forfeiture::*;
use super::*;
use crate::{tx::UtxoEntry, utxo::utxo_view::UtxoView};

pub(super) enum ForfeitureOutcome {
    NotApplicable,
    Closed(Option<super::maturity::DeferredSourceDebit>),
}

#[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
pub(super) fn advance(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    selected_parent: Hash64,
    candidate: Hash64,
    genesis: Hash64,
    claim: Hash64,
    locked: &LockedAward,
    award: &AwardReceipt,
    funding: &IssuedFunding,
    composed: &impl UtxoView,
    ancestry: &mut impl FnMut(Hash64, Hash64) -> Result<bool, &'static str>,
) -> Result<ForfeitureOutcome, PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    let point = builder.state.last_point().copied().ok_or(bad("missing forfeiture point"))?;
    if point.block != candidate || parent.last_point().is_none_or(|p| p.block != selected_parent) || candidate == selected_parent {
        return Err(bad("forfeiture differs from selected candidate edge"));
    }
    let opening_route = parent.kernel_route.as_ref().ok_or(bad("missing forfeiture parent"))?;
    let route = builder.state.kernel_route.as_ref().ok_or(bad("missing forfeiture candidate"))?;
    let prior = opening(opening_route, claim, locked, award, funding).map_err(bad)?;
    // Previously released rights and reserves are outside this new authority.
    if opening_route.aux.contains_key(&(TABLE, claim_key(MATURE, claim))) || award.market_terminal.is_some() {
        return Ok(ForfeitureOutcome::NotApplicable);
    }
    let Some((authorized, parent_source)) =
        forfeiture_contract(opening_route, claim).map_err(|_| bad("invalid original GC2 forfeiture consent"))?
    else {
        if prior.is_some() {
            return Err(bad("forfeiture lost its original GC2 source"));
        }
        return Ok(ForfeitureOutcome::NotApplicable);
    };
    let (current, current_source) = forfeiture_contract(route, claim)
        .map_err(|_| bad("invalid current GC2 forfeiture consent"))?
        .ok_or(bad("GC2 forfeiture authority disappeared"))?;
    if parent_source != current_source
        || authority_digest(&authorized) != authority_digest(&current)
        || point.daa_score < authorized.from_daa
        || point.daa_score < authorized.open_daa
        || authorized.claim != claim
        || authorized.reservation != award.reservation
        || parent.qf1_source_close(claim) != Some(authorized.execution_anchor)
        || builder.state.qf1_source_close(claim) != Some(authorized.execution_anchor)
    {
        return Err(bad("forfeiture changed the original signed GC2 contract"));
    }
    let Some(refuted) = builder.state.qf1_first_refutation(claim) else {
        if prior.is_some() {
            return Err(bad("forfeiture lost its first Court receipt"));
        }
        return Ok(ForfeitureOutcome::NotApplicable);
    };
    if parent.qf1_first_refutation(claim).is_some_and(|old| old != refuted)
        || !builder.state.qf1_same_v5_final_contract(parent, claim).map_err(bad)?
        || !super::maturity_candidate::on_candidate_chain(award.block, selected_parent, selected_parent, candidate, ancestry)
            .map_err(bad)?
    {
        return Err(bad("forfeiture changed the selected original award or Court receipt"));
    }
    for key in [
        row(b'L', claim.as_byte_slice()),
        row(b'r', claim.as_byte_slice()),
        row(b'U', claim.as_byte_slice()),
        claim_key(RECEIPT, claim),
    ] {
        if opening_route.aux.get(&(TABLE, key.clone())) != route.aux.get(&(TABLE, key)) {
            return Err(bad("forfeiture custody changed before its one-Claim pass"));
        }
    }
    for key in [funding_owner_key(funding.outpoint), row(b's', award.source.as_byte_slice()), row(b'w', award.work.as_byte_slice())] {
        if opening_route.aux_row::<Hash64>(TABLE, &key) != Some(claim) || route.aux_row::<Hash64>(TABLE, &key) != Some(claim) {
            return Err(bad("forfeiture source or work belongs to another Claim"));
        }
    }
    for key in [
        claim_key(MATURE, claim),
        claim_key(TERMINAL, claim),
        claim_key(PRICE, claim),
        super::maturity_receipt::debit_key(claim, 0),
        super::maturity_receipt::debit_key(claim, 1),
        super::maturity_receipt::debit_key(claim, 2),
        claim_key(super::market_expiry::BURN, claim),
    ] {
        if route.aux.contains_key(&(TABLE, key)) {
            return Err(bad("forfeiture conflicts with an existing economic effect"));
        }
    }
    locked.check(route, claim, award, funding).map_err(bad)?;
    award.check_conservation().map_err(bad)?;
    let reference = Moe2AwardReference {
        claim,
        attempt: funding.attempt,
        close: authorized.execution_anchor,
        slot: authorized.slot,
        reservation: award.reservation,
    };
    for (view, source) in [(opening_route, &parent_source), (route, &current_source)] {
        if !consumption_matches_source(view, source, reference, award.work)
            .map_err(|_| bad("invalid GC2 worker forfeiture attempt binding"))?
        {
            return Err(bad("worker forfeiture has no matching full-width attempt consumption"));
        }
    }
    // This arm only handles v5 LockedAward. Its original LP expiry still
    // requires successful Claim maturity, which a refutation cannot satisfy.
    // A new D-loss receipt never grants an independent LP/service expiry right.
    if prior.is_some() {
        return Ok(ForfeitureOutcome::Closed(None));
    }
    let (outpoint, amount) = (funding.outpoint, funding.output_value);
    let entry = composed.get(&outpoint).ok_or(bad("original forfeiture source is absent"))?;
    check_entry(&entry, amount, genesis, reference, None).map_err(bad)?;
    let loss = ForfeitureReceipt::create(&authorized, &refuted, award, funding, candidate, point.daa_score, &entry).map_err(bad)?;
    let current = loss.remainder;
    if let Some((out, _)) = current
        && (out == outpoint || composed.get(&out).is_some())
    {
        return Err(bad("forfeiture purpose remainder collides with a UTXO"));
    }
    let worker_total = builder
        .state
        .moe3_total_worker_forfeit()?
        .checked_add(u128::from(loss.worker_d))
        .ok_or(bad("worker forfeiture total overflows"))?;
    builder.write_kernel_row_encoded_v1(TABLE, &claim_key(RECEIPT, claim), Some(&loss))?;
    builder.write_kernel_row(TABLE, MaturitySearch::key(claim), None)?;
    builder.write_kernel_row_encoded_v1(TABLE, TOTAL_D, Some(&worker_total))?;
    let view =
        opening(builder.state.kernel_route.as_ref().ok_or(bad("missing forfeiture candidate ledger"))?, claim, locked, award, funding)
            .map_err(bad)?
            .ok_or(bad("missing completed forfeiture receipt"))?;
    if view.current != current {
        return Err(bad("forfeiture planned remainder differs from receipts"));
    }
    let remainder = current.map(|(out, amount)| {
        let mut kept = entry.clone();
        kept.amount = amount;
        (out, kept)
    });
    Ok(ForfeitureOutcome::Closed(Some(super::maturity::DeferredSourceDebit::from_custody(outpoint, entry, remainder))))
}

fn check_entry(
    entry: &UtxoEntry,
    amount: u64,
    genesis: Hash64,
    reference: Moe2AwardReference,
    daa: Option<u64>,
) -> Result<(), &'static str> {
    if !entry.is_coinbase
        || entry.amount != amount
        || entry.script_public_key != deferred_source_script(genesis, reference)
        || daa.is_some_and(|daa| entry.block_daa_score != daa)
    {
        return Err("forfeiture source differs from authenticated custody");
    }
    Ok(())
}
