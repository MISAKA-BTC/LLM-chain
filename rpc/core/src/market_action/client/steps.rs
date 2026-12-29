//! A trusted local v7 envelope keeps the original action contract. Only a
//! complete local reconstruction matched against the selected v6 view can
//! supply its digest. A legacy action cannot learn steps from a peer.
use super::*;

const FORMAT: &str = "moe3-action-checkpoint-v7";

pub(super) fn unpack(value: Value) -> io::Result<(Value, Option<Hash64>)> {
    if value["kind"] != FORMAT {
        return Ok((value, None));
    }
    let digest = id(&value["stepsDigest"])?;
    let mut fields = value.as_object().filter(|m| m.len() == 3).ok_or(InvalidInput)?.clone();
    Ok((fields.remove("action").ok_or(InvalidInput)?, Some(digest)))
}

pub(super) fn unavailable(doc: &mut Value, status: &str) {
    doc["orderSteps"] = Value::Null;
    doc["orderStepsStatus"] = json!(status);
}

// The writer proof covers this signer only. Match the original and any
// same-acceptance opening/close by exact transaction and slot. A different
// taker on a fill belongs to a different signer, not this nonce sequence.
fn check_locations(steps: &Value, rows: &[Value], effect: &Value) -> RpcResult<()> {
    let position = |location: &Value, transaction: &Value| {
        rows.iter().position(|row| {
            row["applied"] == true && &row["transaction"] == transaction
                && ["transaction", "source", "sourceIndex", "rank", "priorityCancel"]
                    .iter().all(|&key| row[key] == location[key])
        })
    };
    let source = &steps["sourceAction"];
    let current = position(source, &effect["transaction"]).ok_or_else(corrupt)?;
    for event in steps["events"].as_array().ok_or_else(corrupt)? {
        let valid = match event["kind"].as_str() {
            Some("release") => {
                let target = &event["order"];
                target == &effect["cancelledOrderId"] && !target.is_null() && match event.get("openingHere") {
                    Some(Value::Null) => !rows.iter().any(|w| &w["transaction"] == target && w["applied"] == true),
                    Some(open) => position(open, target).is_some_and(|i| {
                        i < current && open["priorityCancel"] == false
                            && rows[i].get("orderRecord").is_none_or(|record| {
                                matches!(record["kind"].as_str(), Some("limit" | "replace"))
                            })
                    }),
                    None => false,
                }
            }
            Some("reserve" | "selfPrevention") => event["order"] == effect["transaction"],
            Some("closedBy") => {
                event["order"] == effect["transaction"]
                    && position(&event["closing"], &effect["auctionClose"]["transaction"]).is_some_and(|i| i > current)
            }
            Some("fill") => {
                let taker = &event["taker"];
                if taker["transaction"] == source["transaction"] {
                    taker == source
                } else {
                    rows.iter().all(|row| {
                        let same_source = taker["source"] == row["source"];
                        taker["transaction"] != row["transaction"]
                            && same_source == (taker["rank"] == row["rank"])
                            && (!same_source || taker["sourceIndex"] != row["sourceIndex"])
                    })
                }
            }
            _ => false,
        };
        if !valid {
            return Err(corrupt());
        }
    }
    Ok(())
}

