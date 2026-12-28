//! A second, optional pin for a trusted local receipt. The digest keeps
//! the original checkpoint bounded even with all 64 candidate writers.
//! It never crosses the wire. Recheck the detailed rows on both reads.
use super::*;
use crate::market_action::{effect, sources};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const ORDERED_FORMAT: &str = "moe3-action-checkpoint-v2";

#[derive(serde::Deserialize, BorshSerialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Writer {
    transaction: Hash64,
    nonce: String,
    source: Hash64,
    source_index: u32,
    rank: u32,
    priority_cancel: bool,
    applied: bool,
}

impl ActionCheckpoint {
    /// Export the supplementary checkpoint from the same locally verified
    /// receipt as v1. Keep v1 available to peers that lack ordered receipts.
    pub fn export_ordered(params: &Params, signer: Hash64, tx: &Transaction, receipt: &Value) -> io::Result<Option<String>> {
        let effect = receipt.pointer("/movement/effectObservation").unwrap_or(&receipt["orderObservation"]);
        let rows = &effect["nonceUse"]["orderedWriters"];
        if rows.is_null() {
            return Ok(None);
        }
        let Some(raw) = Self::export(params, signer, tx, receipt)? else { return Ok(None) };
        let pin = Self::parse(&raw, params.net, tx.id())?;
        pin.with_ordered_rows(rows).map(Some)
    }

    pub(super) fn with_ordered_rows(mut self, rows: &Value) -> io::Result<String> {
        let (digest, _) = self.review_rows(rows)?;
        self.record.kind = ORDERED_FORMAT.into();
        self.record.ordered_digest = Some(digest);
        let raw = serde_json::to_string(&self.record)?;
        Self::parse(&raw, self.record.network, self.original.transaction)?;
        Ok(raw)
    }

    fn review_rows(&self, rows: &Value) -> io::Result<(Hash64, bool)> {
        let q = self.original;
        let first = Accounts::decode(&self.record.before_account)?.signer_nonce;
        let end = Accounts::decode(&self.record.after_account)?.signer_nonce;
        let raw = rows.as_array().ok_or(InvalidInput)?;
        if !(2..=effect::MAX_TRANSFERS).contains(&raw.len()) || end.checked_sub(first).ok_or(InvalidInput)? >= raw.len() as u64 {
            return Err(InvalidInput.into());
        }
        let mut sources = BTreeMap::new();
        let mut ranks = BTreeMap::new();
        let mut ids = BTreeSet::new();
        let mut slots = BTreeSet::new();
        let mut ordered = Vec::with_capacity(raw.len());
        let mut cursor = first;
        let mut prior = None;
        let mut target = None;
        for value in raw {
            let w: Writer = serde_json::from_value(value.clone()).map_err(|_| InvalidInput)?;
            let n = w.nonce.parse::<u64>().map_err(|_| InvalidInput)?;
            let location = (!w.priority_cancel, w.rank, w.source_index);
            let applied = cursor < end && n == cursor;
            if w.nonce != n.to_string()
                || id(&value["transaction"])? != w.transaction
                || id(&value["source"])? != w.source
                || !ids.insert(w.transaction)
                || !slots.insert((w.source, w.source_index))
                || w.source_index == 0
                || w.rank as usize >= sources::MAX_GROUPS
                || (w.rank == 0) != (w.source == q.parent)
                || [q.accepting, q.child].contains(&w.source)
                || sources.insert(w.source, w.rank).is_some_and(|r| r != w.rank)
                || ranks.insert(w.rank, w.source).is_some_and(|s| s != w.source)
                || prior.is_some_and(|p| p >= location)
                || applied != w.applied
            {
                return Err(InvalidInput.into());
            }
            if w.transaction == q.transaction {
                let (kind, nonce) = terms(self.order.side).ok_or(InvalidInput)?;
                if (w.source, w.source_index, n) != (q.source, q.index, nonce)
                    || (w.priority_cancel && kind != "cancel")
                    || (!applied && !self.record.asset_effect.is_null())
                {
                    return Err(InvalidInput.into());
                }
                target = Some(applied);
            }
            if applied {
                cursor += 1;
            }
            prior = Some(location);
            ordered.push(w);
        }
        if cursor != end {
            return Err(InvalidInput.into());
        }
        for w in ordered.iter().rev() {
            let applied = cursor > first && w.nonce == (cursor - 1).to_string();
            if applied != w.applied {
                return Err(InvalidInput.into());
            }
            if applied {
                cursor -= 1;
            }
        }
        if cursor != first {
            return Err(InvalidInput.into());
        }
        Ok((
            kaspa_hashes::blake2b_512_keyed(b"MISAKA/wallet/ordered-writers/v2", &borsh::to_vec(&ordered)?),
            target.ok_or(InvalidInput)?,
        ))
    }

    pub(super) fn reopen_answer(&self, q: Query, snapshot: Snapshot, answer: &Value) -> RpcResult<Value> {
        let Some(expected) = self.record.ordered_digest else { return self.reopened(q, snapshot, answer) };
        let rows = &answer["orderedWriters"];
        if rows.is_null() {
            return Err(missing());
        }
        let (digest, applied) = self.review_rows(rows).map_err(|_| corrupt())?;
        if digest != expected || (!applied && !answer["assetEffect"].is_null()) {
            return Err(corrupt());
        }
        let mut doc = self.reopened(q, snapshot, &answer["assetEffect"])?;
        doc["kind"] = json!(ORDERED_VIEW);
        doc["orderedWriters"] = rows.clone();
        doc["nonceConsumedByOriginal"] = json!(applied);
        Ok(doc)
    }
}
