//! Fresh, purpose-bound personal registration. The normal transaction's
//! native spend witness is verified separately by the UTXO processor.
use super::{
    Position,
    election::{Contract, Election, Purpose},
    hash,
    start::{Record, State},
};
use crate::{
    Hash64,
    config::params::Params,
    palw_state_v2::{PalwChainStateV2, palw_operator_id_v2},
    palw_tb1::{
        common_keys::{BODY_LEN, CHANNEL_ROW, CommonDutyKeyBinding, channel_commitment},
        common_role::{
            intent::{self, succession::Roster},
            promotion::{Registration, Status},
        },
        signatures,
    },
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use std::io;

pub const TAG: &[u8; 8] = b"TB1REG01";
pub const BYTES: usize = 8 + BODY_LEN + 2 * 4627 + 4 * CHANNEL_ROW;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid personal ROLE registration")
}

impl Election {
    pub fn binding_id(&self) -> Hash64 {
        hash(b"MISAKA/TB1/succession/personal/v1", &(self.contract, self.purpose, self.roster.freeze, self.result))
    }

    pub fn registration_message(&self, body: &CommonDutyKeyBinding) -> io::Result<Vec<u8>> {
        if body.assignment != self.binding_id() {
            return Err(invalid());
        }
        let mut msg = TAG.to_vec();
        msg.extend_from_slice(&borsh::to_vec(body)?);
        Ok(msg)
    }
}

pub const DOMAINS: [&[u8]; 6] = [
    b"MISAKA/TB1/succession/register/owner/v1",
    b"MISAKA/TB1/succession/register/signer/v1",
    b"MISAKA/TB1/succession/register/operator/v1",
    b"MISAKA/TB1/succession/register/exec/v1",
    b"MISAKA/TB1/succession/register/panel/v1",
    b"MISAKA/TB1/succession/register/role/v1",
];

pub struct Receipt {
    pub row: Registration,
    pub binding: CommonDutyKeyBinding,
    pub fee: u64,
    pub txid: Hash64,
    pub new_root: Hash64,
}

pub struct History<'a> {
    pub accepted: &'a [Registration],
    pub root: Hash64,
    pub stable: Position,
}

impl Record {
    #[allow(clippy::too_many_arguments)]
    pub fn register(
        &self,
        c: &Contract,
        draw: &Election,
        h: History<'_>,
        intents: &Roster,
        params: &Params,
        state: &PalwChainStateV2,
        block: Hash64,
        at: Position,
        tx: &Transaction,
        lookup: impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<Receipt> {
        self.check(c).map_err(|_| invalid())?;
        let parent = state.last_point().ok_or_else(invalid)?;
        if tx.payload.len() != BYTES
            || !tx.payload.starts_with(TAG)
            || !tx.id_is_current()
            || !at.reached(h.stable)
            || at.edge <= h.stable.edge
            || at.blue <= parent.blue_score
            || h.stable.blue > parent.blue_score
            || h.stable.daa > parent.daa_score
            || at.daa < parent.daa_score
            || c.transition.network != super::Transition::network_id(params.net)
            || c.transition.genesis != params.genesis.hash
            || draw.contract != self.contract
            || block == Hash64::default()
            || block == parent.block
        {
            return Err(invalid());
        }
        match (&self.state, draw.purpose) {
            (State::Pending, Purpose::Ordinary) => {}
            (State::Pending, Purpose::Independent)
                if c.calendar.independent_after(h.stable) && c.calendar.recovery_registration.contains(at) => {}
            (State::Preparing(s, p), Purpose::Return)
                if h.stable.reached(s.at) && draw.roster.freeze == p.freeze && c.calendar.recovery_term.contains(at) => {}
            _ => return Err(invalid()),
        }
        let outcome = draw.roster.reopen(self.key, &draw.keys, h.accepted, h.root, Some(h.stable)).map_err(|_| invalid())?;
        let Status::Waiting(index) = outcome.status else { return Err(invalid()) };
        if !draw.roster.windows[index as usize].contains(at) {
            return Err(invalid());
        }
        let (msg, proof) = tx.payload.split_at(8 + BODY_LEN);
        let binding: CommonDutyKeyBinding = borsh::from_slice(&msg[8..])?;
        let slot = usize::from(binding.seat);
        if slot >= 4
            || outcome.registered[slot].is_some()
            || binding.network != c.transition.network
            || binding.assignment != draw.binding_id()
        {
            return Err(invalid());
        }
        let rank = outcome.ranks[slot] as usize;
        let seat = draw.roster.ranked[rank];
        let keys = intent::key_id(&intent::binding_keys(&binding));
        if binding.operator != seat.operator || binding.bond != seat.bond || keys != draw.keys[rank] {
            return Err(invalid());
        }
        let bond = state.bond(&seat.bond).ok_or_else(invalid)?;
        let verify =
            |key: &[u8; 2592], sig: &[u8], i: usize| signatures::verify(&MLDSA87VerificationKey::new(*key), sig, msg, DOMAINS[i]);
        if !verify(bond.pubkey.as_slice().try_into().map_err(|_| invalid())?, &proof[..4627], 0)
            || !verify(&binding.signing_key, &proof[4627..9254], 1)
        {
            return Err(invalid());
        }
        for (i, row) in proof[9254..].chunks_exact(CHANNEL_ROW).enumerate() {
            let (key, sig) = row.split_first_chunk::<2592>().ok_or_else(invalid)?;
            let matches =
                if i == 0 { palw_operator_id_v2(key) == seat.operator } else { channel_commitment(key) == binding.channels[i - 1] };
            if !matches || !verify(key, sig, i + 2) {
                return Err(invalid());
            }
        }
        let fee = intents.registration_fee(draw.purpose == Purpose::Independent, &binding, params, state, at, tx, lookup)?;
        let row = Registration { slot: binding.seat, seat, keys, accepted: at, block };
        let mut accepted = h.accepted.to_vec();
        accepted.push(row);
        let new_root = draw.roster.registration_root(self.key, &draw.keys, &accepted).map_err(|_| invalid())?;
        Ok(Receipt { row, binding, fee, txid: tx.id(), new_root })
    }
}
