//! Custody of the two current Minimal GC2 postage coins. The pool
//! receives each carrier independently. Only a complete pair may be mined.
pub(super) mod body;
use super::*;
use kaspa_consensus_core::{
    errors::tx::TxRuleError,
    palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource},
    palw_native_resource_v1::NativeCoverageV1,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        panel_material::REPLY_TAG,
        qf1_terminal_carrier::{Qf1FilingSource, Qf1TerminalCarrier},
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Leg {
    claim: Hash64,
    parent: BlockHash,
    attempt: [u8; 32],
    reply: bool,
}

fn unavailable() -> TxRuleError {
    TxRuleError::LocalNativeCapacityUnavailable(NativeCoverageV1::unsupported::<Leg>(
        "Minimal GC2 supplier inputs",
        "missing or inconsistent selected supplier state",
    ))
}

fn held(
    tx: &Transaction,
    mut owner: impl FnMut(TransactionOutpoint) -> std::io::Result<Option<Hash64>>,
) -> TxResult<Option<(TransactionOutpoint, Hash64)>> {
    for input in &tx.inputs {
        let point = input.previous_outpoint;
        if let Some(claim) = owner(point).map_err(|_| unavailable())? {
            if tx.inputs.len() != 1 {
                return Err(TxRuleError::SpendsNonReleasableBond(point));
            }
            return Ok(Some((point, claim)));
        }
    }
    Ok(None)
}

fn reply(tx: &Transaction) -> bool {
    tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(REPLY_TAG)
}

fn pending_spend(
    tx: &Transaction,
    paid: Option<[kaspa_consensus_core::palw_tb1::panel_material::MaterialPayment; 2]>,
) -> TxResult<()> {
    // The reply at this tip has already moved both locks to change. The
    // virtual UTXO view may still expose both old inputs before acceptance.
    if let Some(legs) = paid {
        for input in &tx.inputs {
            if legs.iter().any(|leg| leg.input == input.previous_outpoint) {
                return Err(TxRuleError::SpendsNonReleasableBond(input.previous_outpoint));
            }
        }
    }
    Ok(())
}

