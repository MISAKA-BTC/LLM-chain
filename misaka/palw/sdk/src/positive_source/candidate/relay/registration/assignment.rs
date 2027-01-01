//! The A successor is an ordinary, separately funded op14. It is neither
//! the original poster deposit nor one of the two inputs of the op12.
use super::*;
use crate::positive_source::assignment::{VirtualCoins, observed_virtual_coins};
use kaspa_consensus_core::palw_positive_rows_v2::{PositiveRowsV2, assignment::PositiveAssignmentRowsV2};
use kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1;
use kaspa_rpc_core::RpcHeader;
use misaka_palw_positive_contract::rows::AcceptedOrigin;

pub struct AssignmentRegistrationPlan {
    terms: FundingRelayTermsV2,
    // Sized using both fixed slots. Never expose the placeholder carrier.
    priced: CaseRelayRegistration,
}

impl AssignmentRegistrationPlan {
    /// Preserve the entire selected fee entry for the later op14 replay.
    pub fn entry(&self) -> &UtxoEntry {
        self.priced.entry()
    }

    pub fn gross_fee(&self) -> u64 {
        self.priced.gross_fee()
    }

    pub fn change(&self) -> u64 {
        self.priced.tx.outputs.first().map_or(0, |o| o.value)
    }

    pub fn signing_hashes(&self) -> io::Result<(Hash64, Hash64)> {
        Ok((Hash64::from_bytes(self.terms.id().0), signature_template(&self.terms, &self.priced.key)?.signature_hash()))
    }

    /// Attach two existing consents. The outer ALL unlock is separate.
    /// Rebuild from a fresh selected read before signing or submitting.
    pub fn into_registration(
        mut self,
        purpose: [u8; SIGNATURE_BYTES],
        relay: [u8; SIGNATURE_BYTES],
    ) -> io::Result<CaseRelayRegistration> {
        let payload = signed_registration_payload(self.terms, &self.priced.key, purpose, relay)?;
        if payload.len() != self.priced.tx.payload.len() {
            return Err(invalid());
        }
        self.priced.tx.payload = payload;
        self.priced.tx.finalize();
        Ok(self.priced)
    }
}

fn exclusions(
    debit: TransactionOutpoint,
    fee: TransactionOutpoint,
    next: TransactionOutpoint,
    bond: TransactionOutpoint,
) -> [TransactionOutpoint; 5] {
    // Unlike C this is the first return. Also exclude the prospective
    // refund itself, which cannot exist before its successor is registered.
    [debit, fee, next, bond, TransactionOutpoint::new(next.transaction_id, 0)]
}

/// Price the complete third input with the same ordinary carrier as C.
/// A selected registration must be resumed with its original transaction.
pub async fn plan_assignment_registration(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    view: &PalwStateCarriageVerifiedV1,
    selected: &RpcHeader,
    assignment: Hash64,
    publication: &PositionPublication,
    fees: AssignmentRefundFees,
    funding: TransactionOutpoint,
    cap: u64,
) -> io::Result<(AssignmentRefundDraft, AssignmentRegistrationPlan)> {
    if cap == 0 || cap > MAX_SOMPI || funding == fees.point {
        return Err(invalid());
    }
    let (draft, key) = poster::selected_refund(client, params, view, selected, assignment, publication, fees, None).await?;
    let terms = draft.successor;
    if draft.registration.is_some()
        || draft.virtual_daa >= terms.register_before_daa
        || funding.transaction_id == draft.spend.id()
        || funding == draft.quote.debit
    {
        return Err(unavailable());
    }
    view.state.check_assignment_registration_input_v2(funding).map_err(|_| unavailable())?;
    view.state.gc2_court_ordinary_input_v3(funding)?;
    let points = [draft.quote.debit, fees.point, funding];
    let VirtualCoins::Read { virtual_daa, entries } = observed_virtual_coins(client, params, selected, publication, &points).await?
    else {
        return Err(unavailable());
    };
    let [Some(debit), Some(fee), Some(coin)] = entries.as_slice() else { return Err(unavailable()) };
    if virtual_daa != draft.virtual_daa || debit != &draft.debit_entry || fee != &draft.fee_entry {
        return Err(unavailable());
    }
    let payload = placeholder_payload(terms, draft.metadata.usage.frame_bytes)?;
    let priced = Registration {
        params,
        now: virtual_daa,
        excluded: exclusions(
            draft.quote.debit,
            fees.point,
            native_assignment_outpoint_v2(terms.funding_outpoint),
            native_assignment_outpoint_v2(terms.payer_bond),
        ),
        key: &key,
        payload: &payload,
        metadata: draft.metadata.fee,
        cap,
    }
    .quote(funding, coin)
    .ok_or_else(unavailable)?;
    Ok((draft, AssignmentRegistrationPlan { terms, priced }))
}

