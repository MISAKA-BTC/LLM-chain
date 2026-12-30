//! Join the restored service journal to the original accepted transaction.
//! A locator is not a bearer receipt. The caller authenticates both the
//! acceptance fold and the body against the historical headers first.
use super::*;
use crate::{
    acceptance_data::AcceptanceData,
    hashing::sighash_type::SIG_HASH_ALL,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, push_data2},
    palw_tb1::qf1_terminal_carrier::Qf1FilingSource,
    tx::UtxoEntry,
};

// Compare the canonical encoding without allocating a second witness.
fn same_payload(record: &Record, payload: &[u8]) -> io::Result<bool> {
    struct Compare<'a>(&'a [u8]);
    impl io::Write for Compare<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 = self.0.strip_prefix(bytes).ok_or_else(invalid)?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut out = Compare(payload.strip_prefix(TAG).ok_or_else(invalid)?);
    borsh::to_writer(&mut out, record)?;
    Ok(out.0.is_empty())
}

impl Carrier {
    pub fn position(&self) -> Position {
        self.at
    }

    /// The contributor can be outside the selected chain. Its exact
    /// acceptance group, transaction index and id must still be present.
    pub fn accepted_source(&self, profile: Hash64, accepting: Hash64, groups: &AcceptanceData) -> io::Result<Hash64> {
        let group = groups.get(self.at.group as usize).ok_or_else(invalid)?;
        if self.profile != profile || self.at.block != accepting || self.at.order == 0 || self.source_block != group.block_hash {
            return Err(invalid());
        }
        // The authenticated fold already enforces increasing input indices.
        let entries = &group.accepted_transactions;
        let index = entries.partition_point(|entry| entry.index_within_block < self.at.order);
        if entries.get(index).map(|e| (e.index_within_block, e.transaction_id)) != Some((self.at.order, self.tx))
            || entries.get(index + 1).is_some_and(|e| e.index_within_block == self.at.order)
        {
            return Err(invalid());
        }
        Ok(group.block_hash)
    }

    /// Resolve the separate fee outpoint in a checked contributor. A
    /// First uses input one. Never retire an output carrying its change.
    pub fn retained_ordinary_input(&self, tx: &Transaction) -> io::Result<TransactionOutpoint> {
        let ordinary = self.record.fee_input(tx).ok_or_else(invalid)?;
        if tx.id() != self.tx || !tx.id_is_current() || source(ordinary)? != self.ordinary {
            return Err(invalid());
        }
        Ok(ordinary)
    }

    // Use the same debit equation during live admission and recovery.
    pub(super) fn ordinary_charge(&self, tx: &Transaction, entries: &[UtxoEntry], daa: u64) -> io::Result<u64> {
        self.retained_ordinary_input(tx)?;
        if entries.len() != tx.inputs.len() || entries.iter().any(|e| e.block_daa_score > daa) {
            return Err(invalid());
        }
        let (fee_coin, change) = match (&self.record, self.locked, entries, tx.outputs.as_slice()) {
            (Record::First(start, ..), Some((id, gross)), [held, fee], [deposit, rest @ ..])
                if id == start.source
                    && id == source(tx.inputs[0].previous_outpoint)?
                    && start.payer == self.actor
                    && gross == start.quote.total()?
                    && held.amount == gross
                    && deposit.value == gross
                    && held.script_public_key == deposit.script_public_key =>
            {
                (fee, rest)
            }
            (Record::Publish(..) | Record::Next { .. }, None, [fee], outputs) => (fee, outputs),
            _ => return Err(invalid()),
        };
        let fee = change.iter().try_fold(fee_coin.amount, |n, o| n.checked_sub(o.value)).filter(|&n| n > 0).ok_or_else(invalid)?;
        Ok(fee)
    }

    /// Reopen the populated inputs of an already accepted carrier. In
    /// particular, output zero of First is removed by the native fold.
    /// Its gross must not become part of change or the ordinary fee.
    /// The ordinary input may have its own owner and script. Its spend
    /// remains under the accepting block's original UTXO validation.
    pub fn check_retained_inputs(&self, tx: &Transaction, entries: Vec<UtxoEntry>, daa: u64) -> io::Result<u64> {
        let fee = self.ordinary_charge(tx, &entries, daa)?;
        crate::pq_accounts::auth_limits::rechecks::signatures(1)?;
        let inputs = crate::tx::PopulatedTransaction::new(tx, entries);
        if crate::mldsa87_primitives::authenticated_first_payer_key(&inputs).map(|(actor, _)| actor) != Some(self.actor) {
            return Err(invalid());
        }
        Ok(fee)
    }

