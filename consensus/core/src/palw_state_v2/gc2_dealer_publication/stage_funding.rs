//! Funding of an ordinary VSS/Ready/PREP carrier. All source outpoints and
//! the sponsor come from the independently reauthenticated PLAN2/DEAL2 pair.
//! Source discovery never exempts a transaction from native script validation.
use super::{Gc2DealerContext, Gc2PublicationReference};
use crate::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22},
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_state_v2::{PalwChainStateV2, gc2_dealer_lifecycle::plan2_history::VerifiedPlanOrigin, gc2_shared_calendar::verify_fee_lock},
    palw_tb1::vss_public::gc2::{Gc2VssLimits, Gc2VssStage},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{TransactionOutpoint, VerifiableTransaction},
};
use sha3::{Digest, Sha3_512};
use std::io;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn history_error(error: NativeDecodeErrorV1<io::Error>) -> io::Error {
    match error {
        NativeDecodeErrorV1::Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why.to_string()),
        NativeDecodeErrorV1::Decode(why) => why,
    }
}

#[derive(Clone, Debug)]
pub struct Gc2StageFunding {
    parent: Hash64,
    reservation: Hash64,
    budget: Hash64,
    stage: usize,
    action: Hash64,
    payload: Hash64,
    sponsor: Hash64,
    input: TransactionOutpoint,
    maximum_fee: u64,
    envelope: NativeCarrierEnvelopeV22,
}

impl Gc2StageFunding {
    pub fn reservation(&self) -> Hash64 {
        self.reservation
    }
    pub fn budget(&self) -> Hash64 {
        self.budget
    }
    pub fn stage(&self) -> usize {
        self.stage
    }
    pub fn action(&self) -> Hash64 {
        self.action
    }
    pub fn maximum_fee(&self) -> u64 {
        self.maximum_fee
    }
    pub fn sponsor(&self) -> Hash64 {
        self.sponsor
    }

    pub fn max_inputs(&self) -> usize {
        self.envelope.max_inputs as usize
    }
    pub fn input(&self) -> TransactionOutpoint {
        self.input
    }
    /// Each member is a native read for this exact parent, payload and original
    /// reservation. Reprice all actually populated inputs and every output.
    pub fn verify_group(params: &Params, proofs: &[Self], carrier: &impl VerifiableTransaction) -> io::Result<u64> {
        let first = proofs.first().ok_or_else(|| invalid("empty GC2 signed sponsor set"))?;
        let tx = carrier.tx();
        if !tx.id_is_current()
            || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || Hash64::from_bytes(Sha3_512::digest(&tx.payload).into()) != first.payload
            || proofs.len() != tx.inputs.len()
            || proofs.iter().zip(&tx.inputs).any(|(q, i)| {
                q.parent != first.parent
                    || q.reservation != first.reservation
                    || q.budget != first.budget
                    || q.stage != first.stage
                    || q.action != first.action
                    || q.payload != first.payload
                    || q.sponsor != first.sponsor
                    || q.maximum_fee != first.maximum_fee
                    || q.envelope != first.envelope
                    || q.input != i.previous_outpoint
            })
        {
            return Err(invalid("GC2 sponsor set changes its original scope or actual inputs"));
        }
        NativeCarriageMassParamsV22::from_consensus_params(params)
            .check_transaction(&first.envelope, carrier)
            .map_err(io::Error::other)?;
        sponsor_balance(carrier, first.sponsor, first.maximum_fee).map(|(fee, _)| fee)
    }
    /// Exact signed wallet candidate, with its actually populated input. Normal
    /// signing and consensus validation still own the UTXO script and maturity.
    pub fn verify_transaction(&self, params: &Params, carrier: &impl VerifiableTransaction) -> io::Result<u64> {
        let tx = carrier.tx();
        if !tx.id_is_current()
            || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || tx.inputs.len() != 1
            || tx.inputs[0].previous_outpoint != self.input
            || Hash64::from_bytes(Sha3_512::digest(&tx.payload).into()) != self.payload
        {
            return Err(invalid("GC2 sponsor transaction changed its selected stage, payload or fee input"));
        }
        NativeCarriageMassParamsV22::from_consensus_params(params)
            .check_transaction(&self.envelope, carrier)
            .map_err(io::Error::other)?;
        let (fee, _) = sponsor_balance(carrier, self.sponsor, self.maximum_fee)?;
        Ok(fee)
    }
}