impl ActionCheckpoint {
    /// The caller can still display the independently verified action on a
    /// legacy or partial reader. Other errors invalidate the observation.
    pub fn order_steps_absence(error: &RpcError) -> Option<&'static str> {
        if matches!(error, RpcError::General(s) | RpcError::RpcSubsystem(s)
        if s.contains("unknown view 'moe3-action-acceptance-v6' (fence-schedule,"))
        {
            return Some("unsupported");
        }
        match error.diagnostic()?.code {
            DiagnosticCode::Unsupported => Some("unsupported"),
            DiagnosticCode::NativeUnavailable => Some("historyUnavailable"),
            DiagnosticCode::OutsideWindow => Some("outsideWindow"),
            DiagnosticCode::NotFinalized => Some("notFinalized"),
            _ => None,
        }
    }

    /// Keep the original confirmation API for callers without private storage.
    pub async fn confirm_order_steps(
        &self,
        client: &(impl RpcApi + ?Sized),
        local: &Value,
        selected: &Value,
        selected_daa: u64,
    ) -> RpcResult<()> {
        self.confirmed_order_steps_checkpoint(client, local, selected, selected_daa).await.map(drop)
    }

    /// Call inside the same open session as the local reconstruction and
    /// ordinary receipt. Only the ordinary public query crosses the wire.
    pub async fn confirmed_order_steps_checkpoint(
        &self,
        client: &(impl RpcApi + ?Sized),
        local: &Value,
        selected: &Value,
        selected_daa: u64,
    ) -> RpcResult<String> {
        let q = self.original;
        if selected["status"] != "selected"
            || selected["tip"] != json!(q.tip)
            || selected["committedBy"] != json!(q.child)
            || selected["transaction"] != json!(q.transaction)
            || selected["assetEffect"] != self.record.asset_effect
            || self.record.asset_effect.is_null()
        {
            return Err(missing());
        }
        let (snapshot, response) = read_snapshot(client, &self.record.query, selected_daa, ORDER_STEPS_VIEW).await?;
        if selected["importEpoch"] != snapshot.epoch.to_string()
            || selected["virtualGeneration"] != snapshot.generation.to_string()
        {
            return Err(changed());
        }
        self.pin_steps(local, snapshot, &response)
    }

    pub(super) fn pin_steps(&self, local: &Value, snapshot: Snapshot, response: &Value) -> RpcResult<String> {
        if !response["orderSteps"].is_null() && &response["orderSteps"] != local {
            return Err(corrupt());
        }
        let digest = self.check_steps(self.original, snapshot, response)?.ok_or_else(missing)?;
        let raw = json!({"kind":FORMAT, "action":self.record, "stepsDigest":digest}).to_string();
        Self::parse(&raw, self.record.network, self.original.transaction).map_err(|_| corrupt())?;
        Ok(raw)
    }

    fn check_steps(&self, q: Query, snapshot: Snapshot, response: &Value) -> RpcResult<Option<Hash64>> {
        if !response["fundedRefund"].is_null() || self.record.asset_effect.is_null() {
            return Err(corrupt());
        }
        // Null in a supplemental field cannot invalidate an independently
        // reopened receipt. Still check every supplied field before treating
        // any sibling as absent, including steps when writers are missing.
        let expected = self.project_at(q, snapshot)?;
        let effect = &response["assetEffect"];
        if !effect.is_null() && effect != &expected["assetEffect"] {
            return Err(corrupt());
        }
        let rows = &response["orderedWriters"];
        if !rows.is_null() {
            // Older v7 envelopes can contain a v1 action even when the peer
            // returns a complete sequence. Such rows can contradict the pin
            // but cannot add new writer evidence to it.
            let (digest, applied) = self.review_rows_at(q.child, rows).map_err(|_| corrupt())?;
            if !applied || self.record.ordered_digest.is_some_and(|old| old != digest) {
                return Err(corrupt());
            }
        }
        let steps = &response["orderSteps"];
        if steps.is_null() {
            return Ok(None);
        }
        let (kind, nonce) = terms(self.order.side).ok_or_else(corrupt)?;
        let source = &steps["sourceAction"];
        if steps["version"] != 1
            || steps["settlement"] != "provisional"
            || steps["kind"] != kind
            || steps["nonce"] != nonce.to_string()
            || steps["parent"] != json!(q.parent)
            || steps["accepting"] != json!(q.accepting)
            || steps["committedBy"] != json!(q.child)
            || steps["daa"] != self.record.accepting_daa
            || steps["beforeRoot"] != json!(snapshot.before.root)
            || steps["afterRoot"] != json!(snapshot.after.root)
            || steps["model"] != json!(q.model)
            || steps["signer"] != json!(q.signer)
            || steps["signedHash"] != json!(q.signed_hash)
            || source["transaction"] != json!(q.transaction)
            || source["source"] != json!(q.source)
            || source["sourceIndex"] != q.index
            || source["rank"].as_u64().is_none_or(|rank| rank >= sources::MAX_GROUPS as u64 || (rank == 0) != (q.source == q.parent))
            || !source["priorityCancel"].is_boolean()
            || (source["priorityCancel"] == true && kind != "cancel")
        {
            return Err(corrupt());
        }
        // A fill or same-acceptance cancellation can reference a different
        // block even without writer ambiguity. It cannot name the new child.
        let child = json!(q.child);
        let events = steps["events"].as_array().ok_or_else(corrupt)?;
        if events.is_empty() || events.iter().any(|event| {
            ["openingHere", "closing", "taker"].iter().any(|&field| event[field]["source"] == child)
        }) {
            return Err(corrupt());
        }
        if let Some(rows) = rows.as_array() {
            check_locations(steps, rows, &self.record.asset_effect)?;
        }
        // A different selected child can commit the same after-state. The
        // caller verifies that child's header. Normalize only this field and
        // object key order. Preserve every event, amount and array position.
        let mut normalized = json!([self.record, steps]);
        normalized[1]["committedBy"] = json!(self.original.child);
        normalized.sort_all_objects();
        let bytes = serde_json::to_vec(&normalized).map_err(|_| corrupt())?;
        let digest = kaspa_hashes::blake2b_512_keyed(b"MISAKA/order-steps/local/v1", &bytes);
        if self.steps_digest.is_some_and(|old| old != digest) {
            return Err(corrupt());
        }
        let complete = !effect.is_null() && (!rows.is_null() || self.record.ordered_digest.is_none());
        Ok(complete.then_some(digest))
    }

    pub(super) fn restore_steps(
        &self,
        q: Query,
        snapshot: Snapshot,
        result: RpcResult<(Snapshot, Value)>,
        doc: &mut Value,
    ) -> RpcResult<()> {
        self.steps_digest.ok_or_else(corrupt)?;
        let (cut, mut response) = match result {
            Err(error) => {
                let Some(status) = Self::order_steps_absence(&error) else { return Err(error) };
                unavailable(doc, status);
                return Ok(());
            }
            Ok(answer) => answer,
        };
        if cut != snapshot {
            return Err(changed());
        }
        match self.check_steps(q, cut, &response)? {
            None => unavailable(doc, "unobserved"),
            Some(_) => {
                doc["orderSteps"] = response["orderSteps"].take();
                doc["orderStepsStatus"] = json!("matched");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_steps_do_not_reuse_a_signer_slot_for_a_different_taker() {
        let h = Hash64::from_u64_word;
        let source = json!({"transaction":h(1),"source":h(8),"sourceIndex":1,"rank":0,"priorityCancel":false});
        let effect = json!({"transaction":h(1)});
        let mut steps = json!({"sourceAction":source,"events":[{"kind":"fill","taker":source}]});
        let mut writer = source.clone();
        writer["applied"] = json!(true);
        let rows = [writer];
        check_locations(&steps, &rows, &effect).unwrap();
        steps["events"][0]["taker"]["transaction"] = json!(h(2));
        assert!(check_locations(&steps, &rows, &effect).is_err());
        steps["events"][0]["taker"]["sourceIndex"] = json!(2);
        check_locations(&steps, &rows, &effect).unwrap();
        steps["events"][0]["taker"]["rank"] = json!(1);
        assert!(check_locations(&steps, &rows, &effect).is_err());
    }

    #[test]
    fn replacement_steps_join_both_neighbors_by_exact_applied_slot() {
        let h = Hash64::from_u64_word;
        let location = |i| json!({"transaction":h(i),"source":h(8),"sourceIndex":i,"rank":0,"priorityCancel":false});
        let rows: Vec<_> = (1..=4).map(|i| {
            let mut row = location(i);
            row["applied"] = json!(i != 3);
            row
        }).collect();
        let effect = json!({"transaction":h(2),"cancelledOrderId":h(1),"auctionClose":{"transaction":h(4)}});
        let steps = json!({"sourceAction":location(2),"events":[
            {"kind":"release","order":h(1),"openingHere":location(1)},
            {"kind":"reserve","order":h(2)},
            {"kind":"closedBy","order":h(2),"closing":location(4)}]});
        check_locations(&steps, &rows, &effect).unwrap();
        for (path, wrong) in [("/events/0/openingHere/sourceIndex",json!(3)),
            ("/events/2/closing/rank",json!(1)), ("/events/2/closing",location(3))] {
            let mut bad = steps.clone();
            *bad.pointer_mut(path).unwrap() = wrong;
            assert!(check_locations(&bad, &rows, &effect).is_err());
        }
        let mut missing = steps.clone();
        missing["events"][0]["openingHere"] = Value::Null;
        assert!(check_locations(&missing, &rows, &effect).is_err());
        missing["events"][0].as_object_mut().unwrap().remove("openingHere");
        assert!(check_locations(&missing, &rows, &effect).is_err());
        let mut cancelled = rows.clone();
        cancelled[0]["orderRecord"] = json!({"kind":"cancel","orderId":h(8)});
        assert!(check_locations(&steps, &cancelled, &effect).is_err());
        let mut inactive = rows.clone();
        inactive[0]["applied"] = Value::Null;
        assert!(check_locations(&steps, &inactive, &effect).is_err());
        let mut reversed = rows;
        reversed.swap(0, 1);
        assert!(check_locations(&steps, &reversed, &effect).is_err());
    }
}
