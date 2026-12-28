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
        let digest = self.check_steps(self.original, snapshot, response)?.ok_or_else(missing)?;
        if &response["orderSteps"] != local || self.steps_digest.is_some_and(|old| old != digest) {
            return Err(corrupt());
        }
        let raw = json!({"kind":FORMAT, "action":self.record, "stepsDigest":digest}).to_string();
        Self::parse(&raw, self.record.network, self.original.transaction).map_err(|_| corrupt())?;
        Ok(raw)
    }

    fn check_steps(&self, q: Query, snapshot: Snapshot, response: &Value) -> RpcResult<Option<Hash64>> {
        if !response["fundedRefund"].is_null() || self.record.asset_effect.is_null() {
            return Err(corrupt());
        }
        if response["orderSteps"].is_null() && response["assetEffect"].is_null() && response["orderedWriters"].is_null() {
            return Ok(None);
        }
        // Recheck any writer proof required by the original action. Do not
        // import extra remote writer claims into an ordinary v1 action.
        let answer = if self.record.ordered_digest.is_some() { response } else { &response["assetEffect"] };
        self.reopen_answer(q, snapshot, answer)?;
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
            || source["rank"].as_u64().is_none()
            || !source["priorityCancel"].is_boolean()
            || steps["events"].as_array().is_none_or(Vec::is_empty)
        {
            return Err(corrupt());
        }
        // A different selected child can commit the same after-state. The
        // caller verifies that child's header. Normalize only this field and
        // object key order. Preserve every event, amount and array position.
        let mut normalized = json!([self.record, steps]);
        normalized[1]["committedBy"] = json!(self.original.child);
        normalized.sort_all_objects();
        let bytes = serde_json::to_vec(&normalized).map_err(|_| corrupt())?;
        Ok(Some(kaspa_hashes::blake2b_512_keyed(b"MISAKA/order-steps/local/v1", &bytes)))
    }

    pub(super) fn restore_steps(
        &self,
        q: Query,
        snapshot: Snapshot,
        result: RpcResult<(Snapshot, Value)>,
        doc: &mut Value,
    ) -> RpcResult<()> {
        let expected = self.steps_digest.ok_or_else(corrupt)?;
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
            Some(found) if found == expected => {
                doc["orderSteps"] = response["orderSteps"].take();
                doc["orderStepsStatus"] = json!("matched");
            }
            Some(_) => return Err(corrupt()),
        }
        Ok(())
    }
}
