//! Verification for the payer's partial op12. The relay template is only
//! for Full. Every ordinary input here commits to the complete transaction.
use super::*;
use kaspa_consensus_core::{
    hashing::{
        sighash::{Mldsa87SigHashReusedValuesUnsync, calc_mldsa87_signature_hash},
        sighash_type::SIG_HASH_ALL,
    },
    tx::PopulatedTransaction,
};

fn exact(expected: &Transaction, accepted: &Transaction) -> io::Result<()> {
    if !expected.id_is_current() || expected != accepted || expected.mass() != accepted.mass() {
        return Err(held());
    }
    Ok(())
}

pub(super) fn check_saved_carrier(expected: &Transaction, accepted: &Transaction, fees: Fees, cap: u64) -> io::Result<()> {
    if fees.gross_fee() > cap {
        return Err(held());
    }
    exact(expected, accepted)
}

impl PaymentCandidate {
    /// True only for a positive vacancy response to this exact lookup.
    pub async fn vacant_registration(&self, client: &(impl RpcApi + ?Sized), report: &Observation, spend: Hash64) -> io::Result<bool> {
        let s = report.status.as_ref().map_err(|_| held())?;
        let next = TransactionOutpoint::new(spend, 1);
        let vacant = {
            // Drop the large row projection before the publication recheck.
            let input = selected_relay_inputs(client, report, Some(next)).await?;
            if input.assignment.id().0.0 != s.assignment.as_bytes()
                || input.case.case.0.0 != s.case.as_bytes()
                || input.case.result.0.0 != report.query.result.as_bytes()
                || input.funding.current_outpoint.map(native_assignment_outpoint_v2) != Some(self.debit)
                || native_assignment_outpoint_v2(input.funding.original_outpoint) != s.original
                || s.current != Some(self.debit)
            {
                return Err(held());
            }
            match (input.vacant, input.pending.as_ref()) {
                (Some(p), None) if p == next => true,
                (None, Some(pair)) if native_assignment_outpoint_v2(pair.0.terms.funding_outpoint) == next => false,
                _ => return Err(held()),
            }
        };
        if selected_source_accounting(client, report.genesis, report.query).await? != *report {
            return Err(held());
        }
        Ok(vacant)
    }
}

impl CaseRelayPlan {
    pub fn payer_key(&self) -> &[u8; PUBKEY_BYTES] {
        &self.key
    }

    /// Check both rows in the exact same publication as the unpaid receipt.
    /// An old reader, unavailable proof or one missing row is never vacancy.
    pub async fn check_unregistered(&self, client: &(impl RpcApi + ?Sized), report: &Observation) -> io::Result<()> {
        let s = report.status.as_ref().map_err(|_| held())?;
        if !matches!(s.charge, Charge::Unpaid { .. })
            || s.current != Some(self.candidate.debit)
            || s.assignment.as_bytes() != self.terms.assignment.0.0
            || self.terms.funding_outpoint != point(&self.spend, 1)
            || s.close.now_daa >= self.terms.register_before_daa
        {
            return Err(held());
        }
        if !self.candidate.vacant_registration(client, report, self.spend.id()).await? {
            return Err(held());
        }
        Ok(())
    }

    /// Match the journaled op14, including its ordinary fee input and
    /// signature, to the selected registration before signing either input.
    pub async fn check_exact_registration(
        &self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        report: &Observation,
        saved: &Transaction,
    ) -> io::Result<()> {
        self.refresh_selected_registration(client, params, report, Some(saved)).await
    }

    pub fn payer_spend_hashes(&self) -> io::Result<[Hash64; 2]> {
        self.payer_fee_coin()?;
        let [debit, fee] = self.spend.inputs.as_slice() else { return Err(held()) };
        if debit.previous_outpoint != self.candidate.debit
            || debit.previous_outpoint == fee.previous_outpoint
            || self.debit_entry.amount != self.candidate.input_amount
            || p2pkh_mldsa87_payload(&self.debit_entry.script_public_key) != Some(kaspa_hashes::blake2b_512_address_payload(&self.key))
        {
            return Err(held());
        }
        Ok(partial_hashes(&self.spend, &self.debit_entry, &self.fee_entry))
    }

    pub fn verify_payer_spend(&self, signed: &Transaction) -> io::Result<()> {
        check_partial(&self.spend, signed, &self.key, self.payer_spend_hashes()?)
    }
}

fn partial_hashes(spend: &Transaction, debit: &UtxoEntry, fee: &UtxoEntry) -> [Hash64; 2] {
    let populated = PopulatedTransaction::new(spend, vec![debit.clone(), fee.clone()]);
    let cache = Mldsa87SigHashReusedValuesUnsync::new();
    [0, 1].map(|i| calc_mldsa87_signature_hash(&populated, i, SIG_HASH_ALL, &cache))
}