/// Use the caller's original signed op14 and populated input on resume.
/// The spent fee coin is no longer expected in the live UTXO set.
/// Preserve its original DAA and coinbase flag in the local journal.
/// These two attributes cannot be reconstructed from the ALL signature.
pub struct SavedAssignmentRegistration<'a> {
    pub signed: &'a Transaction,
    pub entry: &'a UtxoEntry,
    pub gross_cap: u64,
}

impl SavedAssignmentRegistration<'_> {
    pub(in crate::positive_source::candidate::relay) fn check(
        &self,
        params: &Params,
        auth: &Authorization,
        custody: &Custody,
        accepted: &Transaction,
        debit: TransactionOutpoint,
        fee: TransactionOutpoint,
    ) -> io::Result<()> {
        let [input] = accepted.inputs.as_slice() else { return Err(invalid()) };
        let terms = auth.terms;
        let next = native_assignment_outpoint_v2(terms.funding_outpoint);
        if self.gross_cap > MAX_SOMPI
            || input.previous_outpoint.transaction_id == next.transaction_id
            || params.max_tx_inputs == 0
            || UNLOCK > params.max_signature_script_len
            || accepted.outputs.len() > params.max_tx_outputs
            || accepted.outputs.iter().any(|out| out.script_public_key.script().len() > params.max_script_public_key_len)
            || MassCalculator::new_with_consensus_params(params).calc_non_contextual_masses(accepted).max().max(accepted.mass())
                > params.max_block_mass.min(PALW_MIRRORED_STANDARD_TX_MASS)
        {
            return Err(invalid());
        }
        // Reconstruct the paid carrier from its literal change and fee
        // partition. The live quote only prices a new registration.
        let fees = case::spent_fee_by(
            params,
            auth.origin.accepted_daa,
            accepted,
            std::slice::from_ref(self.entry),
            auth.quote.fee,
            exclusions(debit, fee, next, native_assignment_outpoint_v2(terms.payer_bond)),
            Some(&auth.payer_key),
        )?;
        execution::check_saved_carrier(self.signed, accepted, fees, self.gross_cap)?;
        let (expected, pending) = Authorization::registration_rows(
            &custody.registration_body(auth),
            auth.payer_key,
            auth.origin,
            auth.policy,
            auth.fees,
            auth.physical,
            fees,
        )
        .map_err(|_| invalid())?;
        if &expected != auth || &pending != custody {
            return Err(invalid());
        }
        Ok(())
    }
}

/// Only an exact selected pending pair with its paid carrier can produce
/// this signing request. This still confers no writer or submission grant.
pub struct AssignmentRefundSpend {
    draft: AssignmentRefundDraft,
    before: Box<PositiveAssignmentRowsV2>,
    spend_fee: u64,
    registration: Transaction,
    registration_coin: UtxoEntry,
    registration_cap: u64,
    storage: u64,
    key: [u8; PUBKEY_BYTES],
}

impl AssignmentRefundSpend {
    /// Release the verified draft for a read-only client. Its registration
    /// input was already consumed. Never select that coin a second time.
    pub fn into_draft(self) -> AssignmentRefundDraft {
        self.draft
    }

    pub fn registration_gross_fee(&self) -> io::Result<u64> {
        history::actual_fee(&self.registration, std::slice::from_ref(&self.registration_coin))
    }

    pub fn draft(&self) -> &AssignmentRefundDraft {
        &self.draft
    }

    pub fn payer_spend_hashes(&self) -> io::Result<[Hash64; 2]> {
        if self.draft.spend.mass() != self.storage {
            return Err(invalid());
        }
        Ok(execution::partial_hashes(&self.draft.spend, &self.draft.debit_entry, &self.draft.fee_entry))
    }

