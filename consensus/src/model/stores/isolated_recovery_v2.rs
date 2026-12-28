//! Private replay DB only. One serialized writer holds the selected view
//! through db.write or discards the batch. Never open a public DB with this
//! namespace. Local rows cannot authorize a vote or replace signature replay.
pub(crate) mod adapter;
mod history;
mod host;
mod notice;
mod original;
mod owner;
mod registration;
mod repair;
mod spend;
use crate::processes::transaction_validator::tx_validation_in_utxo_context::isolated_recovery_v2::Spent;
pub(crate) use history::RegisteredHistory;
pub(crate) use host::OriginalView;
use host::Replayed;
pub(crate) use spend::SpendSwitch;

use super::utxo_set::{DbUtxoSetStore, UtxoSetStoreReader};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64,
    pq_accounts::native::recovery_fee::transport_v2::{Effect, State},
    tx::Transaction,
    utxo::{utxo_collection::UtxoCollection, utxo_diff::UtxoDiff},
};
use kaspa_database::prelude::{CachePolicy, DB, StoreResultExt};
use rocksdb::WriteBatch;
use std::{io, sync::Arc};

const TIP: &[u8] = b"isolated/PQ02/tip";
const RECORD: &[u8] = b"isolated/PQ02/accepted/";
const FUNDS: &[u8] = b"isolated/PQ02/funds/";
const MAX_ROW: usize = (128 << 10) + 512;

#[derive(Clone, Copy, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(crate) struct Origin {
    pub parent: Hash64,
    pub accepting: Hash64,
    pub carrier: Hash64,
    pub ordinal: u32,
}

#[derive(BorshSerialize, BorshDeserialize)]
struct Header {
    origin: Origin,
    previous: Option<Hash64>,
}

pub(crate) struct Journal {
    db: Arc<DB>,
    funds: DbUtxoSetStore,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "isolated V2 journal does not match the accepted recovery effect")
}
fn row_key(block: Hash64) -> Vec<u8> {
    [RECORD, block.as_byte_slice()].concat()
}
fn check(origin: Origin, tx: &Transaction, effect: &Effect) -> io::Result<()> {
    if origin.accepting == Hash64::default()
        || origin.accepting == origin.parent
        || !effect.matches_origin(origin.parent, origin.carrier)
        || !tx.id_is_current()
        || !effect.matches_transaction(tx)
        || effect.input().1.amount.checked_sub(effect.change().map_or(0, |(_, entry)| entry.amount)) != Some(effect.fee)
    {
        return Err(invalid());
    }
    Ok(())
}

fn encode(origin: Origin, previous: Option<Hash64>, effect: &Effect) -> io::Result<Vec<u8>> {
    let mut row = borsh::to_vec(&Header { origin, previous })?;
    effect.serialize(&mut row)?;
    if row.len() > MAX_ROW {
        return Err(invalid());
    }
    Ok(row)
}

impl Journal {
    pub fn new(db: Arc<DB>) -> Self {
        // A staging writer with a populated cache could publish a dropped batch.
        let funds = DbUtxoSetStore::new(db.clone(), CachePolicy::Empty, FUNDS.to_vec());
        Self { db, funds }
    }

    pub fn funds(&mut self) -> &mut DbUtxoSetStore {
        &mut self.funds
    }

    fn record(&self, id: Hash64) -> io::Result<(Header, Effect)> {
        let bytes = self.db.get_pinned(row_key(id)).map_err(io::Error::other)?.ok_or_else(invalid)?;
        if bytes.len() > MAX_ROW {
            return Err(invalid());
        }
        let mut input: &[u8] = &bytes;
        let header = Header::deserialize(&mut input)?;
        let effect = Effect::restore(input)?;
        if header.origin.accepting != id
            || header.previous == Some(id)
            || !effect.matches_origin(header.origin.parent, header.origin.carrier)
        {
            return Err(invalid());
        }
        if header.previous.is_none()
            && self.retains_originals()?
            && effect.previous_state() != &State::new(effect.previous_state().nonce())
        {
            return Err(invalid());
        }
        self.check_original(header.origin, &effect)?;
        Ok((header, effect))
    }

    fn tip(&self) -> io::Result<Option<Hash64>> {
        if let Some(bytes) = self.db.get_pinned(TIP).map_err(io::Error::other)? {
            let tip: Hash64 = borsh::from_slice(&bytes)?;
            if tip == Hash64::default() {
                return Err(invalid());
            }
            return Ok(Some(tip));
        }
        // Losing the tip cannot turn a partially retained history into
        // a fresh registration or permit a second initial fee.
        for prefix in [RECORD, owner::OWNER, spend::SPEND, original::ORIGINAL, original::REVERSE] {
            self.exact_keys(prefix, std::iter::empty())?;
        }
        Ok(None)
    }