fn check_partial(spend: &Transaction, signed: &Transaction, key: &[u8; PUBKEY_BYTES], hashes: [Hash64; 2]) -> io::Result<()> {
    if signed.inputs.len() != 2 || !signed.id_is_current() {
        return Err(held());
    }
    let mut unsigned = signed.clone();
    for (input, digest) in unsigned.inputs.iter_mut().zip(hashes) {
        registration::check_all_unlock(&input.signature_script, key, digest)?;
        input.signature_script.clear();
    }
    exact(spend, &unsigned)
}

/// Reconcile even after the continuation has moved. Require the original
/// selected receipt and signed carrier, never a matching current balance.
pub async fn check_selected_case_payment(
    client: &(impl RpcApi + ?Sized),
    params: &Params,
    report: &Observation,
    saved: &Transaction,
) -> io::Result<()> {
    let s = report.status.as_ref().map_err(|_| held())?;
    let Charge::Paid { settlement, debit, output, .. } = s.charge else { return Err(held()) };
    let first = saved.outputs.first().ok_or_else(held)?;
    if report.genesis != params.genesis.hash
        || saved.inputs.len() != 2
        || saved.inputs[0].previous_outpoint != debit
        || output != TransactionOutpoint::new(saved.id(), 0)
        || first.value != s.accounting()?.unit
        || p2pkh_mldsa87_payload(&first.script_public_key) != Some(s.recipient)
    {
        return Err(held());
    }
    accepted_carrier(client, params, report, s, &Position::source(settlement)?, |_, tx| exact(saved, tx)).await?;
    if selected_source_accounting(client, report.genesis, report.query).await? != *report {
        return Err(held());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_case_debit_and_ordinary_fee_both_require_all_for_the_exact_two_entries() {
        use kaspa_txscript::{MLDSA87_TX_CONTEXT, script_builder::ScriptBuilder};
        use libcrux_ml_dsa::ml_dsa_87;
        let pair = ml_dsa_87::generate_key_pair([43; 32]);
        let key = pair.verification_key.as_ref();
        let owner = p2pkh_mldsa87_spk(&kaspa_hashes::blake2b_512_address_payload(key).as_bytes());
        let debit = UtxoEntry::new(100, owner.clone(), 1, false);
        let fee = UtxoEntry::new(7, owner.clone(), 2, false);
        let inputs =
            [3, 4].map(|i| TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(i), 0), vec![], 0, 1)).to_vec();
        let outputs = vec![TransactionOutput::new(12, p2pkh_mldsa87_spk(&[5; 64])), TransactionOutput::new(88, owner)];
        let tx = Transaction::new(TX_VERSION, inputs, outputs, 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![12]);
        let hashes = partial_hashes(&tx, &debit, &fee);
        let mut signed = tx.clone();
        for (input, digest) in signed.inputs.iter_mut().zip(hashes) {
            let sig = ml_dsa_87::sign(&pair.signing_key, digest.as_byte_slice(), MLDSA87_TX_CONTEXT, [1; 32]).unwrap();
            let mut data = sig.as_ref().to_vec();
            data.push(SIG_HASH_ALL.to_u8());
            input.signature_script = ScriptBuilder::new().add_data(&data).unwrap().add_data(key).unwrap().drain();
        }
        signed.finalize();
        check_partial(&tx, &signed, key, hashes).unwrap();
        assert!(check_partial(&tx, &signed, key, partial_hashes(&tx, &fee, &debit)).is_err());
        for i in 0..2 {
            let mut wrong = signed.clone();
            wrong.inputs[i].signature_script[3 + SIGNATURE_BYTES] = 0x82;
            assert!(check_partial(&tx, &wrong, key, hashes).is_err());
        }
    }

    #[test]
    fn exact_case_resume_checks_the_recorded_gross_including_the_metadata_debit() {
        let input = TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(8), 0), vec![1], 0, 1);
        let tx = Transaction::new(TX_VERSION, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![14]);
        let fees = Fees::new(40, 0, 40, 40).unwrap().plan_registration_charge(35).unwrap();
        assert_eq!(fees.credited_tip(), 5);
        check_saved_carrier(&tx, &tx, fees, 40).unwrap();
        assert!(check_saved_carrier(&tx, &tx, fees, 39).is_err());
        let changed = tx.clone();
        changed.set_mass(1);
        assert!(check_saved_carrier(&tx, &changed, fees, 40).is_err());
    }

    #[test]
    fn selected_case_carrier_requires_saved_unlock_and_mass_even_with_the_same_id() {
        let input = TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(8), 0), vec![1], 0, 1);
        let saved = Transaction::new(TX_VERSION, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![12]);
        exact(&saved, &saved).unwrap();
        let mut changed = saved.clone();
        changed.inputs[0].signature_script[0] = 2;
        changed.finalize();
        assert_eq!(saved.id(), changed.id());
        assert!(exact(&saved, &changed).is_err());
        let changed = saved.clone();
        changed.set_mass(1);
        assert!(exact(&saved, &changed).is_err());
    }
}
