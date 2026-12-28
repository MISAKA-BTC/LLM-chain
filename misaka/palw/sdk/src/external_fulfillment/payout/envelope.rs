use super::*;
use kaspa_consensus_core::{
    constants::{MAX_SOMPI, MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    hashing::{
        sighash::{Mldsa87SigHashReusedValuesUnsync, calc_mldsa87_signature_hash},
        sighash_type::SIG_HASH_ALL,
    },
    market_external_v2::Payout,
    mass::MassCalculator,
    palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{PopulatedTransaction, TransactionInput, TransactionOutput},
};
use kaspa_pq_validator_core::relay_fee_for_compute_mass;
use kaspa_txscript::{MLDSA87_PK_LEN, MLDSA87_SIG_LEN, MLDSA87_TX_CONTEXT, script_builder::ScriptBuilder};

fn script(sig: &[u8], pk: &[u8]) -> io::Result<Vec<u8>> {
    Ok(ScriptBuilder::new().add_data(sig).map_err(|_| InvalidData)?.add_data(pk).map_err(|_| InvalidData)?.drain())
}

#[derive(Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(super) struct Envelope {
    pub tx: Transaction,
    pub entries: [UtxoEntry; 2],
    pub prefix: Prefix,
    pub fee: u64,
}

impl Envelope {
    pub fn prepare(
        params: &Params,
        policy: &PayoutPolicy,
        plan: &Plan,
        prefix: Prefix,
        row: Option<LockRow>,
        entries: [UtxoEntry; 2],
    ) -> io::Result<Self> {
        let req = plan.request;
        let [source, lock_fee, pay_fee] = plan.funding.map(|f| f.point);
        let (points, recipient, cap, payload) = match row {
            None => ([source, lock_fee], policy.escrow_script(), policy.max_lock_fee, req.payload()?),
            Some(r) => (
                [Point::new(r.intent_tx, 0), pay_fee],
                p2pkh_mldsa87_spk(&policy.destination.as_bytes()),
                policy.max_payout_fee,
                Payout { policy: policy.id(), request: req.id()?, source: req.source, prefix }.payload()?,
            ),
        };
        let amount = entries[0].amount;
        let room = entries[1].amount;
        if amount.checked_add(room).is_none_or(|s| s > MAX_SOMPI) || u128::from(amount) != req.amount {
            return Err(InvalidInput.into());
        }
        let shape = script(&vec![0; MLDSA87_SIG_LEN + 1], &vec![0; MLDSA87_PK_LEN])?;
        let build = |change: u64| {
            let inputs = points.map(|p| TransactionInput::new(p, shape.clone(), MAX_TX_IN_SEQUENCE_NUM, 1)).to_vec();
            let mut outputs = vec![TransactionOutput::new(amount, recipient.clone())];
            if change > 0 {
                outputs.push(TransactionOutput::new(change, entries[1].script_public_key.clone()))
            }
            Transaction::new(TX_VERSION, inputs, outputs, 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload.clone())
        };
        let calc = MassCalculator::new_with_consensus_params(params);
        let fee = relay_fee_for_compute_mass(calc.calc_non_contextual_masses(&build(1)).compute_mass).min(room);
        let mut tx = build(room - fee);
        let mass = calc.calc_non_contextual_masses(&tx);
        let storage = calc.calc_contextual_masses(&PopulatedTransaction::new(&tx, entries.to_vec())).ok_or(InvalidInput)?.storage_mass;
        if fee == 0
            || fee > cap
            || fee < relay_fee_for_compute_mass(mass.compute_mass)
            || params.max_tx_inputs < 2
            || tx.outputs.len() > params.max_tx_outputs
            || shape.len() > params.max_signature_script_len
            || tx.outputs.iter().any(|o| o.script_public_key.script().len() > params.max_script_public_key_len)
            || mass.max().max(storage) > params.max_block_mass.min(PALW_MIRRORED_STANDARD_TX_MASS)
        {
            return Err(io::Error::new(InvalidInput, "insufficient independent fee, policy cap or transaction capacity"));
        }
        tx.set_mass(storage);
        for i in &mut tx.inputs {
            i.signature_script.clear()
        }
        tx.finalize();
        let populated = PopulatedTransaction::new(&tx, entries.to_vec());
        if let Some(r) = row {
            policy.inspect_payout(&populated, &r)?;
        } else if policy.inspect(&populated)? != req {
            return Err(InvalidData.into());
        }
        Ok(Self { tx, entries, prefix, fee })
    }
    // Intent-only records have no signature to validate. Recheck their
    // original inputs, fee and outputs with the same policy as prepare().
    // This does not make them eligible for a second signature.
    pub(super) fn check_original(&self, policy: &PayoutPolicy, plan: &Plan, row: Option<LockRow>) -> io::Result<()> {
        let tx = &self.tx;
        let change = tx.outputs.get(1).map_or(0, |out| out.value);
        if !tx.id_is_current() || tx.inputs.len() != 2
            || tx.inputs.iter().any(|input| !input.signature_script.is_empty())
            || [self.prefix.block, self.prefix.root].contains(&Hash64::default())
            || self.fee == 0 || self.entries[1].amount.checked_sub(change) != Some(self.fee)
        {
            return Err(InvalidData.into());
        }
        let populated = PopulatedTransaction::new(tx, self.entries.to_vec());
        if let Some(row) = row {
            if row.request != plan.request || policy.inspect_payout(&populated, &row)?.prefix != self.prefix {
                return Err(InvalidData.into());
            }
        } else if policy.inspect(&populated)? != plan.request {
            return Err(InvalidData.into());
        }
        Ok(())
    }

    pub fn sign(&self, key: &ValidatorKey) -> io::Result<Transaction> {
        let mut tx = self.tx.clone();
        let digest_cache = Mldsa87SigHashReusedValuesUnsync::new();
        let populated = PopulatedTransaction::new(&self.tx, self.entries.to_vec());
        for (i, input) in tx.inputs.iter_mut().enumerate() {
            let digest = calc_mldsa87_signature_hash(&populated, i, SIG_HASH_ALL, &digest_cache);
            let mut sig = key.sign_with_context(digest.as_byte_slice(), MLDSA87_TX_CONTEXT).to_vec();
            sig.push(SIG_HASH_ALL.to_u8());
            input.signature_script = script(&sig, key.public_key())?;
        }
        tx.finalize();
        Ok(tx)
    }
    pub fn verify(&self, tx: &Transaction, policy: &PayoutPolicy, row: Option<LockRow>) -> io::Result<()> {
        let mut unsigned = tx.clone();
        for input in &mut unsigned.inputs {
            input.signature_script.clear()
        }
        unsigned.finalize();
        if !tx.id_is_current() || borsh::to_vec(&unsigned)? != borsh::to_vec(&self.tx)? {
            return Err(InvalidData.into());
        }
        let pop = PopulatedTransaction::new(tx, self.entries.to_vec());
        if let Some(r) = row {
            policy.open_payout(&pop, &r)?;
        } else {
            policy.open(&pop)?;
        }
        Ok(())
    }
}