    pub fn read(&self) -> io::Result<Option<(Hash64, State)>> {
        self.tip()?
            .map(|id| {
                let (_, effect) = self.record(id)?;
                // A transport snapshot alone would drop the outstanding owner request.
                if effect.previous_state().successor().is_some() || self.owner_link(id)?.is_some() {
                    return Err(invalid());
                }
                Ok((id, effect.accepted_state().clone()))
            })
            .transpose()
    }

    pub fn attach(&mut self, origin: Origin, tx: &Transaction, state: &State, effect: &Effect, limit: u64) -> io::Result<WriteBatch> {
        if state.successor().is_some() {
            return Err(invalid());
        }
        let previous = self.read()?;
        if previous.as_ref().is_some_and(|(_, current)| current != state)
            || effect.previous_state() != state
            || previous.is_none() && self.retains_originals()? && state != &State::new(state.nonce())
        {
            return Err(invalid());
        }
        self.append(origin, tx, effect, previous.map(|(id, _)| id), WriteBatch::default(), limit)
    }

    fn append(
        &mut self,
        origin: Origin,
        tx: &Transaction,
        effect: &Effect,
        previous: Option<Hash64>,
        mut batch: WriteBatch,
        limit: u64,
    ) -> io::Result<WriteBatch> {
        check(origin, tx, effect)?;
        if self.db.get_pinned(row_key(origin.accepting)).map_err(io::Error::other)?.is_some()
            || self.owner_link(origin.accepting)?.is_some()
            || self.db.get_pinned(spend::key(origin.accepting)).map_err(io::Error::other)?.is_some()
        {
            return Err(invalid());
        }
        let row = encode(origin, previous, effect)?;
        self.append_original(&mut batch, origin, tx, false)?;
        batch.put(row_key(origin.accepting), row);
        batch.put(TIP, borsh::to_vec(&origin.accepting)?);
        self.stage(batch, effect.previous_state().clone(), effect, false, limit)
    }

    /// Require a fresh replay of the original transaction against its old view.
    pub fn detach(&mut self, origin: Origin, tx: &Transaction, replay: &Effect, limit: u64) -> io::Result<WriteBatch> {
        if replay.previous_state().successor().is_some() || self.owner_link(origin.accepting)?.is_some() {
            return Err(invalid());
        }
        self.pop(origin, tx, replay, WriteBatch::default(), limit)
    }

    fn pop(&mut self, origin: Origin, tx: &Transaction, replay: &Effect, mut batch: WriteBatch, limit: u64) -> io::Result<WriteBatch> {
        check(origin, tx, replay)?;
        if self.tip()? != Some(origin.accepting) {
            return Err(invalid());
        }
        let (header, saved) = self.record(origin.accepting)?;
        if header.origin != origin || borsh::to_vec(&saved)? != borsh::to_vec(replay)? {
            return Err(invalid());
        }
        self.remove_original(&mut batch, origin, tx)?;
        batch.delete(row_key(origin.accepting));
        if let Some(previous) = header.previous {
            if self.record(previous)?.1.accepted_state() != replay.previous_state() {
                return Err(invalid());
            }
            batch.put(TIP, borsh::to_vec(&previous)?);
        } else {
            batch.delete(TIP);
        }
        self.stage(batch, replay.accepted_state().clone(), replay, true, limit)
    }

    fn stage(&mut self, mut batch: WriteBatch, mut state: State, effect: &Effect, undo: bool, limit: u64) -> io::Result<WriteBatch> {
        let mut funds = UtxoCollection::default();
        for (point, _) in std::iter::once(effect.input()).chain(effect.change()) {
            if let Some(entry) = self.funds.get(point).optional().map_err(io::Error::other)? {
                funds.insert(*point, (*entry).clone());
            }
        }
        let before = funds.clone();
        if undo {
            effect.undo(&mut state, &mut funds)?;
        } else {
            effect.apply(&mut state, &mut funds)?;
        }
        self.funds.write_diff_batch(&mut batch, &UtxoDiff::new(funds, before)).map_err(io::Error::other)?;
        if batch.size_in_bytes() as u64 > limit {
            return Err(io::Error::other("isolated V2 write batch exceeds reservation"));
        }
        Ok(batch)
    }
}