    /// Require the selected first return, each nonempty refund tranche
    /// and the same paid successor. A missing UTXO is never a receipt.
    /// Repeat on a new publication. This does not claim finality.
    pub async fn selected_payment(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        view: &PalwStateCarriageVerifiedV1,
        selected: &RpcHeader,
        publication: &PositionPublication,
        signed: &Transaction,
    ) -> io::Result<AcceptedOrigin> {
        if publication.selected_block() != selected.hash || publication.selected_daa().is_some_and(|daa| daa != selected.daa_score) {
            return Err(unavailable());
        }
        let (payment, registration) = self.payment_at(params, view, selected, publication, signed)?;
        poster::reopen_matching(
            client,
            params,
            publication,
            registration,
            Some(std::slice::from_ref(&self.registration_coin)),
            |tx| tx == &self.registration && tx.mass() == self.registration.mass(),
        )
        .await?;
        let inputs = [self.draft.debit_entry.clone(), self.draft.fee_entry.clone()];
        poster::reopen_matching(client, params, publication, payment, Some(&inputs), |tx| tx == signed && tx.mass() == self.storage)
            .await?;
        if &crate::resident_job::live_publication(client, params, publication.selected_block()).await? != publication {
            return Err(unavailable());
        }
        Ok(payment)
    }

    // Verify the committed post-state. Both returned origins must be
    // matched to their populated carriers on the same publication. A
    // historical read already holds those originals from its first pass.
    fn payment_at(
        &self,
        params: &Params,
        view: &PalwStateCarriageVerifiedV1,
        selected: &RpcHeader,
        publication: &PositionPublication,
        signed: &Transaction,
    ) -> io::Result<(AcceptedOrigin, AcceptedOrigin)> {
        use crate::positive_source::assignment::committed_assignment_clock;
        use kaspa_consensus_core::palw_state_v2::bound_poster_relay_v2;
        let q = &self.draft.quote;
        let id = Hash64::from_bytes(q.assignment.0.0);
        committed_assignment_clock(params, view, selected, id)?;
        let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        if self.draft.successor.contract_network.0 != network.as_bytes() || !publication.matches_params(params) {
            return Err(unavailable());
        }
        self.verify_payer_spend(signed)?;
        let origin = q
            .posted_return(
                &view.state,
                &self.before,
                signed,
                &[self.draft.debit_entry.clone(), self.draft.fee_entry.clone()],
                self.spend_fee,
            )
            .map_err(|_| unavailable())?;
        if origin.accepted_daa > view.parent_daa {
            return Err(unavailable());
        }
        let current = PositiveRowsV2::new(&view.state).assignment(q.assignment).map_err(|_| unavailable())?;
        let (auth, mut custody) =
            bound_poster_relay_v2(&view.state, &current.assignment, &current.funding).map_err(|_| unavailable())?;
        poster::selected_pair(params, &auth, &custody, &self.key, view.parent_daa)?;
        let binding = custody.binding.take().ok_or_else(unavailable)?;
        if binding.origin != origin
            || binding.predecessor != Some(self.before.funding.original_outpoint)
            || auth.terms != self.draft.successor
            || auth.quote != self.draft.metadata
        {
            return Err(unavailable());
        }
        let saved = SavedAssignmentRegistration {
            signed: &self.registration,
            entry: &self.registration_coin,
            gross_cap: self.registration_cap,
        };
        if self.registration.id().as_bytes() != auth.origin.carrier_transaction.0
            || !funding_relay_carrier_matches_v2(&custody.registration_body(&auth), &self.registration.payload)
        {
            return Err(unavailable());
        }
        saved.check(params, &auth, &custody, &self.registration, q.debit, self.draft.spend.inputs[1].previous_outpoint)?;
        Ok((origin, auth.origin))
    }

    pub fn verify_payer_spend(&self, signed: &Transaction) -> io::Result<()> {
        execution::check_partial(&self.draft.spend, signed, &self.key, self.payer_spend_hashes()?, self.storage)
    }
}

/// Reopen the selected parent, both still-live inputs and the literal paid
/// registration. On a reorg or import obtain a new session and repeat.
pub async fn resume_assignment_refund(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    view: &PalwStateCarriageVerifiedV1,
    selected: &RpcHeader,
    assignment: Hash64,
    publication: &PositionPublication,
    fees: AssignmentRefundFees,
    saved: SavedAssignmentRegistration<'_>,
) -> io::Result<AssignmentRefundSpend> {
    let (draft, key) = poster::selected_refund(client, params, view, selected, assignment, publication, fees, Some(&saved)).await?;
    restored_spend(view, draft, key, fees, saved)
}