/// Compute the actual paid fee and the immutable output coordinates from all
/// resolved native values. A change output has no prescribed position.
pub(super) fn sponsor_balance(
    carrier: &impl VerifiableTransaction,
    sponsor: Hash64,
    maximum_fee: u64,
) -> io::Result<(u64, Vec<(TransactionOutpoint, u64)>)> {
    let tx = carrier.tx();
    let mut total = 0u64;
    for (i, input) in tx.inputs.iter().enumerate() {
        let entry = carrier.utxo(i).ok_or_else(|| invalid("GC2 stage input lacks native backing"))?;
        if tx.inputs[..i].iter().any(|prior| prior.previous_outpoint == input.previous_outpoint)
            || p2pkh_mldsa87_payload(&entry.script_public_key) != Some(sponsor)
        {
            return Err(invalid("GC2 stage repeats an input or spends another sponsor's value"));
        }
        total = total.checked_add(entry.amount).ok_or_else(|| invalid("GC2 stage input total overflows"))?;
    }
    let mut change = Vec::new();
    change
        .try_reserve_exact(tx.outputs.len())
        .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "GC2 change allocation unavailable"))?;
    let mut returned = 0u64;
    for (i, output) in tx.outputs.iter().enumerate() {
        if p2pkh_mldsa87_payload(&output.script_public_key) != Some(sponsor) {
            return Err(invalid("GC2 change does not belong to the original sponsor"));
        }
        returned = returned.checked_add(output.value).ok_or_else(|| invalid("GC2 stage output total overflows"))?;
        let index = u32::try_from(i).map_err(|_| invalid("GC2 change output index overflows"))?;
        change.push((TransactionOutpoint::new(tx.id(), index), output.value));
    }
    let fee = total
        .checked_sub(returned)
        .filter(|fee| *fee > 0 && *fee <= maximum_fee)
        .ok_or_else(|| invalid("GC2 stage actual fee exceeds its signed unit budget or is zero"))?;
    Ok((fee, change))
}

impl Gc2DealerContext {
    /// Check an explicitly selected original budget input before the sponsor
    /// signs. Changed outputs can enter this path only after a native paid
    /// receipt records their provenance.
    pub fn stage_funding(
        &self,
        params: &Params,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        plan: &VerifiedPlanOrigin,
        payload: &[u8],
        input: TransactionOutpoint,
    ) -> io::Result<Option<Gc2StageFunding>> {
        let at = state.last_point().ok_or_else(|| invalid("GC2 funding quote has no selected point"))?;
        self.stage_funding_at(params, native, state, plan, payload, input, at.blue_score, at.daa_score)
    }

