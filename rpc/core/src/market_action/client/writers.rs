//! A second, optional pin for a trusted local receipt. The digest keeps
//! the original checkpoint bounded even with all 64 candidate writers.
//! It never crosses the wire. Recheck the detailed rows on both reads.
use super::*;
use crate::market_action::{
    effect::{
        self,
        order_trace::{Trace, consumed, excluding},
    },
    sources,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const WINDOW_WRITERS_FORMAT: &str = "moe3-action-checkpoint-v6";

pub(super) fn has_windows(rows: &Value) -> bool {
    rows.as_array().is_some_and(|rows| rows.iter().any(|r| r.get("windowRecord").is_some()))
}

pub(super) const REFUND_WRITERS_FORMAT: &str = "moe3-action-checkpoint-v5";

pub(super) fn has_exclusions(rows: &Value) -> bool {
    rows.as_array().is_some_and(|rows| rows.iter().any(|r| r.get("refundRecord").is_some()))
}

pub(super) const TARGET_FORMAT: &str = "moe3-action-checkpoint-v4";
pub(super) fn partial(rows: &Value) -> bool {
    rows.as_array().is_some_and(|rows| rows.iter().any(|r| r.get("applied") == Some(&Value::Null)))
}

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
        self.record.kind = if has_windows(rows) {
            WINDOW_WRITERS_FORMAT
        } else if has_exclusions(rows) {
            REFUND_WRITERS_FORMAT
        } else if partial(rows) {
            TARGET_FORMAT
        } else {
            ORDERED_FORMAT
        }.into();
        let (digest, applied) = self.review_rows_at(self.original.child, rows)?;
        if applied && self.record.funded_refund.is_some() {
            return Err(InvalidInput.into());
        }
        self.record.ordered_digest = Some(digest);
        let raw = serde_json::to_string(&self.record)?;
        Self::parse(&raw, self.record.network, self.original.transaction)?;
        Ok(raw)
    }

    // A rotated committing child is still a descendant of the acceptance.
    // Neither it nor the original child can also be an accepted source.
    pub(super) fn review_rows_at(&self, child: Hash64, rows: &Value) -> io::Result<(Hash64, bool)> {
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
        let mut required = BTreeMap::new();
        let mut markers = BTreeMap::new();
        let mut serials = Vec::with_capacity(raw.len());
        let mut refunds = BTreeMap::new();
        let mut windows = BTreeMap::new();
        let timed = self.record.kind == WINDOW_WRITERS_FORMAT;
        let enhanced = timed || self.record.kind == REFUND_WRITERS_FORMAT;
        let mut prior = None;
        let mut target = None;
        let mut unknown = BTreeSet::new();
        for value in raw {
            let mut body = value.clone();
            let object = body.as_object_mut().ok_or(InvalidInput)?;
            let marker = object.remove("orderRecord");
            let refund_marker = object.remove("refundRecord");
            let window = object.remove("windowRecord");
            // Preserve the exact v2 serialization of fully resolved writers.
            // v4 binds the unknown IDs separately under a distinct domain.
            let undecided = body.get("applied") == Some(&Value::Null);
            if undecided {
                if (!enhanced && self.record.kind != TARGET_FORMAT) || marker.is_some() || refund_marker.is_some() || window.is_some() {
                    return Err(InvalidInput.into());
                }
                body["applied"] = json!(false);
            }
            let w: Writer = serde_json::from_value(body).map_err(|_| InvalidInput)?;
            if undecided {
                if w.transaction == q.transaction {
                    return Err(InvalidInput.into());
                }
                unknown.insert(w.transaction);
            }
            let n = w.nonce.parse::<u64>().map_err(|_| InvalidInput)?;
            let location = (!w.priority_cancel, w.rank, w.source_index);
            serials.push((w.transaction, n));
            if let Some(record) = window {
                let kind = record["kind"].as_str().ok_or(InvalidInput)?;
                let deadline = record["deadline"].as_str().and_then(|v| v.parse::<u64>().ok()).ok_or(InvalidInput)?;
                let reason = skipped_window(kind, self.daa, deadline).ok_or(InvalidInput)?;
                if !timed || marker.is_some() || refund_marker.is_some() || w.applied
                    || w.priority_cancel && kind != "cancel"
                    || record != json!({"kind":kind,"deadline":deadline.to_string(),"reason":reason})
                    || (w.transaction == q.transaction && (terms(self.order.side) != Some((kind, n))
                        || self.order.deadline != deadline))
                {
                    return Err(InvalidInput.into());
                }
                windows.insert(w.transaction, (kind.to_owned(), deadline, reason.to_owned()));
            }
            if let Some(record) = refund_marker {
                let number = |name: &str| record[name].as_str().and_then(|s| s.parse::<u64>().ok()).ok_or(InvalidInput);
                let lots = number("lots")?;
                let tick = u32::try_from(number("tick")?).map_err(|_| InvalidInput)?;
                let amount = number("sompi")?;
                let stage = record["stage"].as_str().ok_or(InvalidInput)?;
                if !enhanced || marker.is_some() || w.applied || w.priority_cancel
                    || !matches!(stage, "deferred" | "coinbaseQueue")
                    || amount == 0 || lots.checked_mul(100).and_then(|v| v.checked_mul(u64::from(tick))) != Some(amount)
                    || record != json!({"lots":lots.to_string(),"tick":tick.to_string(),"sompi":amount.to_string(),"stage":stage})
                {
                    return Err(InvalidInput.into());
                }
                if w.transaction == q.transaction {
                    // parse() separately validates the full receipt against
                    // this signed bid, its recipient, payout key and root.
                    let due = self.record.funded_refund.as_ref().ok_or(InvalidInput)?;
                    if ["stage", "lots", "tick", "sompi"].iter().any(|&k| due[k] != record[k]) {
                        return Err(InvalidInput.into());
                    }
                }
                refunds.insert(w.transaction, (stage.to_owned(), lots, tick, amount));
            }
            if let Some(record) = marker {
                let kind = record["kind"].as_str().ok_or(InvalidInput)?;
                let key = id(&record["orderId"])?;
                if record.as_object().ok_or(InvalidInput)?.len() != 2
                    || !w.applied
                    || !(first..end).contains(&n)
                    || !matches!(kind, "limit" | "replace" | "cancel")
                    || (kind == "limit") != (key == w.transaction)
                    || (w.priority_cancel && kind != "cancel")
                    || required.insert(n, w.transaction).is_some()
                {
                    return Err(InvalidInput.into());
                }
                if w.transaction == q.transaction {
                    let expected = match self.order.side {
                        Side::Limit { .. } => ("limit", q.transaction),
                        Side::Cancel { target, .. } => ("cancel", target),
                        Side::Replace { target, .. } => ("replace", target),
                        _ => return Err(InvalidInput.into()),
                    };
                    if (kind, key) != expected {
                        return Err(InvalidInput.into());
                    }
                }
                markers.insert(w.transaction, (kind.to_owned(), key));
            }
            if w.nonce != n.to_string()
                || id(&value["transaction"])? != w.transaction
                || id(&value["source"])? != w.source
                || !ids.insert(w.transaction)
                || !slots.insert((w.source, w.source_index))
                || w.source_index == 0
                || w.rank as usize >= sources::MAX_GROUPS
                || (w.rank == 0) != (w.source == q.parent)
                || [q.accepting, q.child, child].contains(&w.source)
                || sources.insert(w.source, w.rank).is_some_and(|r| r != w.rank)
                || ranks.insert(w.rank, w.source).is_some_and(|s| s != w.source)
                || prior.is_some_and(|p| p >= location)
            {
                return Err(InvalidInput.into());
            }
            if w.transaction == q.transaction {
                let (kind, nonce) = terms(self.order.side).ok_or(InvalidInput)?;
                if (w.source, w.source_index, n) != (q.source, q.index, nonce)
                    || (w.priority_cancel && kind != "cancel")
                    || (timed && w.applied && skipped_window(kind, self.daa, self.order.deadline).is_some())
                    || (!w.applied && !self.record.asset_effect.is_null())
                {
                    return Err(InvalidInput.into());
                }
                target = Some(w.applied);
            }
            prior = Some(location);
            ordered.push(w);
        }
        // A repeated closing nonce is allowed. The exact signed closer
        // must be active in the ordered proof and, when indexed separately,
        // its cancellation must refer to this placement.
        if let Some(close) = self.record.asset_effect.get("auctionClose") {
            let closing = id(&close["transaction"])?;
            let writer = ordered.iter().find(|w| w.transaction == closing).ok_or(InvalidInput)?;
            if !writer.applied || writer.priority_cancel || close["nonce"].as_str() != Some(writer.nonce.as_str())
                || markers.get(&closing).is_some_and(|(kind, key)| {
                    !matches!(kind.as_str(), "cancel" | "replace") || *key != q.transaction
                })
            {
                return Err(InvalidInput.into());
            }
        }
        if timed && windows.is_empty() {
            return Err(InvalidInput.into());
        }
        let trace = if enhanced {
            excluding(&serials, first, end, &required, &refunds.keys().chain(windows.keys()).copied().collect())
        } else {
            consumed(&serials, first, end, &required)
        }.ok_or(InvalidInput)?;
        if enhanced && unknown.is_empty() {
            let Trace::Unique(winners) = trace else { return Err(InvalidInput.into()) };
            if ordered.iter().any(|row| row.applied != winners.contains(&row.transaction)) {
                return Err(InvalidInput.into());
            }
            return exclusion_digest(ordered, unknown, markers, refunds, windows, self.daa, target);
        }
        if enhanced || self.record.kind == TARGET_FORMAT {
            let Trace::Ambiguous(status) = trace else { return Err(InvalidInput.into()) };
            let nonce = terms(self.order.side).ok_or(InvalidInput)?.1;
            let movement = matches!(self.order.side, Side::Transfer { .. } | Side::TransferFrom { .. } | Side::Approve { .. });
            if !(first..end).contains(&nonce) || (!movement && serials.iter().filter(|(_, n)| *n == nonce).count() < 2)
                || unknown.is_empty() || ordered.iter().any(|w| {
                    let expected = (!unknown.contains(&w.transaction)).then_some(w.applied);
                    status.get(&w.transaction) != Some(&expected)
                })
            {
                return Err(InvalidInput.into());
            }
            if enhanced {
                return exclusion_digest(ordered, unknown, markers, refunds, windows, self.daa, target);
            }
            let bytes = borsh::to_vec(&(ordered, unknown, markers))?;
            return Ok((kaspa_hashes::blake2b_512_keyed(b"MISAKA/wallet/ordered-writers/v4", &bytes), target.ok_or(InvalidInput)?));
        }
        let Trace::Unique(winners) = trace else { return Err(InvalidInput.into()) };
        if ordered.iter().any(|row| row.applied != winners.contains(&row.transaction)) {
            return Err(InvalidInput.into());
        }
        // Keep the exact v2 preimage for all existing pins. Only an
        // ambiguous ordering can require indexed order evidence.
        let mut bytes = borsh::to_vec(&ordered)?;
        if !markers.is_empty() {
            if !matches!(consumed(&serials, first, end, &BTreeMap::new()), Some(Trace::Ambiguous(_))) {
                return Err(InvalidInput.into());
            }
            bytes.extend_from_slice(&borsh::to_vec(&markers)?);
        }
        Ok((kaspa_hashes::blake2b_512_keyed(b"MISAKA/wallet/ordered-writers/v2", &bytes), target.ok_or(InvalidInput)?))
    }

    pub(super) fn reopen_answer(&self, q: Query, snapshot: Snapshot, answer: &Value) -> RpcResult<Value> {
        if matches!(self.record.kind.as_str(), TARGET_FORMAT | REFUND_WRITERS_FORMAT | WINDOW_WRITERS_FORMAT) {
            let mut doc = self.reopen_ordered(q, snapshot, answer)?;
            match &self.record.funded_refund {
                Some(due) => {
                    if answer.get("fundedRefund") != Some(due) || doc["nonceConsumedByOriginal"] != false {
                        return Err(corrupt());
                    }
                    doc["fundedRefund"] = due.clone();
                }
                None if answer.get("fundedRefund") != Some(&Value::Null) => return Err(corrupt()),
                None => {}
            }
            doc["kind"] = json!(match self.record.kind.as_str() {
                WINDOW_WRITERS_FORMAT => WINDOW_WRITERS_VIEW,
                REFUND_WRITERS_FORMAT => REFUND_WRITERS_VIEW,
                _ => TARGET_VIEW,
            });
            return Ok(doc);
        }
        if let Some(refund_row) = &self.record.funded_refund {
            if answer["fundedRefund"].is_null() {
                return Err(missing());
            }
            if &answer["fundedRefund"] != refund_row || !answer["assetEffect"].is_null() {
                return Err(corrupt());
            }
            let mut doc = if self.record.ordered_digest.is_some() {
                let verified = self.reopen_ordered(q, snapshot, answer)?;
                if verified["nonceConsumedByOriginal"] != false {
                    return Err(corrupt());
                }
                verified
            } else {
                // A local out-of-range nonce already excludes consumption.
                // Validate any additional sequence without importing it as
                // trusted history or allowing a contradictory application.
                let rows = &answer["orderedWriters"];
                if !rows.is_null() && self.review_rows_at(q.child, rows).map_err(|_| corrupt())?.1 {
                    return Err(corrupt());
                }
                self.reopened(q, snapshot, &Value::Null)?
            };
            doc["kind"] = json!(refund::VIEW);
            doc["fundedRefund"] = refund_row.clone();
            doc["nonceConsumedByOriginal"] = json!(false);
            return Ok(doc);
        }
        if self.record.ordered_digest.is_none() {
            return self.reopened(q, snapshot, answer);
        }
        self.reopen_ordered(q, snapshot, answer)
    }

    fn reopen_ordered(&self, q: Query, snapshot: Snapshot, answer: &Value) -> RpcResult<Value> {
        let expected = self.record.ordered_digest.ok_or_else(corrupt)?;
        let rows = &answer["orderedWriters"];
        if rows.is_null() {
            return Err(missing());
        }
        let (digest, applied) = self.review_rows_at(q.child, rows).map_err(|_| corrupt())?;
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

// Bind rejection evidence separately. Previous digest domains and the
// meaning of a missing order row in a legacy answer remain unchanged.
fn exclusion_digest(
    ordered: Vec<Writer>,
    undecided: BTreeSet<Hash64>,
    positive: BTreeMap<Hash64, (String, Hash64)>,
    refunds: BTreeMap<Hash64, (String, u64, u32, u64)>,
    windows: BTreeMap<Hash64, (String, u64, String)>,
    daa: u64,
    target: Option<bool>,
) -> io::Result<(Hash64, bool)> {
    if !windows.is_empty() {
        let bytes = borsh::to_vec(&(daa, ordered, undecided, positive, refunds, windows))?;
        return Ok((kaspa_hashes::blake2b_512_keyed(b"MISAKA/wallet/ordered-writers/v6", &bytes), target.ok_or(InvalidInput)?));
    }
    let bytes = borsh::to_vec(&(ordered, undecided, positive, refunds))?;
    Ok((kaspa_hashes::blake2b_512_keyed(b"MISAKA/wallet/ordered-writers/v5", &bytes), target.ok_or(InvalidInput)?))
}
