//! A service-price instruction is not a payment. Only the ordinary payer-signed
//! UTXO transaction, accepted under a native locked-source permission, earns a
//! debit receipt. The original offer fixes every amount and maximum in advance.
use super::{ReviewRoleV1, invalid};
use crate::{
    Hash64,
    config::params::Params,
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{TransactionOutpoint, VerifiableTransaction},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

pub const TAG: &[u8; 8] = b"MNRFEE02";
pub const PAYLOAD_BYTES: usize = 8 + 2 + 3 * 64 + 1 + 2 + 4;
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalReviewFeeInstructionV1 {
    pub version: u16,
    pub offer: Hash64,
    pub claim: Hash64,
    pub allocation: Hash64,
    pub role: ReviewRoleV1,
    pub position: u16,
    pub sequence: u32,
}
impl MinimalReviewFeeInstructionV1 {
    pub fn validate(&self) -> io::Result<()> {
        if self.version != 2 || [self.offer, self.claim, self.allocation].contains(&Hash64::default()) {
            return Err(invalid("review fee lacks exact native offer, claim and allocated position"));
        }
        Ok(())
    }
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        self.validate()?;
        Ok([TAG.as_slice(), &borsh::to_vec(self)?].concat())
    }
    pub fn decode(payload: &[u8]) -> io::Result<Self> {
        if payload.len() != PAYLOAD_BYTES || !payload.starts_with(TAG) {
            return Err(invalid("invalid review fee carrier extent"));
        }
        let row: Self = borsh::from_slice(&payload[TAG.len()..])?;
        row.validate()?;
        Ok(row)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalReviewFeeQuoteV1 {
    pub parent: Hash64,
    pub instruction: MinimalReviewFeeInstructionV1,
    pub input: TransactionOutpoint,
    pub input_amount: u64,
    pub payer_key: [u8; 2592],
    pub recipient: Hash64,
    pub service_sompi: u64,
    pub transaction_fee_sompi: u64,
    pub change_sompi: u64,
    pub envelope: NativeCarrierEnvelopeV22,
}
impl MinimalReviewFeeQuoteV1 {
    pub fn payload(&self) -> io::Result<Vec<u8>> {
        self.instruction.encode()
    }
    pub fn verify_transaction(&self, params: &Params, carrier: &impl VerifiableTransaction) -> io::Result<()> {
        let tx = carrier.tx();
        let payer = kaspa_hashes::blake2b_512_address_payload(&self.payer_key);
        if !tx.id_is_current()
            || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || tx.inputs.len() != 1
            || tx.outputs.len() != 2
            || tx.inputs[0].previous_outpoint != self.input
            || tx.payload != self.payload()?
            || p2pkh_mldsa87_payload(&tx.outputs[0].script_public_key) != Some(self.recipient)
            || tx.outputs[0].value != self.service_sompi
            || p2pkh_mldsa87_payload(&tx.outputs[1].script_public_key) != Some(payer)
            || tx.outputs[1].value != self.change_sompi
            || self.change_sompi == 0
            || self.service_sompi == 0
            || self.transaction_fee_sompi == 0
        {
            return Err(invalid("review fee changes its signed recipient, fixed price, sequence or payer change"));
        }
        let input = carrier.utxo(0).ok_or_else(|| invalid("review fee lacks actual populated input"))?;
        if input.amount != self.input_amount
            || p2pkh_mldsa87_payload(&input.script_public_key) != Some(payer)
            || self.service_sompi.checked_add(self.change_sompi).and_then(|n| n.checked_add(self.transaction_fee_sompi))
                != Some(input.amount)
        {
            return Err(invalid("review fee does not conserve its exact locked source"));
        }
        NativeCarriageMassParamsV22::from_consensus_params(params)
            .check_transaction(&self.envelope, carrier)
            .map_err(io::Error::other)?;
        Ok(())
    }
}
crate::palw_native_resource_v1::native_struct!(MinimalReviewFeeInstructionV1;version,offer,claim,allocation,role,position,sequence);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalReviewFeeInstructionV1;u16,Hash64,Hash64,Hash64,ReviewRoleV1,u16,u32);
crate::palw_native_resource_v1::native_struct!(MinimalReviewFeeQuoteV1;parent,instruction,input,input_amount,payer_key,recipient,
    service_sompi,transaction_fee_sompi,change_sompi,envelope);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalReviewFeeQuoteV1;Hash64,MinimalReviewFeeInstructionV1,
    TransactionOutpoint,u64,[u8;2592],Hash64,u64,u64,u64,NativeCarrierEnvelopeV22);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::params::TESTNET_PARAMS,
        mldsa87_primitives::{mldsa87_key_id, p2pkh_mldsa87_spk},
        tx::{PopulatedTransaction, Transaction, TransactionInput, TransactionOutput, UtxoEntry},
    };

    #[test]
    fn ordinary_fee_source_and_change_use_the_address_payload_not_the_operator_key_id() {
        let h = Hash64::from_u64_word;
        let payer_key = [7; 2592];
        let payer = kaspa_hashes::blake2b_512_address_payload(&payer_key);
        let identity = mldsa87_key_id(&payer_key);
        assert_ne!(payer, identity);
        let quote = MinimalReviewFeeQuoteV1 {
            parent: h(1),
            instruction: MinimalReviewFeeInstructionV1 {
                version: 2,
                offer: h(2),
                claim: h(3),
                allocation: h(4),
                role: ReviewRoleV1::G14,
                position: 0,
                sequence: 0,
            },
            // Standard PQ UTXOs have plurality 2. These exact funded values
            // keep the two-output storage mass below the unchanged 100,000 cap.
            input: TransactionOutpoint::new(h(5), 0),
            input_amount: 1_000_000_000,
            payer_key,
            recipient: h(6),
            service_sompi: 100_000_000,
            transaction_fee_sompi: 1_000_000,
            change_sompi: 899_000_000,
            envelope: NativeCarrierEnvelopeV22 {
                max_payload_bytes: PAYLOAD_BYTES as u64,
                max_inputs: 1,
                max_outputs: 2,
                max_signature_script_bytes: 8192,
                max_output_script_bytes: 69,
                max_sig_ops: 1,
                max_storage_mass: 100_000,
            },
        };
        // This verifies the normal quote's source/output and Mass predicates.
        // Actual payer signature acceptance remains the ordinary script engine.
        let carrier = |source: Hash64, change: Hash64| {
            let tx = Transaction::new(
                0,
                vec![TransactionInput::new(quote.input, vec![0; 8192], 0, 1)],
                vec![
                    TransactionOutput::new(quote.service_sompi, p2pkh_mldsa87_spk(&quote.recipient.as_bytes())),
                    TransactionOutput::new(quote.change_sompi, p2pkh_mldsa87_spk(&change.as_bytes())),
                ],
                0,
                SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                quote.payload().unwrap(),
            );
            let entry = UtxoEntry::new(quote.input_amount, p2pkh_mldsa87_spk(&source.as_bytes()), 1, false);
            (tx, vec![entry])
        };
        let (tx, entries) = carrier(payer, payer);
        quote.verify_transaction(&TESTNET_PARAMS, &PopulatedTransaction::new(&tx, entries)).unwrap();
        for (source, change) in [(identity, payer), (payer, identity), (identity, identity)] {
            let (tx, entries) = carrier(source, change);
            assert!(quote.verify_transaction(&TESTNET_PARAMS, &PopulatedTransaction::new(&tx, entries)).is_err());
        }
    }
}
