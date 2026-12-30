//! Immutable personal registration evidence. Restore only from a selected
//! ledger prefix whose contract and activation were independently checked.
use super::*;
use crate::{
    constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    mldsa87_primitives::{p2pkh_mldsa87_payload, p2pkh_mldsa87_spk},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{TransactionInput, TransactionOutput},
};
use borsh::{BorshDeserialize, BorshSerialize};

/// Fixed size, without attacker-controlled signature or key lengths. Keep the
/// original owner key even if the bond has since retired. Recover the payer
/// and input from the corresponding admission, never from the live UTXO set.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct StoredRegistration {
    binding: CommonDutyKeyBinding,
    owner: Box<Owner>,
    proof: Box<[u8; PROOF_BYTES]>,
    accepted: Position,
    block: Hash64,
    txid: Hash64,
    fee: u64,
    change: u64,
}

impl StoredRegistration {
    pub const BYTES: usize = BODY_LEN + MLDSA87_PUBKEY_LEN + PROOF_BYTES + 3 * 8 + 2 * 64 + 2 * 8;

    /// Capture immediately after Record::register and native spend validation
    /// at the original parent. The transaction ID binds the exact signed body
    /// and all six signatures. Do not charge or verify those signatures twice
    /// while committing the receipt.
    pub fn capture(receipt: Receipt, tx: &Transaction, state: &PalwChainStateV2) -> io::Result<Self> {
        let ([input], [output]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else { return Err(invalid()) };
        let Receipt { row, binding, fee, txid, .. } = receipt;
        if tx.payload.len() != super::BYTES
            || !tx.payload.starts_with(TAG)
            || tx.version != TX_VERSION
            || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || tx.lock_time != 0
            || tx.gas != 0
            || input.sequence != MAX_TX_IN_SEQUENCE_NUM
            || input.sig_op_count != 1
            || output.value == 0
            || p2pkh_mldsa87_payload(&output.script_public_key).is_none()
            || !tx.id_is_current()
            || tx.id() != txid
            || txid == Hash64::default()
            || fee == 0
            || row.block == Hash64::default()
            || binding.seat >= 4
            || &tx.payload[TAG.len()..TAG.len() + BODY_LEN] != borsh::to_vec(&binding)?.as_slice()
        {
            return Err(invalid());
        }
        let owner = Box::new(*owner_at(state, &binding)?);
        let proof = Box::<[u8]>::from(&tx.payload[TAG.len() + BODY_LEN..]).try_into().map_err(|_| invalid())?;
        let saved = Self { binding, owner, proof, accepted: row.accepted, block: row.block, txid, fee, change: output.value };
        if saved.row() != row {
            return Err(invalid());
        }
        Ok(saved)
    }

    fn row(&self) -> Registration {
        Registration {
            slot: self.binding.seat,
            seat: CommonRoleSeat { operator: self.binding.operator, bond: self.binding.bond },
            keys: intent::key_id(&intent::binding_keys(&self.binding)),
            accepted: self.accepted,
            block: self.block,
        }
    }

    /// Validate the personal binding and the original fee mandate. The ledger
    /// reader must still replay all registrations together to verify vacancies,
    /// seat assignment, complete history, stability and the registration root.
    pub fn reopen(&self, draw: &Election, intents: &Roster) -> io::Result<Registration> {
        let row = self.row();
        let lane = usize::from(draw.purpose == Purpose::Independent);
        let (network, round, mandate) = intents.registration_authority(lane, row.seat)?;
        if row.slot >= 4
            || row.block == Hash64::default()
            || self.txid == Hash64::default()
            || self.change == 0
            || self.change.checked_add(self.fee).is_none_or(|amount| amount <= mandate.registration.cap)
            || self.binding.network != network
            || draw.roster.round != round
            || !draw.roster.ranked.iter().zip(&draw.keys).any(|(seat, key)| *seat == row.seat && *key == row.keys)
        {
            return Err(invalid());
        }
        intents.validate_charge(lane, row.seat, &self.owner, self.fee, row.accepted)?;
        let mut payload = draw.registration_message(&self.binding)?;
        authenticate(&self.binding, &self.owner, &payload, self.proof.as_slice())?;
        payload.extend_from_slice(self.proof.as_slice());
        // Native non-coinbase IDs omit signature scripts and mass. Rebuild the
        // ID only, never submit this reconstruction as a spend or a witness.
        let expected = Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(mandate.registration.input, vec![], MAX_TX_IN_SEQUENCE_NUM, 1)],
            vec![TransactionOutput::new(self.change, p2pkh_mldsa87_spk(mandate.payer.as_byte_slice()))],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            payload,
        );
        if expected.id() != self.txid {
            return Err(invalid());
        }
        Ok(row)
    }

    pub fn binding(&self) -> &CommonDutyKeyBinding {
        &self.binding
    }

    pub fn txid(&self) -> Hash64 {
        self.txid
    }
}

#[cfg(test)]
mod tests;