fn restored_spend(
    view: &PalwStateCarriageVerifiedV1,
    draft: AssignmentRefundDraft,
    key: [u8; PUBKEY_BYTES],
    fees: AssignmentRefundFees,
    saved: SavedAssignmentRegistration<'_>,
) -> io::Result<AssignmentRefundSpend> {
    if draft.registration != Some(saved.signed.id()) {
        return Err(unavailable());
    }
    let before = Box::new(PositiveRowsV2::new(&view.state).assignment(draft.quote.assignment).map_err(|_| unavailable())?);
    Ok(AssignmentRefundSpend {
        before,
        spend_fee: fees.spend_fee,
        registration: saved.signed.clone(),
        registration_coin: saved.entry.clone(),
        registration_cap: saved.gross_cap,
        storage: draft.spend.mass(),
        draft,
        key,
    })
}

mod history;
pub use history::{AssignmentRefundReceipt, selected_assignment_refund_receipt};

#[cfg(test)]
#[path = "../../../../../../../../consensus/core/tests/support/funding_relay.rs"]
mod relay_probe;

#[cfg(test)]
#[test]
fn poster_registration_prices_three_distinct_coins_and_resumes_only_the_literal_paid_carrier() {
    poster_carrier(0);
}

#[cfg(test)]
#[test]
fn poster_registration_replays_signed_extra_tip_only_within_the_saved_cap() {
    poster_carrier(1);
}