    /// Reconcile an already UTXO-validated acceptance. Never use this
    /// projection as authority to accept a new signature or remove a coin.
    pub fn check_retained_transaction(
        &self,
        source_block: Hash64,
        source_daa: u64,
        tx: &Transaction,
        accepting_payee: &ScriptPublicKey,
    ) -> io::Result<()> {
        if p2pkh_mldsa87_payload(accepting_payee) != Some(self.receiver) {
            return Err(invalid());
        }
        self.retained_contributor_input(source_block, source_daa, tx).map(|_| ())
    }

    /// Resolve the ordinary input from the exact accepted contributor.
    /// The stored actor and payload bind the locator, not the spent
    /// coin's amount or the accepting block's payout destination.
    pub fn retained_contributor_input(
        &self,
        source_block: Hash64,
        source_daa: u64,
        tx: &Transaction,
    ) -> io::Result<TransactionOutpoint> {
        if self.source_block != source_block
            || self.source_daa != source_daa
            || !matches(tx)
            || !same_payload(&self.record, &tx.payload)?
        {
            return Err(invalid());
        }
        // Match the owner of the canonical first input. The accepted
        // UTXO fold, not this read, checked the signature and fee value.
        let first = tx.inputs.first().ok_or_else(invalid)?;
        let (signature, tail) = push_data2::<{ MLDSA87_SIGNATURE_LEN + 1 }>(&first.signature_script).ok_or_else(invalid)?;
        let (key, tail) = push_data2::<MLDSA87_PUBKEY_LEN>(tail).ok_or_else(invalid)?;
        if !tail.is_empty()
            || signature[MLDSA87_SIGNATURE_LEN] != SIG_HASH_ALL.to_u8()
            || kaspa_hashes::blake2b_512_address_payload(key) != self.actor
        {
            return Err(invalid());
        }
        let ordinary = self.retained_ordinary_input(tx)?;
        match (&self.record, self.locked) {
            (Record::First(start, ..), Some((id, amount))) => {
                let dedicated = first;
                let output = tx.outputs.first().ok_or_else(invalid)?;
                if id != source(dedicated.previous_outpoint)?
                    || id != start.source
                    || start.payer != self.actor
                    || amount != start.quote.total()?
                    || amount != output.value
                    || p2pkh_mldsa87_payload(&output.script_public_key) != Some(self.actor)
                {
                    return Err(invalid());
                }
            }
            (Record::Publish(..) | Record::Next { .. }, None) => {}
            _ => return Err(invalid()),
        }
        Ok(ordinary)
    }

    /// Reopen the dedicated signature of a First from an authenticated
    /// contributor body. This establishes neither physical removal nor the
    /// amount of the separate fee input. Both still require the UTXO edge.
    pub fn check_signed_first(&self, source_block: Hash64, source_daa: u64, tx: &Transaction) -> io::Result<()> {
        if !matches!(&self.record, Record::First(..)) {
            return Err(invalid());
        }
        self.retained_contributor_input(source_block, source_daa, tx)?;
        // ALL signs both outpoints and every output but reads only the
        // current input's amount and script. Native First requires these
        // to equal output zero. Never populate an invented fee coin.
        struct Dedicated<'a>(&'a Transaction, UtxoEntry);
        impl crate::tx::VerifiableTransaction for Dedicated<'_> {
            fn tx(&self) -> &Transaction {
                self.0
            }
            fn populated_input(&self, index: usize) -> (&crate::tx::TransactionInput, &UtxoEntry) {
                assert_eq!(index, 0, "First signature uses only its dedicated input");
                (&self.0.inputs[0], &self.1)
            }
            fn utxo(&self, index: usize) -> Option<&UtxoEntry> {
                (index == 0).then_some(&self.1)
            }
        }
        let deposit = tx.outputs.first().ok_or_else(invalid)?;
        let witness = Dedicated(tx, UtxoEntry::new(deposit.value, deposit.script_public_key.clone(), 0, false));
        crate::pq_accounts::auth_limits::rechecks::signatures(1)?;
        if crate::mldsa87_primitives::authenticated_first_payer_key(&witness).map(|(actor, _)| actor) != Some(self.actor) {
            return Err(invalid());
        }
        Ok(())
    }
}