    pub fn stage_funding_at(
        &self,
        params: &Params,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        plan: &VerifiedPlanOrigin,
        payload: &[u8],
        input: TransactionOutpoint,
        source_blue: u64,
        source_daa: u64,
    ) -> io::Result<Option<Gc2StageFunding>> {
        let point = state
            .last_point()
            .filter(|point| point.block == self.parent())
            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "GC2 selected stage parent unavailable"))?;
        if !super::super::gc2_dealer_lifecycle::plan2::uses_conditional_funding(plan.authorization().version)
            || self.plan_authorization() != Some(plan.authorization())
            || self.terms().bonds.iter().any(|bond| bond.0 == input)
            || state.gc2_consensus_fault_receipt(self.profile().id())?.is_some()
        {
            return Ok(None);
        }
        let route = state.kernel_route.as_ref().ok_or_else(|| invalid("GC2 fee source lost its selected lock table"))?;
        if !self.original_fee_inputs().contains(&input) {
            let Some(row) = route.aux.get(&(super::super::qf1_terminal_court::TABLE, super::payment::change_key(&input)?)) else {
                return Ok(None);
            };
            let (budget, _): (Hash64, u64) = borsh::from_slice(row)?;
            if budget != self.terms().payment_budget
                || state.gc2_dealer_stage_payment(input.transaction_id)?.is_none_or(|paid| {
                    paid.budget != budget || paid.slot() != self.grant().round.slot || paid.reservation() != self.terms().reservation
                })
            {
                return Err(invalid("GC2 sponsor input is not confirmed change from its original reservation"));
            }
        }
        if super::transfer::pending(state, self.terms().reservation)?.is_some() {
            return Ok(None);
        }
        verify_fee_lock(route, &input, self.terms().payment_budget)?;
        let acceptance = self.profile().manifest().history;
        let limits = Gc2VssLimits {
            max_blocks: acceptance.max_parent_reads as usize,
            max_records: acceptance.max_accepted_transactions as usize,
            acceptance,
        };
        let (stage, action) = if let Some(reference) = Gc2PublicationReference::from_payload(payload)? {
            if reference.slot() != self.grant().round.slot {
                return Ok(None);
            }
            if self.event_calendar()
                && match reference {
                    Gc2PublicationReference::Preparation { .. } => source_blue >= self.grant().round.close_blue_score,
                    Gc2PublicationReference::Close { .. } => {
                        self.grant().round.freeze_position_for_contract(source_daa, source_blue, true).is_err()
                    }
                    _ => false,
                }
            {
                return Ok(None);
            }
            let kind = match reference {
                Gc2PublicationReference::Preparation { .. } => super::Gc2PublicationAction::Preparation,
                Gc2PublicationReference::Close { .. } => super::Gc2PublicationAction::Close,
                Gc2PublicationReference::Certificate { .. } => super::Gc2PublicationAction::Certificate,
            };
            let Some(exact) = super::reference_payload(params, native, state, self.parent(), reference.slot(), kind)? else {
                return Ok(None);
            };
            if exact != payload {
                return Ok(None);
            }
            (reference.stage(), Hash64::from_bytes(Sha3_512::digest(payload).into()))
        } else if payload.starts_with(crate::palw_tb1::publication::gc2::freeze_consent::FREEZE_CONSENT_TAG) {
            let Some(statement) = super::freeze_statement(params, native, state, self.parent(), self.grant().round.slot)? else {
                return Ok(None);
            };
            let consent = statement.verify_certificate(&self.grant().holder_keys, payload)?;
            (4, consent.packet_commitment())
        } else if payload.starts_with(b"TB1REL01") {
            let max = usize::try_from(self.policy().stage[5].envelope.max_payload_bytes)
                .map_err(|_| invalid("invalid GC2 release envelope"))?;
            let checked = super::with_publication(params, native, state, self.parent(), self.grant().round.slot, |gate| {
                if !gate.release_window().contains(&if self.event_calendar() { source_daa } else { point.daa_score }) {
                    return Ok(None);
                }
                gate.verify_sponsor_batch(payload, max)?;
                Ok(Some(Hash64::from_bytes(Sha3_512::digest(payload).into())))
            })?
            .flatten();
            let Some(action) = checked else { return Ok(None) };
            (5, action)
        } else {
            let Some(stage) = self.public_vss_stage(state, point.blue_score, point.daa_score)? else { return Ok(None) };
            let i = match stage {
                Gc2VssStage::Complaint => 0,
                Gc2VssStage::Reveal => 1,
                Gc2VssStage::Consistent => 2,
                Gc2VssStage::Ready => 3,
                Gc2VssStage::Qualified => return Ok(None),
            };
            if payload.len() as u64 > self.policy().stage[i].envelope.max_payload_bytes {
                return Ok(None);
            }
            let mut history = self.read_vss(native, state, self.parent(), stage, limits).map_err(history_error)?;
            let Some(action) =
                history.authenticate_public_carrier(point.daa_score, point.blue_score, payload).map_err(history_error)?
            else {
                return Ok(None);
            };
            (i, action)
        };
        let cursor = super::payment::BudgetCursor::read(state, route, self.terms().reservation)?;
        if super::super::gc2_dealer_lifecycle::plan2::uses_selected_funding(plan.authorization().version) {
            if !super::super::gc2_dealer_lifecycle::selected_slots::permits_next(route, self.terms().reservation, stage)? {
                return Ok(None);
            }
        } else if let Some(units) = super::super::gc2_dealer_lifecycle::shared_units::read(route, self.terms().reservation)? {
            let previous = cursor.last.filter(|_| usize::from(cursor.last_stage) == stage).map(|_| cursor.last_daa);
            if !units.permits_next(stage, cursor.units[stage], source_daa, previous) {
                return Ok(None);
            }
        }
        if self.event_calendar()
            && (state.gc2_event_stage_state(self.terms().reservation)?.is_none_or(|cut| cut.next_stage != Some(stage as u8))
                || !state.gc2_conditional_service_at(self.terms().reservation, source_blue, source_daa, stage as u8)?)
        {
            return Ok(None);
        }
        let window = self.terms().stages[stage];
        if !(window.earliest_daa..=window.deadline_daa).contains(&if self.event_calendar() { source_daa } else { point.daa_score })
            || self.policy().stage[stage].envelope.max_payload_bytes < payload.len() as u64
            || cursor.units[stage] >= self.policy().stage[stage].units
            || cursor.last.is_some()
                && (usize::from(cursor.last_stage) > stage
                    || !self.event_calendar()
                        && usize::from(cursor.last_stage) < stage
                        && cursor
                            .last_daa
                            .checked_add(self.policy().stage[stage].after_previous_daa)
                            .is_none_or(|at| point.daa_score < at))
        {
            return Ok(None);
        }
        Ok(Some(Gc2StageFunding {
            parent: self.parent(),
            reservation: self.terms().reservation,
            budget: self.terms().payment_budget,
            stage,
            action,
            payload: Hash64::from_bytes(Sha3_512::digest(payload).into()),
            sponsor: plan.sponsor(),
            input,
            maximum_fee: self.policy().fees_per_service_unit,
            envelope: self.policy().stage[stage].envelope.clone(),
        }))
    }
}