#[cfg(test)]
fn poster_carrier(extra: u64) {
    use kaspa_consensus_core::config::params::SIMNET_PARAMS;
    use libcrux_ml_dsa::ml_dsa_87::{generate_key_pair, sign};
    use misaka_palw_positive_contract::{
        assignment::{AssignmentId, funding_relay::RelayTemplateV2},
        identity::{Digest, principal},
    };
    let params = SIMNET_PARAMS;
    let fence = relay_probe::relay_fence(0);
    let keys = generate_key_pair([47; 32]);
    let key: &[u8; PUBKEY_BYTES] = keys.verification_key.as_ref();
    let h = Hash64::from_u64_word;
    let d = |n| Digest(h(n).as_bytes());
    let at = |n, index| NativeOutpoint { transaction: NativeHash64(h(n).as_bytes()), index };
    let original = at(1, 0);
    let next = at(3, 1);
    let terms = FundingRelayTermsV2 {
        version: CONTRACT_VERSION,
        revision: CONTRACT_REVISION,
        contract_network: d(7),
        contract_ruleset: d(8),
        assignment: AssignmentId(d(9)),
        contract_anchor: NativeHash64(h(10).as_bytes()),
        relay_ruleset: d(11),
        relay_policy: fence.policy.id(),
        payer_bond: at(4, 0),
        payer: principal(key),
        refund_payload: Digest(blake2b_512_address_payload(key).as_bytes()),
        funding_purpose: RelayFundingPurposeV2::PosterA,
        target: RelayTargetV2::Continuation {
            original_funding: original,
            predecessor: original,
            parent_spend: next.transaction,
            original_contract: d(6),
        },
        funding_outpoint: next,
        expected_amount: 500_000,
        template: RelayTemplateV2::NativeOp12NoCaseNoReceiptsV1,
        register_before_daa: 120,
        funding_admission_before_daa: 180,
        custody_until_daa: 300,
        metadata_fee_schedule: fence.fees.id(),
        physical_custody_profile: fence.physical.id(),
        max_metadata_fee: 100_000_000,
    };
    let quote = fence.fees.registration_quote(&fence.policy, &fence.physical, &terms, 90).unwrap();
    let payload = placeholder_payload(terms, quote.usage.frame_bytes).unwrap();
    let debit = native_assignment_outpoint_v2(original);
    let fee = TransactionOutpoint::new(h(2), 0);
    let point = TransactionOutpoint::new(h(5), 0);
    let request = Registration {
        params: &params,
        now: 90,
        excluded: exclusions(debit, fee, native_assignment_outpoint_v2(next), native_assignment_outpoint_v2(terms.payer_bond)),
        key,
        payload: &payload,
        metadata: quote.fee,
        cap: terms.max_metadata_fee,
    };
    let coin = UtxoEntry::new(150_000_000, p2pkh_mldsa87_spk(&terms.refund_payload.0), 88, false);
    for p in request.excluded {
        assert!(request.quote(p, &coin).is_none());
    }
    let plan = || AssignmentRegistrationPlan { terms, priced: request.quote(point, &coin).unwrap() };
    let priced = plan();
    let gross = priced.gross_fee();
    assert_eq!(priced.change() + gross, coin.amount);
    assert_eq!(priced.priced.fees.credited_tip() + quote.fee, gross);
    let (p, r) = priced.signing_hashes().unwrap();
    let consent = sign(&keys.signing_key, p.as_byte_slice(), FUNDING_RELAY_REGISTER_CONTEXT_V2, [7; 32]).unwrap();
    let relay = sign(&keys.signing_key, r.as_byte_slice(), MLDSA87_TX_CONTEXT, [8; 32]).unwrap();
    assert!(plan().into_registration(*relay.as_ref(), *consent.as_ref()).is_err());
    let mut carrier = priced.into_registration(*consent.as_ref(), *relay.as_ref()).unwrap();
    let gross = gross + extra;
    if extra != 0 {
        carrier.tx.outputs[0].value -= extra;
        carrier.tx.finalize();
        carrier.storage = MassCalculator::new_with_consensus_params(&params)
            .calc_contextual_masses(&PopulatedTransaction::new(&carrier.tx, vec![coin.clone()]))
            .unwrap()
            .storage_mass;
        carrier.tx.set_mass(carrier.storage);
        carrier.fees = Fees::new(gross, 0, gross, gross).unwrap().plan_registration_charge(quote.fee).unwrap();
        assert_ne!(request.quote(point, &coin).unwrap().gross_fee(), gross);
    }
    let outer = sign(&keys.signing_key, carrier.signing_hash().as_byte_slice(), MLDSA87_TX_CONTEXT, [9; 32]).unwrap();
    let mut sig = outer.as_ref().to_vec();
    sig.push(SIG_HASH_ALL.to_u8());
    let mut signed = carrier.transaction().clone();
    signed.inputs[0].signature_script = ScriptBuilder::new().add_data(&sig).unwrap().add_data(key).unwrap().drain();
    signed.finalize();
    let body = FundingRelayRegistrationBodyV2::decode(&signed.payload[3..], quote.usage.frame_bytes).unwrap();
    let origin = AcceptedOrigin {
        accepting_block: at(20, 0).transaction,
        carrier_block: at(21, 0).transaction,
        carrier_transaction: NativeHash64(signed.id().as_bytes()),
        accepted_tx_ordinal: 1,
        event_ordinal: 0,
        accepted_daa: 91,
        accepted_blue_score: 92,
    };
    let (mut auth, custody) =
        Authorization::registration_rows(&body, *key, origin, fence.policy, fence.fees, fence.physical, carrier.fees).unwrap();
    let saved = SavedAssignmentRegistration { signed: &signed, entry: &coin, gross_cap: gross };
    saved.check(&params, &auth, &custody, &signed, debit, fee).unwrap();
    assert!(saved.check(&params, &auth, &custody, &signed, debit, point).is_err());
    let mut other_payer = auth.clone();
    other_payer.payer_key[0] ^= 1;
    assert!(saved.check(&params, &other_payer, &custody, &signed, debit, fee).is_err());
    let low = SavedAssignmentRegistration { gross_cap: gross - 1, ..saved };
    assert!(low.check(&params, &auth, &custody, &signed, debit, fee).is_err());
    let mut other = coin.clone();
    other.amount += 1;
    assert!(SavedAssignmentRegistration { entry: &other, ..saved }.check(&params, &auth, &custody, &signed, debit, fee).is_err());
    let mut changed = signed.clone();
    changed.inputs[0].signature_script[3] ^= 1;
    assert!(saved.check(&params, &auth, &custody, &changed, debit, fee).is_err());
    auth.metadata_charge.digest.0[0] ^= 1;
    assert!(saved.check(&params, &auth, &custody, &signed, debit, fee).is_err());
}