fn payment_leg(tx: &Transaction, entry: &UtxoEntry, inputs: [TransactionOutpoint; 2], fees: [u64; 2]) -> Option<usize> {
    let ([input], [change]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else {
        return None;
    };
    let i = inputs.iter().position(|p| *p == input.previous_outpoint)?;
    let fee = entry.amount.checked_sub(change.value)?;
    if entry.is_coinbase
        || change.value == 0
        || entry.script_public_key != change.script_public_key
        || fee == 0
        || fee > fees[i]
        || !tx.id_is_current()
    {
        return None;
    }
    match i {
        0 if reply(tx) => Some(i),
        1 if Moe2AwardReference::is_carrier(tx) => Some(i),
        _ => None,
    }
}

fn check_leg(
    state: &PalwChainStateV2,
    daa: u64,
    tx: &Transaction,
    point: TransactionOutpoint,
    claim: Hash64,
    entry: UtxoEntry,
) -> Option<Leg> {
    let grant = state.qf1_supplier_funding(claim)?;
    let duty = state.qf1_supplier_liability(claim)?;
    let payer = kaspa_hashes::blake2b_512_address_payload(&state.bond(&duty.1)?.pubkey);
    let i = payment_leg(tx, &entry, grant.inputs, grant.fees)?;
    // The signed ceiling applies per leg. Remaining reimbursable postage
    // neither releases the change nor limits voluntary signed payment.
    if !grant.reuse_response_change
        || state.qf1_deadlines(claim).is_none()
        || !state.qf1_panel_material_pending(claim)
        || Qf1FilingSource::from_transaction(tx, |_| Some(entry)).funding != Some((point, payer))
    {
        return None;
    }
    let attempt = if i == 0 {
        let actor = Hash64::from_bytes(tx.payload.get(8..72)?.try_into().ok()?);
        if state.qf1_material_request_supplier(claim, actor)? != duty
            || !state.qf1_check_material_reply_payload(claim, actor, daa, &tx.payload).ok()?
        {
            return None;
        }
        state.qf1_pending_material_case_at(claim, actor, daa).ok()??.attempt()
    } else {
        let source = Moe2AwardSource::from_transactions([tx]).ok()?;
        let r = source.reference;
        if r.claim != claim {
            return None;
        }
        // Reopen the full Original (including its attempt label, EXEC,
        // slot and reservation). A response need not have reached Final.
        let _ = state.qf1_final_attempt_owner_for(r).ok()?;
        if let Some(context) = source.registration_context() {
            let close = state.fast_exec_close(r.close).ok()??;
            if close.close.rows.get(usize::try_from(r.slot).ok()?)?.context.as_slice() != context {
                return None;
            }
        }
        r.attempt
    };
    Some(Leg { claim, parent: state.last_point()?.block, attempt, reply: i == 0 })
}

impl VirtualStateProcessor {
    fn supplier_custody_at(&self, daa: u64) -> bool {
        let params = &self.native_redemption_params_v33;
        params.enforces_minimal_supplier_custody() && params.isolated_gc2_profile_at(daa).is_some_and(|p| p.manifest().version == 2)
    }

    // Run after the regular input, fee and script checks. Reuse their
    // populated coin under the very same virtual read guard.
    pub(super) fn checked_supplier_leg(
        &self,
        tx: &Transaction,
        daa: u64,
        source: Option<(BlockHash, &PalwChainStateV2)>,
        entry: Option<&UtxoEntry>,
        view: &impl UtxoView,
    ) -> TxResult<Option<Leg>> {
        if !self.supplier_custody_at(daa) || tx.inputs.is_empty() {
            return Ok(None);
        }
        let (parent, state) = source.ok_or_else(unavailable)?;
        if !state.minimal_supplier_custody_active(&self.native_redemption_params_v33, parent).map_err(|_| unavailable())? {
            return Ok(None);
        }
        pending_spend(tx, state.minimal_supplier_reply_at_tip(parent).map_err(|_| unavailable())?)?;
        let Some((point, claim)) = held(tx, |p| state.minimal_supplier_lock_owner(p))? else {
            return Ok(None);
        };
        // Relay callers can supply cached input entries. A dedicated
        // change coin is usable only once present in the guarded view.
        let coin = view.get(&point).ok_or(TxRuleError::MissingTxOutpoints)?;
        if entry != Some(&coin) || coin.block_daa_score > daa {
            return Err(TxRuleError::SpendsNonReleasableBond(point));
        }
        if let Some(mut meter) = self.transaction_validator.source_auth_meter(daa) {
            meter
                .reserve_native(tx)
                .and_then(|_| meter.reserve_ml_recheck(tx, 1))
                .map_err(|_| TxRuleError::AuthorizationResourceLimit)?;
        }
        check_leg(state, daa, tx, point, claim, coin).map(Some).ok_or(TxRuleError::SpendsNonReleasableBond(point))
    }

    // Account for the ALL payer recheck on the aggregate candidate, even
    // when the transaction is later omitted by another producer policy.
    pub(super) fn reserve_template_and_supplier_auth(
        &self,
        meter: &mut kaspa_consensus_core::pq_accounts::auth_limits::Block,
        state: Option<&PalwChainStateV2>,
        tx: &Transaction,
        daa: u64,
    ) -> bool {
        if self.supplier_custody_at(daa)
            && let Some(state) = state
            && tx.inputs.iter().any(|i| state.qf1_supplier_input_reserved(i.previous_outpoint))
            && state.last_point().is_some_and(|at| {
                state.minimal_supplier_custody_active(&self.native_redemption_params_v33, at.block).ok() == Some(true)
            })
            && matches!(held(tx, |p| state.minimal_supplier_lock_owner(p)), Ok(Some(_)))
        {
            let mut trial = meter.clone();
            if !self.reserve_template_source_auth(&mut trial, Some(state), tx, daa) || trial.reserve_ml_recheck(tx, 1).is_err() {
                return false;
            }
            *meter = trial;
            return true;
        }
        self.reserve_template_source_auth(meter, state, tx, daa)
    }
}

pub(super) type Checked = std::collections::HashMap<TransactionId, Leg>;

// The primary selector has already chosen its reply. A reference
// reserved by a different Claim cannot displace that choice on refill.
pub(super) fn competing_references<'a>(txs: &[Transaction], checked: &'a Checked) -> Option<impl Fn(&Transaction) -> bool + use<'a>> {
    if checked.len() < 3 {
        return None;
    }
    let mut answers = txs.iter().filter_map(|tx| checked.get(&tx.id())).filter(|leg| leg.reply);
    let answer = *answers.next()?;
    if answers.next().is_some() {
        return None;
    }
    Some(move |tx: &Transaction| {
        checked
            .get(&tx.id())
            .is_some_and(|leg| !leg.reply && (leg.claim, leg.parent, leg.attempt) != (answer.claim, answer.parent, answer.attempt))
    })
}

// Inspect the final body in either order, including members retained from
// different refills. A voluntary third-party transaction cannot stand in
// for the other dedicated leg. Unrelated transactions stay with their
// ordinary selector, even when a response must wait for another block.
pub(super) fn complete(
    txs: &[Transaction],
    checked: &Checked,
    eligible: impl FnOnce(Leg, &Transaction, &Transaction) -> bool,
) -> bool {
    if checked.is_empty() {
        return true;
    }
    let mut legs = txs.iter().filter_map(|tx| checked.get(&tx.id()).map(|leg| (tx, *leg)));
    let Some(mut first) = legs.next() else {
        return true;
    };
    let Some(mut second) = legs.next() else {
        return false;
    };
    if !first.1.reply {
        std::mem::swap(&mut first, &mut second);
    }
    let ((answer, a), (reference, b)) = (first, second);
    legs.next().is_none()
        && a.reply
        && !b.reply
        && a.claim == b.claim
        && a.parent == b.parent
        && a.attempt == b.attempt
        && reply(answer)
        && Moe2AwardReference::from_transactions([reference]).is_ok_and(|r| r.claim == a.claim && r.attempt == a.attempt)
        && txs.iter().filter(|tx| reply(tx)).count() == 1
        && txs.iter().filter(|tx| Moe2AwardReference::is_carrier(tx)).count() == 1
        && eligible(a, answer, reference)
}

pub(super) fn eligible(
    params: &kaspa_consensus_core::config::params::Params,
    state: &PalwChainStateV2,
    daa: u64,
    leg: Leg,
    answer: &Transaction,
    reference: &Transaction,
) -> bool {
    let claim = leg.claim;
    state.last_point().is_some_and(|at| at.block == leg.parent)
        && state.qf1_marker_turn_at(claim, daa)
        && !state.court_marker_held_by_other(claim, daa)
        && Qf1TerminalCarrier::check_signed_filing_capacity(params, state, claim, answer, reference).is_ok()
}

#[cfg(test)]
mod tests;