/// Node-local relay eligibility. Re-open the signed full contract, every rooted
/// sponsor input, the current phase and the ordinary populated native values.
/// This function returns only policy eligibility. No fold consumes it.
pub fn relay_funded_stage(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    candidate_blue: u64,
    candidate_daa: u64,
    carrier: &impl VerifiableTransaction,
) -> io::Result<bool> {
    let tx = carrier.tx();
    if !params.isolated_gc2_profile_at(candidate_daa).is_some_and(|p| p.manifest().version == 2)
        || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
        || !tx.id_is_current()
        || !super::may_contain_gc2_stage(&tx.payload)
    {
        return Ok(false);
    }
    let Some(first) = tx.inputs.first() else { return Ok(false) };
    let Some((context, _)) = super::owner::context_for(params, state, parent, tx)? else { return Ok(false) };
    let origin = super::authentication::original(params, native, state, &context)?;
    let Some(quote) = context.stage_funding_at(
        params,
        native,
        state,
        &origin,
        &tx.payload,
        first.previous_outpoint,
        candidate_blue,
        candidate_daa,
    )?
    else {
        return Ok(false);
    };
    let window = context.terms().stages[quote.stage()];
    if !(window.earliest_daa..=window.deadline_daa).contains(&candidate_daa) {
        return Ok(false);
    }
    NativeCarriageMassParamsV22::from_consensus_params(params)
        .check_transaction(&quote.envelope, carrier)
        .map_err(io::Error::other)?;
    for (index, input) in tx.inputs.iter().enumerate() {
        let Some(entry) = carrier.utxo(index) else { return Ok(false) };
        if !super::transfer::original_or_change(state, &context, input.previous_outpoint, entry.amount)?
            || entry.is_coinbase
                && entry.block_daa_score.checked_add(params.coinbase_maturity()).is_none_or(|score| score > candidate_daa)
        {
            return Ok(false);
        }
    }
    sponsor_balance(carrier, origin.sponsor(), quote.maximum_fee())?;
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        mldsa87_primitives::p2pkh_mldsa87_spk,
        tx::{PopulatedTransaction, Transaction, TransactionInput, TransactionOutput, UtxoEntry},
    };
    #[test]
    fn gc2_sponsor_fee_uses_all_native_inputs_and_returns_every_change_index() {
        let owner = Hash64::from_bytes([5; 64]);
        let script = p2pkh_mldsa87_spk(&owner.as_bytes());
        let source = Hash64::from_u64_word(3);
        let input = |i| TransactionInput::new(TransactionOutpoint::new(source, i), vec![], 0, 1);
        let tx = Transaction::new(
            0,
            vec![input(2), input(9)],
            vec![TransactionOutput::new(22, script.clone()), TransactionOutput::new(72, script.clone())],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
            0,
            vec![1],
        );
        let entries = vec![UtxoEntry::new(40, script.clone(), 1, false), UtxoEntry::new(60, script.clone(), 1, false)];
        let carrier = PopulatedTransaction::new(&tx, entries.clone());
        let (fee, change) = sponsor_balance(&carrier, owner, 10).unwrap();
        assert_eq!(fee, 6);
        assert_eq!(change, [(TransactionOutpoint::new(tx.id(), 0), 22), (TransactionOutpoint::new(tx.id(), 1), 72)]);
        assert!(sponsor_balance(&carrier, owner, 5).is_err());
        let check = |tx: &Transaction| sponsor_balance(&PopulatedTransaction::new(tx, entries.clone()), owner, 10);
        let mut other = tx.clone();
        other.outputs[1].script_public_key = p2pkh_mldsa87_spk(&[4; 64]);
        other.finalize();
        assert!(check(&other).is_err());
        let mut duplicate = tx.clone();
        duplicate.inputs[1] = input(2);
        duplicate.finalize();
        assert!(check(&duplicate).is_err());
        for amount in [78, 79, u64::MAX] {
            let mut changed = tx.clone();
            changed.outputs[1].value = amount;
            changed.finalize();
            assert!(check(&changed).is_err());
        }
    }
}
