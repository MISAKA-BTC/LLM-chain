//! Price a previously checked Court record with an optional full deposit.
//! The fee key may be independent of the first payer. A fee never comes
//! out of the deposit and no later part can create another deposit.
use super::*;
use kaspa_consensus_core::palw_gc2::court_v3::accepted::{Record, source};

pub struct CourtCoin<'a> {
    pub point: TransactionOutpoint,
    pub entry: &'a UtxoEntry,
    pub key: &'a ml_dsa_87::MLDSA87VerificationKey,
}

impl CourtCoin<'_> {
    fn check(&self) -> Result<Hash64, String> {
        let id = blake2b_512_address_payload(self.key.as_slice());
        if self.entry.amount == 0
            || self.entry.script_public_key != kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&id.as_bytes())
        {
            return Err("Court input is empty or differs from its authorized payer".into());
        }
        Ok(id)
    }
}

pub struct PreparedCourtPayment {
    carrier: PreparedFeeCarrier,
    deposit: Option<ml_dsa_87::MLDSA87VerificationKey>,
    quote: CarrierFeeQuote,
}

impl PreparedCourtPayment {
    /// The caller must first re-open the record on the selected parent
    /// and independently check every UTXO and payment authorization.
    pub fn prepare(
        config: &Config,
        payload: Vec<u8>,
        deposit: Option<CourtCoin<'_>>,
        ordinary: CourtCoin<'_>,
        fee: u64,
        cap: u64,
    ) -> Result<Self, String> {
        match (Record::for_pricing(&payload).map_err(|e| e.to_string())?, &deposit) {
            (Record::First(s, ..), Some(coin))
                if coin.check()? == s.payer
                    && source(coin.point).map_err(|e| e.to_string())? == s.source
                    && s.quote.total().map_err(|e| e.to_string())? == coin.entry.amount => {}
            (Record::Next { .. } | Record::Publish(..), None) => {}
            _ => return Err("Court record and authorized dedicated input differ".into()),
        }
        Self::price(config, payload, deposit, ordinary, fee, cap)
    }

    fn price(
        config: &Config,
        payload: Vec<u8>,
        deposit: Option<CourtCoin<'_>>,
        ordinary: CourtCoin<'_>,
        fee: u64,
        cap: u64,
    ) -> Result<Self, String> {
        ordinary.check()?;
        if fee == 0 || fee > cap || fee > ordinary.entry.amount {
            return Err("Court fee is not covered by the ordinary input and its authorization".into());
        }
        let change = ordinary.entry.amount - fee;
        let mut outputs = Vec::new();
        if let Some(d) = &deposit {
            d.check()?;
            if d.point == ordinary.point || d.entry.amount.checked_add(ordinary.entry.amount).is_none() {
                return Err("Court funding repeats an input or overflows".into());
            }
            outputs.push(TransactionOutput::new(d.entry.amount, d.entry.script_public_key.clone()));
        }
        if change != 0 {
            outputs.push(TransactionOutput::new(change, ordinary.entry.script_public_key.clone()));
        }
        if outputs.is_empty() {
            return Err("ordinary Court carrier needs a spendable change output".into());
        }
        let mut inputs = Vec::new();
        let mut entries = Vec::new();
        for coin in deposit.iter().chain(std::iter::once(&ordinary)) {
            let script = carrier_signature_script(&vec![0; kaspa_txscript::MLDSA87_SIG_LEN + 1], coin.key.as_slice())?;
            inputs.push(TransactionInput::new(coin.point, script, MAX_TX_IN_SEQUENCE_NUM, 1));
            entries.push(coin.entry.clone());
        }
        let mut tx = Transaction::new(TX_VERSION, inputs, outputs, 0, SUBNETWORK_ID_PALW_LIFECYCLE.clone(), 0, payload);
        let calculator = MassCalculator::new_with_consensus_params(&config.params);
        let masses = calculator.calc_non_contextual_masses(&tx);
        let floor = relay_fee_for_compute_mass(masses.compute_mass);
        if fee < floor {
            return Err(format!("Court fee below the estimated relay requirement of {floor} sompi"));
        }
        for input in &mut tx.inputs {
            input.signature_script.clear();
        }
        tx.finalize();
        let unsigned = MutableTransaction::with_entries(tx, entries);
        let storage_mass =
            calculator.calc_contextual_masses(&unsigned.as_verifiable()).ok_or("Court storage mass unavailable")?.storage_mass;
        if masses.max().max(storage_mass) > config.params.max_block_mass {
            return Err("Court payment exceeds block mass".into());
        }
        unsigned.tx.set_mass(storage_mass);
        let quote = CarrierFeeQuote {
            fee_sompi: fee,
            change_sompi: change,
            compute_mass: masses.compute_mass,
            transient_mass: masses.transient_mass,
            storage_mass,
        };
        let carrier = PreparedFeeCarrier { unsigned, public_key: ml_dsa_87::MLDSA87VerificationKey::new(*ordinary.key.as_ref()) };
        Ok(Self { carrier, deposit: deposit.map(|d| ml_dsa_87::MLDSA87VerificationKey::new(*d.key.as_ref())), quote })
    }