impl MaterialCharge {
    pub fn check_signed_debit(&self, tx: &Transaction, id: Hash64) -> io::Result<()> {
        crate::palw_tb1::panel_material::MaterialPayment { transaction: id, input: self.input, payer: self.payer, fee: self.amount }
            .check_gc2_signed_debit(tx)
    }
}

impl crate::palw_tb1::panel_material::MaterialPayment {
    /// Reopen the native debit from its original receipt without
    /// manufacturing a service coordinate or a new charge.
    pub fn check_gc2_signed_debit(&self, tx: &Transaction) -> io::Result<()> {
        let ([input], [change]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else {
            return Err(invalid());
        };
        if !tx.id_is_current() || tx.id() != self.transaction || input.previous_outpoint != self.input || self.fee == 0 {
            return Err(invalid());
        }
        // Reopen the signed amount even after the funding coin has been spent.
        // ML-DSA commits to the script, input amount, outputs and payload. The
        // creation DAA and coinbase flag are outside this signature projection.
        let amount = change.value.checked_add(self.fee).ok_or_else(invalid)?;
        crate::pq_accounts::auth_limits::rechecks::signatures(1)?;
        let source =
            Qf1FilingSource::from_transaction(tx, |_| Some(UtxoEntry::new(amount, change.script_public_key.clone(), 0, false)));
        if source.funding != Some((self.input, self.payer)) {
            return Err(invalid());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData},
        hashing::sighash::{Mldsa87SigHashReusedValuesUnsync, calc_mldsa87_signature_hash},
        mldsa87_primitives::p2pkh_mldsa87_spk,
        tx::{PopulatedTransaction, TransactionInput, TransactionOutput},
    };
    use libcrux_ml_dsa::ml_dsa_87::portable as mldsa;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    // Only the input witness is under test. This is not a Court admission.
    fn transaction(payload: impl FnOnce(Hash64) -> Vec<u8>, amounts: &[u64], value: u64) -> (Transaction, Hash64) {
        let pair = mldsa::generate_key_pair([17; 32]);
        let key: &[u8; MLDSA87_PUBKEY_LEN] = pair.verification_key.as_ref();
        let actor = kaspa_hashes::blake2b_512_address_payload(key);
        let script = p2pkh_mldsa87_spk(&actor.as_bytes());
        let entries: Vec<_> = amounts.iter().map(|&n| UtxoEntry::new(n, script.clone(), 17, false)).collect();
        let inputs =
            (0..amounts.len()).map(|i| TransactionInput::new(TransactionOutpoint::new(h(8), i as u32), vec![], 0, 1)).collect();
        let mut tx = Transaction::new(
            0,
            inputs,
            vec![TransactionOutput::new(value, script)],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            payload(actor),
        );
        for i in 0..amounts.len() {
            let digest = calc_mldsa87_signature_hash(
                &PopulatedTransaction::new(&tx, entries.clone()),
                i,
                SIG_HASH_ALL,
                &Mldsa87SigHashReusedValuesUnsync::new(),
            );
            let sig = mldsa::sign(&pair.signing_key, digest.as_byte_slice(), b"kaspa-pq-v2/tx/mldsa87", [i as u8; 32]).unwrap();
            let out = &mut tx.inputs[i].signature_script;
            out.push(0x4d);
            out.extend_from_slice(&((MLDSA87_SIGNATURE_LEN + 1) as u16).to_le_bytes());
            out.extend_from_slice(sig.as_ref());
            out.push(SIG_HASH_ALL.to_u8());
            out.push(0x4d);
            out.extend_from_slice(&(MLDSA87_PUBKEY_LEN as u16).to_le_bytes());
            out.extend_from_slice(key);
        }
        (tx, actor)
    }

    #[test]
    fn retained_material_debit_binds_signed_gross_change_and_payer() {
        let (tx, payer) = transaction(|_| crate::palw_tb1::panel_material::REPLY_TAG.to_vec(), &[103], 100);
        let fee = MaterialCharge {
            block: h(7),
            daa: 20,
            ms: 27,
            response: true,
            reference: false,
            input: tx.inputs[0].previous_outpoint,
            payer,
            amount: 3,
        };
        fee.check_signed_debit(&tx, tx.id()).unwrap();
        for stale in
            [MaterialCharge { payer: h(18), ..fee }, MaterialCharge { amount: 4, ..fee }, MaterialCharge { amount: u64::MAX, ..fee }]
        {
            assert!(stale.check_signed_debit(&tx, tx.id()).is_err());
        }
        let mut changed = tx.clone();
        changed.outputs[0].value += 1;
        changed.finalize();
        assert!(fee.check_signed_debit(&changed, changed.id()).is_err());
    }

    #[test]
    fn a_continuation_cannot_hide_an_unrecorded_second_fee_source() {
        let (_, part) = upload::test_filing_prefix();
        let record = Record::Next {
            case: part.case,
            generation: part.generation,
            index: part.index,
            origin: part.origin,
            data: part.data.clone(),
        };
        let (single, actor) = transaction(|_| record.payload().unwrap(), &[13], 8);
        let (extra, _) = transaction(|_| record.payload().unwrap(), &[13, 3], 8);
        let payee = p2pkh_mldsa87_spk(&part.fee_recipient.as_bytes());
        let mut carrier = Carrier {
            authenticated_input: None,
            profile: h(3),
            source_daa: 18,
            at: part.accepted,
            source_block: h(22),
            tx: single.id(),
            actor,
            ordinary: source(single.inputs[0].previous_outpoint).unwrap(),
            receiver: part.fee_recipient,
            locked: None,
            record,
        };
        carrier.check_retained_transaction(h(22), 18, &single, &payee).unwrap();
        assert_eq!(carrier.retained_contributor_input(h(22), 18, &single).unwrap(), single.inputs[0].previous_outpoint);
        assert!(carrier.retained_contributor_input(h(11), 18, &single).is_err());
        assert!(carrier.retained_contributor_input(h(22), 17, &single).is_err());
        let input = |n| vec![UtxoEntry::new(n, single.outputs[0].script_public_key.clone(), 17, false)];
        assert_eq!(carrier.check_retained_inputs(&single, input(13), 18).unwrap(), 5);
        for n in [7, 8, 14] {
            assert!(carrier.check_retained_inputs(&single, input(n), 18).is_err());
        }
        carrier.tx = extra.id();
        assert!(carrier.check_retained_transaction(h(22), 18, &extra, &payee).is_err());
    }

    fn first_transaction() -> (Carrier, Transaction, u64) {
        let (book, part) = upload::test_filing_prefix();
        let entry = &book.entries[&part.case];
        let mut start = entry.start.clone();
        let gross = start.quote.total().unwrap();
        start.source = source(TransactionOutpoint::new(h(8), 0)).unwrap();
        let (tx, actor) = transaction(
            |actor| {
                start.payer = actor;
                Record::First(start.clone(), vec![], entry.parts[0].data.clone()).payload().unwrap()
            },
            &[gross, 3],
            gross,
        );
        let carrier = Carrier {
            authenticated_input: None,
            profile: h(3),
            source_daa: 18,
            at: Position { block: h(11), group: 1, order: 7, ms: 77 },
            source_block: h(22),
            tx: tx.id(),
            actor,
            ordinary: source(tx.inputs[1].previous_outpoint).unwrap(),
            receiver: part.fee_recipient,
            locked: Some((start.source, gross)),
            record: Record::First(start, vec![], entry.parts[0].data.clone()),
        };
        (carrier, tx, gross)
    }

    #[test]
    fn retired_first_uses_the_committed_fee_input_of_its_distinct_contributor() {
        let (mut event, mut tx, _) = first_transaction();
        assert_ne!(event.at.block, event.source_block);
        let deposit = tx.inputs[0].previous_outpoint;
        let fee = tx.inputs[1].previous_outpoint;
        assert_eq!(event.retained_ordinary_input(&tx).unwrap(), fee);
        event.ordinary = source(deposit).unwrap();
        assert!(event.retained_ordinary_input(&tx).is_err());
        tx.inputs[1].previous_outpoint = deposit;
        tx.finalize();
        event.tx = tx.id();
        assert!(event.retained_ordinary_input(&tx).is_err());
    }

    #[test]
    fn retained_first_signature_binds_the_dedicated_amount_without_assuming_the_fee_coin() {
        let (mut carrier, tx, gross) = first_transaction();
        carrier.check_signed_first(h(22), 18, &tx).unwrap();
        assert!(carrier.check_signed_first(h(23), 18, &tx).is_err());
        let (other, _) = transaction(|_| tx.payload.clone(), &[gross + 1, 3], gross);
        carrier.tx = other.id();
        assert!(carrier.check_signed_first(h(22), 18, &other).is_err());
        let mut changed = tx;
        changed.inputs[1].previous_outpoint.index = 3;
        changed.finalize();
        carrier.tx = changed.id();
        carrier.ordinary = source(changed.inputs[1].previous_outpoint).unwrap();
        assert!(carrier.check_signed_first(h(22), 18, &changed).is_err());
    }

    #[test]
    fn retained_first_part_uses_exact_acceptance_group_source_ordinal_and_payee() {
        let (r, tx, gross) = first_transaction();
        let actor = r.actor;
        let payee = p2pkh_mldsa87_spk(&r.receiver.as_bytes());
        let mut groups = vec![
            MergesetBlockAcceptanceData { block_hash: h(10), accepted_transactions: vec![] },
            MergesetBlockAcceptanceData {
                block_hash: h(22),
                accepted_transactions: vec![
                    AcceptedTxEntry { transaction_id: h(77), index_within_block: 2 },
                    AcceptedTxEntry { transaction_id: tx.id(), index_within_block: 7 },
                ],
            },
        ];
        assert_eq!(r.accepted_source(h(3), h(11), &groups).unwrap(), h(22));
        assert!(r.accepted_source(h(3), h(22), &groups).is_err());
        assert!(r.accepted_source(h(9), h(11), &groups).is_err());
        let entries = &mut groups[1].accepted_transactions;
        entries.push(entries[1].clone());
        assert!(r.accepted_source(h(3), h(11), &groups).is_err());
        groups[1].accepted_transactions.pop();
        groups[1].accepted_transactions[1].index_within_block = 8;
        assert!(r.accepted_source(h(3), h(11), &groups).is_err());
        r.check_retained_transaction(h(22), 18, &tx, &payee).unwrap();
        let coin = |n, owner: Hash64, daa| UtxoEntry::new(n, p2pkh_mldsa87_spk(&owner.as_bytes()), daa, false);
        let held = coin(gross, actor, 17);
        let fee = coin(3, actor, 18);
        let originals = vec![held.clone(), fee.clone()];
        assert_eq!(r.check_retained_inputs(&tx, originals.clone(), 18).unwrap(), 3);
        assert_eq!(r.ordinary_charge(&tx, &originals, 18).unwrap(), 3);
        assert_ne!(r.ordinary_charge(&tx, &originals, 18).unwrap(), gross + 3);
        for wrong in [
            vec![held.clone()],
            vec![coin(gross + 1, actor, 17), fee.clone()],
            vec![coin(gross, h(22), 17), fee.clone()],
            vec![held.clone(), coin(0, actor, 17)],
            vec![held, coin(3, actor, 19)],
        ] {
            assert!(r.check_retained_inputs(&tx, wrong, 18).is_err());
        }
        // Same outpoints, same output, but the signed original gross differs.
        let (other, _) = transaction(|_| tx.payload.clone(), &[gross + 1, 3], gross);
        assert!(Carrier { tx: other.id(), ..r.clone() }.check_retained_inputs(&other, originals, 18).is_err());
        assert!(r.check_retained_transaction(h(22), 19, &tx, &payee).is_err());
        assert!(r.check_retained_transaction(h(22), 18, &tx, &tx.outputs[0].script_public_key).is_err());
        let mut stale = r.clone();
        stale.locked.as_mut().unwrap().1 -= 1;
        assert!(stale.check_retained_transaction(h(22), 18, &tx, &payee).is_err());
        let mut extra = r.clone();
        if let Record::First(_, _, data) = &mut extra.record {
            data.push(0);
        }
        assert!(extra.check_retained_transaction(h(22), 18, &tx, &payee).is_err());
        assert!(Carrier { ordinary: h(30), ..r }.check_retained_transaction(h(22), 18, &tx, &payee).is_err());
    }
}