    pub fn unsigned_transaction(&self) -> &Transaction {
        self.carrier.unsigned_transaction()
    }
    pub fn quote(&self) -> &CarrierFeeQuote {
        &self.quote
    }
    pub fn verify_signed(&self, signed: &Transaction) -> Result<(), String> {
        if !signed.id_is_current() {
            return Err("stale signed Court transaction id".into());
        }
        self.carrier.verify_inputs(signed, |i| self.deposit.as_ref().filter(|_| i == 0).unwrap_or(&self.carrier.public_key))
    }
    /// Call only after durably recording both exact input authorizations.
    pub fn sign(
        &self,
        deposit: Option<&ml_dsa_87::MLDSA87KeyPair>,
        ordinary: &ml_dsa_87::MLDSA87KeyPair,
    ) -> Result<Transaction, String> {
        if deposit.map(|d| d.verification_key.as_slice()) != self.deposit.as_ref().map(|d| d.as_slice())
            || ordinary.verification_key.as_slice() != self.carrier.public_key.as_slice()
        {
            return Err("Court funding signer changed".into());
        }
        let tx = self.carrier.sign_inputs(|i| deposit.filter(|_| i == 0).unwrap_or(ordinary))?;
        self.verify_signed(&tx)?;
        Ok(tx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_fee_coin_funds_a_two_owner_court_head_and_signed_replay() {
        let config = Config::new(kaspa_consensus_core::config::params::palw_t12_shipped_params());
        let a = ml_dsa_87::generate_key_pair([7; 32]);
        let b = ml_dsa_87::generate_key_pair([8; 32]);
        let entry = |k: &ml_dsa_87::MLDSA87KeyPair| {
            UtxoEntry::new(
                9_000_000,
                kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
                    &blake2b_512_address_payload(k.verification_key.as_slice()).as_bytes(),
                ),
                1,
                false,
            )
        };
        let (x, y) = (entry(&a), entry(&b));
        let point = |i| TransactionOutpoint::new(Hash64::from_u64_word(2), i);
        let pay = |index, fee| {
            PreparedCourtPayment::price(
                &config,
                vec![3; 80],
                Some(CourtCoin { point: point(0), entry: &x, key: &a.verification_key }),
                CourtCoin { point: point(index), entry: &y, key: &b.verification_key },
                fee,
                1_000_000,
            )
        };
        assert!(pay(0, 1_000_000).is_err());
        assert!(pay(1, 1_000_001).is_err());
        let prepared = pay(1, 1_000_000).unwrap();
        assert!(prepared.sign(Some(&b), &a).is_err());
        let mut signed = prepared.sign(Some(&a), &b).unwrap();
        assert_eq!(signed.outputs[0].value, x.amount);
        assert_eq!(signed.outputs[0].script_public_key, x.script_public_key);
        assert_eq!(signed.outputs[1].value, 8_000_000);
        assert_eq!(signed.outputs[1].script_public_key, y.script_public_key);
        pay(1, 1_000_000).unwrap().verify_signed(&signed).unwrap();
        signed.inputs.swap(0, 1);
        signed.finalize();
        assert!(prepared.verify_signed(&signed).is_err());
    }
}
