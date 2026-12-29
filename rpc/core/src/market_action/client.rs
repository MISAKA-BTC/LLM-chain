//! Portable evidence from a trusted local position-receipt. Never parse a
//! checkpoint supplied by the peer as local evidence. Only the public query
//! crosses the wire. A reported delta must also match the local receipt.
use super::*;
use crate::{
    GetPalwFenceScheduleRequest, GetVirtualChainFromBlockResponse as PathPage, RpcResult,
    api::rpc::RpcApi,
    error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError},
    market_order::Unique,
    market_position::PositionPublication,
};
use kaspa_consensus_core::{Hash, block::Block, config::params::Params, network::NetworkId, palw_tb1::verify_accepted_body};
use serde_json::{Value, json};

const FORMAT: &str = "moe3-action-checkpoint-v1";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    kind: String,
    network: NetworkId,
    genesis: Hash64,
    consensus_params_id: Hash,
    consensus_schedule_id: Hash,
    query: String,
    order: String,
    before_commitment: Hash64,
    after_commitment: Hash64,
    before_account: String,
    after_account: String,
    before_root: Hash64,
    after_root: Hash64,
    accepted_id_root: Hash64,
    accepting_daa: String,
    asset_effect: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ordered_digest: Option<Hash64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    funded_refund: Option<Value>,
}

pub struct ActionCheckpoint {
    record: Record,
    original: Query,
    order: Order,
    daa: u64,
    steps_digest: Option<Hash64>,
}

fn id(v: &Value) -> io::Result<Hash64> {
    let raw = v.as_str().ok_or(InvalidInput)?;
    raw.parse::<Hash64>().ok().filter(|s| *s != Hash64::default() && s.to_string() == raw).ok_or_else(|| InvalidInput.into())
}

fn amount(v: &Value) -> io::Result<Option<u128>> {
    if v.is_null() {
        return Ok(None);
    }
    let raw = v.as_str().ok_or(InvalidInput)?;
    let x = raw.parse::<u128>().map_err(|_| InvalidInput)?;
    if x.to_string() != raw {
        return Err(InvalidInput.into());
    }
    Ok(Some(x))
}

// Validate applicable fields even before contacting a history peer. The
// later read still has to match the entire original and both account rows.
fn valid_order_or_movement(e: &Value, side: Side, closed: bool) -> io::Result<bool> {
    let before = amount(&e["allowanceBeforeAtoms"])?;
    let after = amount(&e["allowanceAfterAtoms"])?;
    let allowance = match side {
        Side::Approve { atoms, .. } => before.is_some() && after == Some(atoms),
        Side::TransferFrom { atoms, .. } => before.and_then(|n| n.checked_sub(atoms)).is_some_and(|n| Some(n) == after),
        _ => before.is_none() && after.is_none(),
    };
    let returned = amount(&e["releasedAtoms"])?;
    let refund = amount(&e["refundSompi"])?;
    let release = match side {
        Side::Cancel { .. } => matches!((returned, refund), (Some(1..), None) | (None, Some(1..))),
        Side::Replace { buy: true, .. } => returned.is_none() && refund.is_some_and(|v| v > 0),
        Side::Replace { buy: false, .. } => refund.is_none() && returned.is_some_and(|v| v > 0),
        _ => returned.is_none() && refund.is_none(),
    };
    let place = match side {
        Side::Limit { buy, lots, tick, .. } | Side::Replace { buy, lots, tick, .. } => {
            let Some(filled) = amount(&e["filledAtoms"])? else { return Ok(false) };
            if lots == 0 || tick == 0 || (matches!(side, Side::Replace { .. }) && filled != 0) {
                return Ok(false);
            }
            if buy {
                let (Some((deposit, _)), Some(held), Some(saving)) =
                    (side.deposit(), amount(&e["heldSompi"])?, amount(&e["priceImprovementSompi"])?)
                else {
                    return Ok(false);
                };
                let full = u128::from(deposit);
                let price = u128::from(tick) * 100;
                if held > full || held % price != 0 {
                    return Ok(false);
                }
                let filled_lots = (full - held) / price;
                let accounted = if closed {
                    held == 0 && filled == 0 && saving == 0
                } else if filled_lots == 0 {
                    filled == 0 && saving == 0
                } else {
                    filled != 0 && filled % filled_lots == 0 && saving < full - held
                };
                accounted
                    && e["reservedAtoms"].is_null()
                    && e["heldAtoms"].is_null()
                    && amount(&e["reservedSompi"])? == Some(full)
            } else {
                let (Some(initial), Some(held)) = (amount(&e["reservedAtoms"])?, amount(&e["heldAtoms"])?) else {
                    return Ok(false);
                };
                let count = u128::from(lots);
                ["reservedSompi", "heldSompi", "priceImprovementSompi"].iter().all(|key| e[*key].is_null())
                    && initial > 0
                    && initial % count == 0
                    && filled % (initial / count) == 0
                    && if closed { held == 0 && filled == 0 } else { held.checked_add(filled) == Some(initial) }
            }
        }
        _ => ["reservedSompi", "heldSompi", "reservedAtoms", "heldAtoms", "filledAtoms", "priceImprovementSompi"]
            .iter()
            .all(|key| e[*key].is_null()),
    };
    Ok(allowance && release && place)
}

// A later signed action in the same selected group removed the new
// listing order. Its refund belongs to that action, never this placement.
fn valid_auction_close(e: &Value, side: Side, transaction: Hash64, before: u64, after: u64) -> io::Result<bool> {
    use kaspa_consensus_core::{
        palw_model_market_v1::moe3::auction::listing::ROUNDS, palw_state_v2::moe3_order::batch::venue::{ROUND_BASE,MARKET_1_ROUND_BASE},
    };
    let (Side::Limit { period, nonce, buy, lots, tick, .. } | Side::Replace { period, nonce, buy, lots, tick, .. }) = side else {
        return Ok(false);
    };
    let close = &e["auctionClose"];
    let closing = id(&close["transaction"])?;
    let Some(n) = amount(&close["nonce"])? else { return Ok(false) };
    let Some(total) = amount(&close["lotAtoms"])?.and_then(|unit| unit.checked_mul(u128::from(lots))) else {
        return Ok(false);
    };
    Ok([ROUND_BASE, MARKET_1_ROUND_BASE].into_iter().any(|base| (base..base + u64::from(ROUNDS)).contains(&period))
        && close["period"] == period.to_string()
        && close["lots"] == lots.to_string()
        && close["tick"] == tick.to_string()
        && total > 0
        && (buy || amount(&e["reservedAtoms"])? == Some(total))
        && closing != transaction
        && !matches!(side, Side::Replace { target,.. } if target == closing)
        && before <= nonce
        && u128::from(nonce) < n
        && n < u128::from(after)
        && valid_order_or_movement(e, side, true)?)
}

// V2 is confined to a continuous incoming limit stopped against its own
// resting order. No explicit cancellation or replacement leg is involved.
fn valid_prevention(e: &Value, side: Side) -> Option<()> {
    use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::{CONTINUOUS, MARKET_1_CONTINUOUS};
    let Side::Limit { period: CONTINUOUS | MARKET_1_CONTINUOUS, buy, tick, lots, .. } = side else { return None };
    let r = &e["placementRelease"];
    let value = |v: &Value| amount(v).ok().flatten();
    let unit = value(&r["lotAtoms"])?;
    let remaining = u64::try_from(value(&r["unfilledLots"])?).ok()?;
    let filled = lots.checked_sub(remaining)?;
    if tick == 0
        || unit == 0
        || remaining == 0
        || r["cause"] != "self-match-prevented"
        || r["lots"] != lots.to_string()
        || r["tick"] != tick.to_string()
        || value(&e["filledAtoms"])? != unit.checked_mul(u128::from(filled))?
        || ["releasedAtoms", "refundSompi", "allowanceBeforeAtoms", "allowanceAfterAtoms"].iter().any(|k| !e[*k].is_null())
    {
        return None;
    }
    let total = unit.checked_mul(u128::from(lots))?;
    let returned = unit.checked_mul(u128::from(remaining))?;
    if buy {
        let paid = u64::try_from(value(&r["buyerCostSompi"])?).ok()?;
        let saving = u64::try_from(value(&e["priceImprovementSompi"])?).ok()?;
        let refund = remaining.checked_mul(u64::from(tick))?.checked_mul(100)?;
        let full = side.deposit()?.0;
        if r.get("returnedAtoms") != Some(&Value::Null)
            || r["returnedSompi"] != refund.to_string()
            || !e["reservedAtoms"].is_null()
            || !e["heldAtoms"].is_null()
            || e["heldSompi"] != "0"
            || (filled == 0) != (paid == 0)
            || e["reservedSompi"] != full.to_string()
            || paid.checked_add(saving)?.checked_add(refund)? != full
        {
            return None;
        }
    } else if r.get("returnedSompi") != Some(&Value::Null)
        || r.get("buyerCostSompi") != Some(&Value::Null)
        || r["returnedAtoms"] != returned.to_string()
        || e["reservedAtoms"] != total.to_string()
        || e["heldAtoms"] != "0"
        || !e["reservedSompi"].is_null()
        || !e["heldSompi"].is_null()
        || !e["priceImprovementSompi"].is_null()
    {
        return None;
    }
    Some(())
}

impl ActionCheckpoint {
    /// Use only after verifying the packet, signature, original grant and
    /// committed adjacent states. A legacy or incomplete receipt has no pin.
    pub fn export(params: &Params, signer: Hash64, tx: &Transaction, receipt: &Value) -> io::Result<Option<String>> {
        let effect = receipt.pointer("/movement/effectObservation").unwrap_or(&receipt["orderObservation"]);
        let prior = &effect["prior"];
        let at = &effect["accepted"];
        let loc = &receipt["selectedAcceptance"];
        if loc.is_null()
            || at.is_null()
            || prior.is_null()
            || prior["account"].is_null()
            || at["account"].is_null()
            || prior["commitment"].is_null()
            || at["commitment"].is_null()
            || receipt.pointer("/history/complete") != Some(&Value::Bool(true))
            || !matches!(
                receipt["acceptanceComparison"]["status"].as_str(),
                Some("noPriorObservation" | "unchanged" | "newlySelected" | "reaccepted")
            )
        {
            return Ok(None);
        }
        let order: Order = borsh::from_slice(tx.payload.get(8..).ok_or(InvalidInput)?)?;
        let q = Query {
            tip: id(&receipt["observed"]["tip"])?,
            parent: id(&prior["block"])?,
            accepting: id(&loc["accepting"])?,
            child: id(&at["committedBy"])?,
            source: id(&loc["source"])?,
            index: loc["sourceIndex"].as_u64().and_then(|v| u32::try_from(v).ok()).ok_or(InvalidInput)?,
            transaction: id(&receipt["txid"])?,
            signed_hash: id(&receipt["signedHash"])?,
            model: order.model,
            signer,
        };
        if id(&at["block"])? != q.accepting
            || id(&prior["committedBy"])? != q.accepting
            || id(&at["transaction"])? != q.transaction
            || id(&at["signedHash"])? != q.signed_hash
            || id(&receipt["genesis"])? != params.genesis.hash
            || receipt["network"] != params.net.to_string()
            || q.order(tx, params.genesis.hash)? != order
        {
            return Err(InvalidInput.into());
        }
        let record = Record {
            kind: FORMAT.into(),
            network: params.net,
            genesis: params.genesis.hash,
            consensus_params_id: params.consensus_params_id(),
            consensus_schedule_id: params.consensus_schedule_id(),
            query: q.encode()?,
            order: hex::encode(order.payload()),
            before_commitment: id(&prior["commitment"])?,
            after_commitment: id(&at["commitment"])?,
            before_account: prior["account"].as_str().ok_or(InvalidInput)?.into(),
            after_account: at["account"].as_str().ok_or(InvalidInput)?.into(),
            before_root: id(&prior["root"])?,
            after_root: id(&at["root"])?,
            accepted_id_root: id(&at["acceptedIdRoot"])?,
            accepting_daa: at["daa"].as_str().ok_or(InvalidInput)?.into(),
            ordered_digest: None,
            funded_refund: None,
            asset_effect: effect["assetEffect"].clone(),
        };
        let raw = serde_json::to_string(&record)?;
        let mut pin = Self::parse(&raw, params.net, q.transaction)?;
        let rows = &effect["nonceUse"]["orderedWriters"];
        // An effect that depends on a partial sequence must never be
        // re-opened through the legacy view without its writer digest.
        if writers::partial(rows) || writers::has_exclusions(rows) || writers::has_windows(rows) {
            pin.record.funded_refund = effect.get("fundedRefund").filter(|v| !v.is_null()).cloned();
            return pin.with_ordered_rows(rows).map(Some);
        }
        Ok(Some(raw))
    }

    /// Supplementary pin for an accepted bid that did not use its nonce.
    /// The refund row names the historical obligation, not its later payout.
    pub fn export_refund(params: &Params, signer: Hash64, tx: &Transaction, receipt: &Value) -> io::Result<Option<String>> {
        let doc = &receipt["orderObservation"]["fundedRefund"];
        if doc.is_null() { return Ok(None); }
        let raw = match Self::export_ordered(params, signer, tx, receipt)? {
            Some(raw) => raw,
            None => match Self::export(params, signer, tx, receipt)? {
                Some(raw) => raw,
                None => return Ok(None),
            }
        };
        let mut pin = Self::parse(&raw, params.net, tx.id())?;
        if !matches!(pin.record.kind.as_str(), writers::TARGET_FORMAT | writers::REFUND_WRITERS_FORMAT | writers::WINDOW_WRITERS_FORMAT) {
            pin.record.kind = refund::FORMAT.into();
        }
        pin.record.funded_refund = Some(doc.clone());
        let raw = serde_json::to_string(&pin.record)?;
        Self::parse(&raw, params.net, tx.id())?;
        Ok(Some(raw))
    }

    /// The expected transaction is an independent input. Keep the exact
    /// original checkpoint in private storage even on removal or read error.
    pub fn parse(raw: &str, network: NetworkId, transaction: Hash64) -> io::Result<Self> {
        if raw.len() > 16384 {
            return Err(InvalidInput.into());
        }
        let Unique(value) = serde_json::from_str(raw).map_err(|_| InvalidInput)?;
        let (value, steps_digest) = steps::unpack(value)?;
        if ["orderedDigest","fundedRefund"].iter().any(|&key|value.get(key).is_some_and(Value::is_null)) {
            return Err(InvalidInput.into());
        }
        let record: Record = serde_json::from_value(value).map_err(|_| InvalidInput)?;
        let original = Query::decode(&record.query)?;
        let bytes = hex::decode(&record.order).map_err(|_| InvalidInput)?;
        let order: Order = borsh::from_slice(bytes.get(8..).ok_or(InvalidInput)?)?;
        let daa = record.accepting_daa.parse::<u64>().map_err(|_| InvalidInput)?;
        let before = Accounts::decode(&record.before_account)?;
        let after = Accounts::decode(&record.after_account)?;
        let delegated = matches!(order.side, Side::TransferFrom { owner,.. } if owner != original.signer);
        let recipient = matches!(order.side, Side::Transfer { .. } | Side::TransferFrom { .. });
        if !matches!((record.kind.as_str(), record.ordered_digest, record.funded_refund.is_some()),
            (FORMAT, None, false) | (writers::ORDERED_FORMAT, Some(_), false) | (refund::FORMAT, _, true) | (writers::TARGET_FORMAT | writers::REFUND_WRITERS_FORMAT | writers::WINDOW_WRITERS_FORMAT, Some(_), _))
            || record.ordered_digest == Some(Hash64::default())
            || record.network != network
            || original.transaction != transaction
            || record.consensus_params_id == Hash::default()
            || record.consensus_schedule_id == Hash::default()
            || [record.genesis, record.before_root, record.after_root, record.accepted_id_root].contains(&Hash64::default())
            || [record.before_commitment, record.after_commitment].contains(&Hash64::default())
            || before.root != record.before_root
            || after.root != record.after_root
            || after.signer_nonce < before.signer_nonce
            || after.owner_nonce < before.owner_nonce
            || [before, after]
                .iter()
                .any(|a| a.recipient.is_some() != recipient || (!delegated && a.owner_nonce != a.signer_nonce))
            || record.genesis != order.genesis
            || original.model != order.model
            || record.order != hex::encode(order.payload())
            || daa.to_string() != record.accepting_daa
            || terms(order.side).is_none()
        {
            return Err(InvalidInput.into());
        }
        if let Some(doc) = &record.funded_refund {
            refund::check(doc, order, original.signer, transaction, original.accepting, after.root)?;
            let (_, nonce) = terms(order.side).ok_or(InvalidInput)?;
            if !record.asset_effect.is_null() || (record.ordered_digest.is_none()
                && (before.signer_nonce..after.signer_nonce).contains(&nonce)) {
                return Err(InvalidInput.into());
            }
        }
        if steps_digest.is_some() && (record.asset_effect.is_null()
            || !matches!(order.side, Side::Limit { .. } | Side::Replace { .. } | Side::Cancel { .. }))
        {
            return Err(InvalidInput.into());
        }
        let pin = Self { record, original, order, daa, steps_digest };
        pin.validate_effect(before, after)?;
        Ok(pin)
    }

    pub fn identity(&self) -> (Hash64, Hash, Hash) {
        (self.record.genesis, self.record.consensus_params_id, self.record.consensus_schedule_id)
    }
    pub fn transaction(&self) -> Hash64 {
        self.original.transaction
    }

    fn validate_effect(&self, before: Accounts, after: Accounts) -> io::Result<()> {
        let e = &self.record.asset_effect;
        if e.is_null() {
            return Ok(());
        }
        let q = self.original;
        let (kind, nonce) = terms(self.order.side).ok_or(InvalidInput)?;
        if !(before.signer_nonce..after.signer_nonce).contains(&nonce)
            || (self.record.kind == writers::WINDOW_WRITERS_FORMAT && skipped_window(kind, self.daa, self.order.deadline).is_some())
        {
            return Err(InvalidInput.into());
        }
        // A separate owner may reset the allowance between two delegated
        // spends. Without an owner nonce advance, only this delegate can
        // reduce this allowance, and each spend must fit inside the interval.
        if let Side::TransferFrom { owner, .. } = self.order.side
            && owner != q.signer
            && before.owner_nonce == after.owner_nonce
            && (amount(&e["allowanceBeforeAtoms"])?.is_none_or(|v| v > before.allowance)
                || amount(&e["allowanceAfterAtoms"])?.is_none_or(|v| v < after.allowance))
        {
            return Err(InvalidInput.into());
        }
        match e["version"].as_u64() {
            Some(1)
                if e.get("placementRelease").is_none()
                    && e.get("auctionClose").is_none()
                    && valid_order_or_movement(e, self.order.side, false)? =>
            {
                ()
            }
            Some(2) if e.get("auctionClose").is_none() => valid_prevention(e, self.order.side).ok_or(InvalidInput)?,
            Some(3)
                if e.get("placementRelease").is_none()
                    && valid_auction_close(e, self.order.side, q.transaction, before.signer_nonce, after.signer_nonce)? =>
            {
                ()
            }
            _ => return Err(InvalidInput.into()),
        }
        if e["kind"] != kind
            || e["nonce"] != nonce.to_string()
            || id(&e["signer"])? != q.signer
            || id(&e["transaction"])? != q.transaction
            || id(&e["signedHash"])? != q.signed_hash
            || id(&e["model"])? != q.model
            || id(&e["source"])? != q.source
            || e["sourceIndex"] != q.index
            || id(&e["accepting"])? != q.accepting
            || id(&e["committedBy"])? != q.child
            || id(&e["beforeRoot"])? != self.record.before_root
            || id(&e["afterRoot"])? != self.record.after_root
        {
            return Err(InvalidInput.into());
        }
        for key in [
            "effectiveAtoms",
            "allowanceBeforeAtoms",
            "allowanceAfterAtoms",
            "reservedAtoms",
            "reservedSompi",
            "heldAtoms",
            "heldSompi",
            "releasedAtoms",
            "refundSompi",
            "filledAtoms",
            "priceImprovementSompi",
        ] {
            let n = amount(e.get(key).ok_or(InvalidInput)?)?;
            if key.ends_with("Sompi") && n.is_some_and(|x| x > u128::from(u64::MAX)) {
                return Err(InvalidInput.into());
            }
        }
        let (atoms, order, cancel) = match self.order.side {
            Side::Transfer { recipient, atoms, .. } => {
                (Some(if self.order.bond.is_none() && recipient == q.signer { 0 } else { atoms }), None, None)
            }
            Side::TransferFrom { owner, recipient, atoms, .. } => {
                (Some(if self.order.bond.is_none() && recipient == owner { 0 } else { atoms }), None, None)
            }
            Side::Limit { .. } => (None, Some(q.transaction), None),
            Side::Cancel { target, .. } => (None, None, Some(target)),
            Side::Replace { target, .. } => (None, Some(q.transaction), Some(target)),
            Side::Approve { .. } => (None, None, None),
            _ => return Err(InvalidInput.into()),
        };
        if amount(&e["effectiveAtoms"])? != atoms || e["orderId"] != json!(order) || e["cancelledOrderId"] != json!(cancel) {
            return Err(InvalidInput.into());
        }
        Ok(())
    }

    // The accepting block and transaction location are immutable. Its
    // selected child may change without removing that acceptance. Compare
    // all original rows and terms, allowing only the new committing hash.
    fn project_at(&self, q: Query, snapshot: Snapshot) -> RpcResult<Value> {
        if q != (Query { tip: q.tip, child: q.child, ..self.original }) || Query::decode(&q.encode().map_err(|_| corrupt())?).is_err() {
            return Err(corrupt());
        }
        let mut doc = self.project(q.tip, snapshot).map_err(|_| corrupt())?;
        if q.child != self.original.child {
            doc["previousCommittingChild"] = json!(self.original.child);
            doc["committedBy"] = json!(q.child);
            if !doc["assetEffect"].is_null() {
                doc["assetEffect"]["committedBy"] = json!(q.child);
            }
        }
        Ok(doc)
    }

    fn reopened(&self, q: Query, snapshot: Snapshot, effect: &Value) -> RpcResult<Value> {
        let doc = self.project_at(q, snapshot)?;
        // No data in the original receipt means unknown, even if a newer
        // reader now offers a plausible allocation for the same nonce.
        if !doc["assetEffect"].is_null() && &doc["assetEffect"] != effect {
            return Err(if effect.is_null() { missing() } else { corrupt() });
        }
        Ok(doc)
    }

    fn project(&self, tip: Hash64, s: Snapshot) -> io::Result<Value> {
        let q = self.original;
        let (kind, nonce) = terms(self.order.side).ok_or(InvalidInput)?;
        let recipient = matches!(self.order.side, Side::Transfer { .. } | Side::TransferFrom { .. });
        if s.before.encode()? != self.record.before_account
            || s.after.encode()? != self.record.after_account
            || s.daa != self.daa
            || s.before.root != self.record.before_root
            || s.after.root != self.record.after_root
            || s.accepted_root != self.record.accepted_id_root
            || [s.before, s.after].iter().any(|a| a.recipient.is_some() != recipient)
            || (!self.record.asset_effect.is_null() && !(s.before.signer_nonce..s.after.signer_nonce).contains(&nonce))
        {
            return Err(InvalidInput.into());
        }
        let row = |a: Accounts| {
            json!({"root":a.root,"sourceAtoms":a.balance.to_string(),"ownerNonce":a.owner_nonce.to_string(),
            "signerNonce":a.signer_nonce.to_string(),"recipientAtoms":a.recipient.map(|n|n.to_string()),"allowanceAtoms":a.allowance.to_string()})
        };
        Ok(json!({"kind":VIEW,"network":self.record.network.to_string(),"genesis":self.record.genesis,"tip":tip,
            "status":"selected","importEpoch":s.epoch.to_string(),"virtualGeneration":s.generation.to_string(),
            "readOnly":true,"resendAuthorized":false,"externalWithdrawalAuthorized":false,"settlement":null,
            "transaction":q.transaction,"signedHash":q.signed_hash,"model":q.model,"signer":q.signer,
            "action":kind,"nonce":nonce.to_string(),"source":q.source,"sourceIndex":q.index,
            "parent":q.parent,"accepting":q.accepting,"acceptingDaa":s.daa.to_string(),"committedBy":q.child,
            "acceptedIdRoot":s.accepted_root,"before":row(s.before),"after":row(s.after),
            "assetEffect":self.record.asset_effect,"assetEffectSource":(!self.record.asset_effect.is_null()).then_some("matchedLocalAndSelectedReceipt")}))
    }
}

fn fault(code: DiagnosticCode, retry: RetryClass, message: &str) -> RpcError {
    RpcError::Diagnostic(Box::new(RpcDiagnostic::new(code, retry, message.into())))
}
fn changed() -> RpcError {
    fault(DiagnosticCode::Conflict, RetryClass::Replan, "POSITION receipt changed during review")
}
fn corrupt() -> RpcError {
    fault(DiagnosticCode::Corrupt, RetryClass::AfterRecovery, "POSITION receipt differs from original acceptance")
}
fn missing() -> RpcError {
    fault(DiagnosticCode::NativeUnavailable, RetryClass::AfterStateChange, "POSITION receipt history unavailable")
}

async fn read_snapshot(client: &(impl RpcApi + ?Sized), key: &str, daa: u64, view: &str) -> RpcResult<(Snapshot, Value)> {
    let reply = client.get_palw_fence_schedule(GetPalwFenceScheduleRequest { view: view.into(), key: key.into() }).await?;
    if !reply.available || !reply.found {
        return Err(missing());
    }
    if reply.now_daa != daa { return Err(corrupt()); }
    decode_snapshot(key,view,&reply.view_json)
}

fn decode_snapshot(key: &str, view: &str, raw: &str) -> RpcResult<(Snapshot,Value)> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Answer {
        kind: String,
        key: String,
        observation: String,
        #[serde(rename = "assetEffect")]
        effect: Unique,
    }
    // The bounded v6 answer can include 64 checked fill links as well
    // as the writer set. Retain each earlier envelope's original limit.
    let limit = match view { VIEW => 12288, ORDER_STEPS_VIEW => 512 * 1024, _ => 65536 };
    if raw.len() > limit {
        return Err(corrupt());
    }
    let Unique(mut doc) = serde_json::from_str(raw).map_err(|_| corrupt())?;
    let steps = if view == ORDER_STEPS_VIEW {
        Some(doc.as_object_mut().and_then(|m| m.remove("orderSteps")).ok_or_else(corrupt)?)
    } else { None };
    let refund_row = if steps.is_some() || view == refund::VIEW || view == TARGET_VIEW || view == REFUND_WRITERS_VIEW || view == WINDOW_WRITERS_VIEW {
        Some(doc.as_object_mut().and_then(|m|m.remove("fundedRefund")).ok_or_else(corrupt)?)
    } else { None };
    let rows = if steps.is_some() || view == ORDERED_VIEW || view == refund::VIEW || view == TARGET_VIEW || view == REFUND_WRITERS_VIEW || view == WINDOW_WRITERS_VIEW {
        Some(doc.as_object_mut().and_then(|m| m.remove("orderedWriters")).ok_or_else(corrupt)?)
    } else { None };
    let answer: Answer = serde_json::from_value(doc).map_err(|_| corrupt())?;
    if answer.kind != view || answer.key != key {
        return Err(corrupt());
    }
    let mut effect = match rows {
        Some(rows) => json!({"orderedWriters":rows,"assetEffect":answer.effect.0}),
        None => answer.effect.0,
    };
    if let Some(row) = refund_row { effect["fundedRefund"] = row; }
    if let Some(row) = steps { effect["orderSteps"] = row; }
    Ok((Snapshot::decode(&answer.observation).map_err(|_| corrupt())?, effect))
}

pub(crate) async fn header(client: &(impl RpcApi + ?Sized), block: Hash64) -> RpcResult<(bool, Hash64, crate::RpcHeader)> {
    let raw = client.get_block(block, false).await?;
    let h = kaspa_consensus_core::header::Header::try_from(&raw.header).map_err(|_| corrupt())?;
    let details = raw.verbose_data.ok_or_else(missing)?;
    if raw.header.hash != block || kaspa_consensus_core::hashing::header::hash(&h) != block || details.hash != block
        || (h.version == kaspa_consensus_core::header::GC2_HEADER_VERSION
            && h.gc2_extension.security_parent != details.selected_parent_hash)
    {
        return Err(corrupt());
    }
    Ok((details.is_chain_block, details.selected_parent_hash, raw.header))
}

// A path can span several capped replies. Reject a second removal, a gap,
// a repeated block, or a tip that appeared before the end of the last page.
fn withdrawal_page(
    path: &mut PathPage, seen: &mut std::collections::BTreeSet<Hash64>, page: PathPage, from: Hash64, tip: Hash64,
) -> RpcResult<Hash64> {
    let first = path.removed_chain_block_hashes.is_empty();
    let cursor = page.added_chain_block_hashes.last().copied().ok_or_else(missing)?;
    if seen.len().saturating_add(page.removed_chain_block_hashes.len()).saturating_add(page.added_chain_block_hashes.len()) > 262_144 {
        return Err(missing());
    }
    if !page.accepted_transaction_ids.is_empty()
        || (first && page.removed_chain_block_hashes.first() != Some(&from))
        || (!first && !page.removed_chain_block_hashes.is_empty())
        || page.removed_chain_block_hashes.iter().chain(&page.added_chain_block_hashes)
            .any(|&id| id == Hash64::default() || !seen.insert(id))
        || (cursor != tip && seen.contains(&tip))
    {
        return Err(changed());
    }
    path.removed_chain_block_hashes.extend(page.removed_chain_block_hashes);
    path.added_chain_block_hashes.extend(page.added_chain_block_hashes);
    Ok(cursor)
}

mod history;
mod steps;
mod refund_progress;
pub(crate) use refund_progress::{order_payment,trade_payments};
mod writers;

fn check_branch(q: Query, tip: Hash64, selected: bool) -> RpcResult<()> {
    // A new publication at an identical sink cannot detach an immutable
    // ancestor. Likewise a retreat to the committing child preserves A.
    if !selected && [q.tip, q.child, q.accepting].contains(&tip) {
        return Err(changed());
    }
    Ok(())
}

fn same_snapshot(first: &(Snapshot, Value), last: &(Snapshot, Value), epoch: u64, generation: Option<u64>) -> RpcResult<()> {
    if first.0.epoch != epoch || generation.is_some_and(|g| g != first.0.generation) || first != last {
        return Err(changed());
    }
    Ok(())
}

/// The transport owner also checks connection lifetime and latest-request
/// ordering. A failure never advances the cursor or retains a displayed delta.
pub async fn read_action(client: &(impl RpcApi + ?Sized), pin: &ActionCheckpoint) -> RpcResult<Value> {
    let tip = client.get_sink().await?.sink;
    let genesis = pin.identity().0;
    let publication = PositionPublication::read(client, pin.record.network, genesis, tip).await?;
    // A branch switch may make a previously valid original appear corrupt.
    // Close the publication even on withdrawal, missing data or a failed read.
    let result = read_action_at(client, pin, tip, &publication).await;
    let after = PositionPublication::read(client, pin.record.network, genesis, tip).await?;
    finish_action(result, after == publication, client.get_sink().await?.sink == tip)
}

fn finish_action(result: RpcResult<Value>, same_publication: bool, same_tip: bool) -> RpcResult<Value> {
    if !same_publication || !same_tip {
        return Err(changed());
    }
    result
}

async fn read_action_at(
    client: &(impl RpcApi + ?Sized), pin: &ActionCheckpoint, tip: Hash64, publication: &PositionPublication,
) -> RpcResult<Value> {
    let view = if pin.record.kind == writers::WINDOW_WRITERS_FORMAT { WINDOW_WRITERS_VIEW }
        else if pin.record.kind == writers::REFUND_WRITERS_FORMAT { REFUND_WRITERS_VIEW }
        else if pin.record.kind == writers::TARGET_FORMAT { TARGET_VIEW }
        else if pin.record.funded_refund.is_some() { refund::VIEW }
        else if pin.record.ordered_digest.is_some() { ORDERED_VIEW } else { VIEW };
    let (genesis, params, schedule) = pin.identity();
    let epoch = publication.import_epoch().ok_or_else(missing)?;
    let generation = publication.virtual_generation();
    if view != VIEW && (generation.is_none() || publication.selected_daa().is_none()) {
        return Err(missing());
    }
    if publication.node().params != params.to_string() || publication.node().schedule != schedule.to_string()
    {
        return Err(changed());
    }
    let mut q = Query { tip, ..pin.original };
    let (live, _, sink) = header(client, tip).await?;
    if !live || publication.selected_daa().is_some_and(|daa| daa != sink.daa_score) {
        return Err(changed());
    }
    let (selected, parent, a) = header(client, q.accepting).await?;
    // Even a withdrawal must refer to the *original* acceptance. A
    // different header or parent is evidence of an inconsistent record.
    if (pin.record.ordered_digest.is_some() && a.version != kaspa_consensus_core::header::GC2_HEADER_VERSION)
        || parent != q.parent || a.palw_state_root != pin.record.before_commitment
        || a.daa_score != pin.daa || a.accepted_id_merkle_root != pin.record.accepted_id_root
    {
        return Err(corrupt());
    }
    check_branch(pin.original, tip, selected)?;
    let mut doc = if !selected {
        // A missing block, changed tip, or missing child alone is insufficient
        // evidence that the former acceptance was withdrawn.
        ActionCheckpoint::withdrawal_receipt(client, q.accepting, tip, q.transaction, q.signed_hash, None).await?;
        json!({"kind":view,"network":pin.record.network.to_string(),"genesis":genesis,"tip":tip,
            "status":"previousAcceptanceRemoved","previousAccepting":q.accepting,"transaction":q.transaction,
            "signedHash":q.signed_hash,"importEpoch":epoch.to_string(),"virtualGeneration":generation.map(|g|g.to_string()),"assetEffect":null,"settlement":null,
            "readOnly":true,"resendAuthorized":false,"externalWithdrawalAuthorized":false})
    } else {
        if q.accepting == tip { return Err(missing()); }
        if q.child != tip && tip != pin.original.tip {
            // Follow the selected acceptance itself. The former committing
            // child may have been pruned or detached. It is not the source.
            let page = client.get_virtual_chain_from_block(q.accepting, false, Some(0)).await?;
            if !page.removed_chain_block_hashes.is_empty() || !page.accepted_transaction_ids.is_empty() {
                return Err(changed());
            }
            q.child = page.added_chain_block_hashes.first().copied().ok_or_else(missing)?;
        }
        let (child_selected, accepted, child) = header(client, q.child).await?;
        if !child_selected || accepted != q.accepting {
            return Err(changed());
        }
        if child.palw_state_root != pin.record.after_commitment {
            return Err(corrupt());
        }
        let key = q.encode().map_err(|_| corrupt())?;
        let first = read_snapshot(client, &key, sink.daa_score, view).await?;
        if first.0.epoch != epoch {
            return Err(changed());
        }
        let raw = client.get_block(q.source, true).await?;
        if raw.header.hash != q.source {
            return Err(corrupt());
        }
        let body = Block::try_from(raw).map_err(|_| corrupt())?;
        verify_accepted_body(&body, q.source).map_err(|_| corrupt())?;
        let tx = body.transactions.get(q.index as usize).ok_or_else(corrupt)?;
        if q.order(tx, genesis).map_err(|_| corrupt())? != pin.order
            || body.transactions.iter().filter(|tx| tx.id() == q.transaction).count() != 1
        {
            return Err(corrupt());
        }
        drop(body);
        let last = read_snapshot(client, &key, sink.daa_score, view).await?;
        same_snapshot(&first, &last, epoch, generation)?;
        let mut reopened = pin.reopen_answer(q, first.0, &first.1)?;
        if let Some(obligation) = &pin.record.funded_refund {
            refund_progress::observe(client,q,first.0,sink.daa_score,a.blue_score,obligation,&mut reopened).await?;
        } else if !pin.record.asset_effect["refundSompi"].is_null() {
            reopened["cancelledOrderRefund"]=refund_progress::cancel_payment(client,q,first.0,sink.daa_score,a.blue_score,&pin.record.asset_effect).await?;
        }
        if pin.steps_digest.is_some() {
            if generation.is_some() && publication.selected_daa().is_some() {
                let response = read_snapshot(client, &key, sink.daa_score, ORDER_STEPS_VIEW).await;
                pin.restore_steps(q, first.0, response, &mut reopened)?;
            } else {
                steps::unavailable(&mut reopened, "unobserved");
            }
        }
        reopened
    };
    if !selected && pin.steps_digest.is_some() {
        steps::unavailable(&mut doc, "previousAcceptanceRemoved");
    }
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::network::NetworkType;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    #[test]
    fn stale_publication_discards_success_and_corruption_diagnostics() {
        for (same_view, same_tip) in [(false, true), (true, false), (false, false)] {
            for result in [Ok(json!({"status":"previousAcceptanceRemoved"})), Err(corrupt()), Err(missing())] {
                assert!(matches!(finish_action(result, same_view, same_tip),
                    Err(RpcError::Diagnostic(d)) if d.code == DiagnosticCode::Conflict && d.retry == RetryClass::Replan));
            }
        }
        assert!(matches!(finish_action(Err(corrupt()), true, true),
            Err(RpcError::Diagnostic(d)) if d.code == DiagnosticCode::Corrupt));
        assert_eq!(finish_action(Ok(json!(1)), true, true).unwrap(), json!(1));
    }

    fn fixture() -> (Record, Snapshot) {
        let order = Order {
            genesis: h(1),
            model: h(2),
            bond: None,
            side: Side::Transfer { recipient: h(3), atoms: 9007199254740993, nonce: 7 },
            deadline: 55,
        };
        let q = Query {
            tip: h(12),
            parent: h(5),
            accepting: h(6),
            child: h(7),
            source: h(5),
            index: 1,
            transaction: h(8),
            signed_hash: h(9),
            model: order.model,
            signer: h(4),
        };
        let before = Accounts {
            root: h(10),
            signer_nonce: 7,
            owner_nonce: 7,
            balance: 9007199254740995,
            recipient: Some(0),
            allowance: 0,
        };
        let after = Accounts {
            root: h(11),
            signer_nonce: 8,
            owner_nonce: 8,
            balance: 2,
            recipient: Some(9007199254740993),
            allowance: 0,
        };
        let snapshot = Snapshot { epoch: 1, generation: u64::MAX, daa: 49, accepted_root: h(13), before, after };
        let record = Record {
            kind: FORMAT.into(),
            network: NetworkId::new(NetworkType::Mainnet),
            genesis: order.genesis,
            consensus_params_id: Hash::from_u64_word(14),
            consensus_schedule_id: Hash::from_u64_word(15),
            query: q.encode().unwrap(),
            order: hex::encode(order.payload()),
            before_account: before.encode().unwrap(),
            after_account: after.encode().unwrap(),
            before_commitment: h(16),
            after_commitment: h(17),
            before_root: before.root,
            after_root: after.root,
            accepted_id_root: snapshot.accepted_root,
            accepting_daa: "49".into(),
            ordered_digest: None,
            funded_refund: None,
            asset_effect: json!({"version":1,"kind":"transfer","source":q.source,"sourceIndex":1,"model":q.model,"nonce":"7",
                "signer":q.signer,"transaction":q.transaction,"signedHash":q.signed_hash,"accepting":q.accepting,"committedBy":q.child,
                "beforeRoot":before.root,"afterRoot":after.root,"effectiveAtoms":"9007199254740993","orderId":null,"cancelledOrderId":null,
                "reservedAtoms":null,"reservedSompi":null,"releasedAtoms":null,"refundSompi":null,"allowanceBeforeAtoms":null,
                "allowanceAfterAtoms":null,"heldAtoms":null,"heldSompi":null,"filledAtoms":null,"priceImprovementSompi":null}),
        };
        (record, snapshot)
    }
    fn parse(record: &Record) -> io::Result<ActionCheckpoint> {
        ActionCheckpoint::parse(&serde_json::to_string(record)?, record.network, h(8))
    }
    fn cancellation_steps() -> (ActionCheckpoint, Snapshot, Value) {
        let (mut record, mut cut) = fixture();
        let q = Query::decode(&record.query).unwrap();
        let order = Order { genesis: record.genesis, model: q.model, bond: None, deadline: 55,
            side: Side::Cancel { target: h(21), period: 1, nonce: 7 } };
        record.order = hex::encode(order.payload());
        cut.before.recipient = None;
        cut.after.recipient = None;
        cut.before.balance = 2;
        cut.after.balance = 9007199254740995;
        record.before_account = cut.before.encode().unwrap();
        record.after_account = cut.after.encode().unwrap();
        record.asset_effect["kind"] = json!("cancel");
        record.asset_effect["effectiveAtoms"] = Value::Null;
        record.asset_effect["releasedAtoms"] = json!("9007199254740993");
        record.asset_effect["cancelledOrderId"] = json!(h(21));
        let pin = ActionCheckpoint::parse(&json!(record).to_string(), record.network, q.transaction).unwrap();
        let steps = json!({"version":1,"kind":"cancel","settlement":"provisional",
            "sourceAction":{"source":q.source,"sourceIndex":q.index,"transaction":q.transaction,"rank":0,"priorityCancel":true},
            "signedHash":q.signed_hash,"parent":q.parent,"accepting":q.accepting,"committedBy":q.child,
            "beforeRoot":cut.before.root,"afterRoot":cut.after.root,"daa":"49","model":q.model,"signer":q.signer,"nonce":"7",
            "events":[{"kind":"release","order":h(21),"openingHere":null,"atoms":"9007199254740993","sompi":null,"refundKey":null}]});
        (pin, cut, json!({"assetEffect":record.asset_effect,"orderedWriters":null,"fundedRefund":null,"orderSteps":steps}))
    }

    fn cancellation_writers(q: Query) -> Value {
        json!([{"transaction":q.transaction,"source":q.source,"sourceIndex":q.index,"rank":0,
            "priorityCancel":true,"nonce":"7","applied":true},
            {"transaction":h(29),"source":h(30),"sourceIndex":2,"rank":1,
                "priorityCancel":false,"nonce":"6","applied":false}])
    }

    #[test]
    fn steps_keep_the_local_writer_sequence_even_when_the_legacy_action_also_matches() {
        let (base, cut, mut answer) = cancellation_steps();
        let q = base.original;
        let network = base.record.network;
        let writers = cancellation_writers(q);
        let ordered = base.with_ordered_rows(&writers).unwrap();
        let pin = ActionCheckpoint::parse(&ordered, network, q.transaction).unwrap();
        assert!(pin.pin_steps(&answer["orderSteps"], cut, &answer).is_err());
        answer["orderedWriters"] = writers;
        let raw = pin.pin_steps(&answer["orderSteps"], cut, &answer).unwrap();
        let restored = ActionCheckpoint::parse(&raw, network, q.transaction).unwrap();
        let mut doc = restored.reopen_answer(q, cut, &answer).unwrap();
        restored.restore_steps(q, cut, Ok((cut, answer.clone())), &mut doc).unwrap();
        assert_eq!(doc["nonceConsumedByOriginal"], true);
        assert_eq!(doc["orderStepsStatus"], "matched");
        answer["orderedWriters"][0]["priorityCancel"] = json!(false);
        assert!(restored.restore_steps(q, cut, Ok((cut, answer)), &mut doc).is_err());
    }

    #[test]
    fn steps_legacy_action_checks_but_never_imports_remote_writers() {
        let (base, cut, mut answer) = cancellation_steps();
        let q = base.original;
        let raw = base.pin_steps(&answer["orderSteps"], cut, &answer).unwrap();
        let pin = ActionCheckpoint::parse(&raw, base.record.network, q.transaction).unwrap();
        let mut doc = pin.reopened(q, cut, &answer["assetEffect"]).unwrap();
        answer["orderedWriters"] = cancellation_writers(q);
        pin.restore_steps(q, cut, Ok((cut, answer.clone())), &mut doc).unwrap();
        assert_eq!(doc["orderStepsStatus"], "matched");
        assert!(doc.get("orderedWriters").is_none() && doc.get("nonceConsumedByOriginal").is_none());
        // Both priority values yield a valid writer sequence. Only one
        // agrees with the authenticated location of the cancellation.
        let mut wrong_slot = answer.clone();
        wrong_slot["orderedWriters"][0]["priorityCancel"] = json!(false);
        assert!(pin.review_rows_at(q.child, &wrong_slot["orderedWriters"]).unwrap().1);
        assert!(pin.restore_steps(q, cut, Ok((cut, wrong_slot)), &mut doc).is_err());
        answer["orderSteps"] = Value::Null;
        answer["orderedWriters"][0]["applied"] = json!(false);
        assert!(pin.restore_steps(q, cut, Ok((cut, answer)), &mut doc).is_err());
    }

    #[test]
    fn steps_missing_siblings_clear_only_the_supplement_and_cannot_mask_changes() {
        let (base, cut, mut answer) = cancellation_steps();
        let q = base.original;
        let network = base.record.network;
        answer["orderedWriters"] = cancellation_writers(q);
        let ordinary = base.with_ordered_rows(&answer["orderedWriters"]).unwrap();
        let ordered = ActionCheckpoint::parse(&ordinary, network, q.transaction).unwrap();
        let raw = ordered.pin_steps(&answer["orderSteps"], cut, &answer).unwrap();
        let pin = ActionCheckpoint::parse(&raw, network, q.transaction).unwrap();
        let current = Query { tip:h(42), child:h(41), ..q };
        answer["orderSteps"]["committedBy"] = json!(current.child);
        answer["assetEffect"]["committedBy"] = json!(current.child);
        let mut doc = pin.reopen_answer(current, cut, &answer).unwrap();
        for (absent, changed, value) in [
            ("orderedWriters", "/orderSteps/events/0/atoms", json!("9007199254740994")),
            ("orderedWriters", "/assetEffect/releasedAtoms", json!("1")),
            ("assetEffect", "/orderedWriters/1/transaction", json!(h(19))),
            ("orderSteps", "/orderedWriters/0/applied", json!(false)),
        ] {
            pin.restore_steps(current, cut, Ok((cut, answer.clone())), &mut doc).unwrap();
            assert_eq!(doc["orderStepsStatus"], "matched");
            let mut partial = answer.clone();
            partial[absent] = Value::Null;
            pin.restore_steps(current, cut, Ok((cut, partial.clone())), &mut doc).unwrap();
            assert_eq!(doc["orderStepsStatus"], "unobserved");
            assert!(doc["orderSteps"].is_null());
            assert_eq!(doc["assetEffect"], answer["assetEffect"]);
            assert_eq!(doc["orderedWriters"], answer["orderedWriters"]);
            *partial.pointer_mut(changed).unwrap() = value;
            assert!(pin.restore_steps(current, cut, Ok((cut, partial)), &mut doc).is_err(), "{changed}");
        }
        // A new child may commit the same state. It cannot also be one
        // of the sources accepted by its own parent.
        let looped = Query { child:h(30), ..current };
        answer["orderSteps"]["committedBy"] = json!(looped.child);
        answer["assetEffect"]["committedBy"] = json!(looped.child);
        assert!(pin.reopen_answer(looped, cut, &answer).is_err());
        assert!(pin.restore_steps(looped, cut, Ok((cut, answer)), &mut doc).is_err());
    }

    #[test]
    fn steps_pin_preserves_exact_release_and_allows_only_a_verified_new_child() {
        let (base, cut, mut answer) = cancellation_steps();
        let q = base.original;
        let raw = base.pin_steps(&answer["orderSteps"], cut, &answer).unwrap();
        let pin = ActionCheckpoint::parse(&raw, base.record.network, q.transaction).unwrap();
        assert_eq!(raw, base.pin_steps(&answer["orderSteps"], cut, &answer).unwrap());
        let current = Query { tip: h(22), child: h(23), ..q };
        assert!(pin.reopened(current, cut, &answer["assetEffect"]).is_err());
        answer["assetEffect"]["committedBy"] = json!(current.child);
        let mut doc = pin.reopened(current, cut, &answer["assetEffect"]).unwrap();
        assert!(pin.restore_steps(current, cut, Ok((cut, answer.clone())), &mut doc).is_err());
        answer["orderSteps"]["committedBy"] = json!(current.child);
        pin.restore_steps(current, cut, Ok((cut, answer.clone())), &mut doc).unwrap();
        assert_eq!(doc["orderStepsStatus"], "matched");
        assert_eq!(doc["orderSteps"]["events"][0]["atoms"], "9007199254740993");
        assert_eq!(doc["orderSteps"]["committedBy"], json!(current.child));
        assert_eq!(doc["previousCommittingChild"], json!(q.child));
        for (path, bad) in [
            ("/orderSteps/events/0/atoms", json!("9007199254740992")), ("/orderSteps/events/0/order", json!(h(19))),
            ("/orderSteps/sourceAction/rank", json!(1)), ("/orderSteps/sourceAction/sourceIndex", json!(4)),
            ("/orderSteps/signedHash", json!(h(24))), ("/orderSteps/settlement", json!("credited")),
            ("/assetEffect/releasedAtoms", json!("0")), ("/fundedRefund", json!({})),
        ] {
            let mut changed = answer.clone();
            *changed.pointer_mut(path).unwrap() = bad;
            assert!(pin.restore_steps(current, cut, Ok((cut, changed)), &mut doc).is_err(), "{path}");
        }
    }

    #[test]
    fn steps_pin_never_promotes_an_unmatched_legacy_or_missing_transcript() {
        let (base, cut, mut answer) = cancellation_steps();
        let q = base.original;
        let mut doc = base.reopened(q, cut, &answer["assetEffect"]).unwrap();
        assert!(doc.get("orderSteps").is_none());
        assert!(base.restore_steps(q, cut, Ok((cut, answer.clone())), &mut doc).is_err());
        let mut wrong = answer["orderSteps"].clone();
        wrong["events"][0]["order"] = json!(h(30));
        assert!(base.pin_steps(&wrong, cut, &answer).is_err());
        let raw = base.pin_steps(&answer["orderSteps"], cut, &answer).unwrap();
        let pin = ActionCheckpoint::parse(&raw, base.record.network, q.transaction).unwrap();
        for (field, value) in [("stepsDigest", Value::Null), ("extra", json!(0)), ("stepsDigest", json!(Hash64::default()))] {
            let mut bad: Value = serde_json::from_str(&raw).unwrap();
            bad[field] = value;
            assert!(ActionCheckpoint::parse(&bad.to_string(), base.record.network, q.transaction).is_err());
        }
        let changed_cut = Snapshot { generation: 0, ..cut };
        assert!(pin.restore_steps(q, cut, Ok((changed_cut, answer.clone())), &mut doc).is_err());
        assert!(pin.restore_steps(q, cut, Err(changed()), &mut doc).is_err());
        assert!(pin.restore_steps(q, cut, Err(corrupt()), &mut doc).is_err());
        pin.restore_steps(q, cut, Ok((cut, answer.clone())), &mut doc).unwrap();
        for failure in [changed(), corrupt(), RpcError::General("unexpected error".into())] {
            assert!(ActionCheckpoint::order_steps_absence(&failure).is_none());
        }
        for (error, reason) in [(missing(), "historyUnavailable"),
            (fault(DiagnosticCode::NotFinalized, RetryClass::AfterStateChange, "pending"), "notFinalized"),
            (fault(DiagnosticCode::OutsideWindow, RetryClass::AfterRecovery, "outside"), "outsideWindow"),
            (RpcError::General(format!("unknown view '{ORDER_STEPS_VIEW}' (fence-schedule, ...)")), "unsupported")]
        {
            pin.restore_steps(q, cut, Err(error), &mut doc).unwrap();
            assert_eq!(doc["orderStepsStatus"], reason);
            assert_eq!(doc.get("orderSteps"), Some(&Value::Null));
            assert_eq!(doc["assetEffect"], answer["assetEffect"]);
        }
        answer["orderSteps"] = Value::Null;
        pin.restore_steps(q, cut, Ok((cut, answer)), &mut doc).unwrap();
        assert_eq!(doc["orderStepsStatus"], "unobserved");
        assert!(doc["orderSteps"].is_null());
    }

    #[test]
    fn order_steps_use_their_own_envelope_and_cannot_downgrade() {
        let (record, snapshot) = fixture();
        let mut wire = json!({"kind":ORDER_STEPS_VIEW,"key":record.query,"observation":snapshot.encode().unwrap(),
            "assetEffect":null,"orderedWriters":null,"fundedRefund":null,"orderSteps":{"version":1}});
        let (_, response) = decode_snapshot(&record.query, ORDER_STEPS_VIEW, &wire.to_string()).unwrap();
        assert_eq!(response["orderSteps"]["version"], 1);
        wire["kind"] = json!(WINDOW_WRITERS_VIEW);
        assert!(decode_snapshot(&record.query, WINDOW_WRITERS_VIEW, &wire.to_string()).is_err());
        wire["kind"] = json!(ORDER_STEPS_VIEW);
        wire.as_object_mut().unwrap().remove("orderSteps");
        assert!(decode_snapshot(&record.query, ORDER_STEPS_VIEW, &wire.to_string()).is_err());
    }

    #[test]
    fn receipt_wire_does_not_downgrade_or_mix_publications() {
        let (record, s) = fixture();
        let mut reply = json!({"kind":VIEW,"key":record.query,"observation":s.encode().unwrap(),"assetEffect":record.asset_effect});
        let decode = |v: &str, doc:&Value| decode_snapshot(&record.query,v,&doc.to_string());
        assert_eq!(decode(VIEW,&reply).unwrap(), (s,record.asset_effect.clone()));
        assert!(decode(ORDERED_VIEW,&reply).is_err());
        reply["orderedWriters"] = json!([{"nonce":"1"}]);
        assert!(decode(VIEW,&reply).is_err());
        reply["kind"] = json!(ORDERED_VIEW);
        let first = decode(ORDERED_VIEW,&reply).unwrap();
        reply["orderedWriters"][0]["nonce"] = json!("2");
        let changed = decode(ORDERED_VIEW,&reply).unwrap();
        assert!(same_snapshot(&first,&changed,s.epoch,Some(s.generation)).is_err());
        let repeated = reply.to_string().replacen('{', "{\"orderedWriters\":[],", 1);
        assert!(decode_snapshot(&record.query,ORDERED_VIEW,&repeated).is_err());
    }

    #[test]
    fn refund_pin_reopens_only_the_original_obligation_at_the_selected_root() {
        let (mut record, mut snapshot) = fixture();
        let q = Query::decode(&record.query).unwrap();
        let order = Order { genesis:record.genesis,model:q.model,bond:None,deadline:48,
            side:Side::Limit {buy:true,period:1,lots:5,tick:20,max_fee:90,expires_ms:1,nonce:7} };
        record.order = hex::encode(order.payload());
        snapshot.before.recipient = None;
        snapshot.after = Accounts {root:snapshot.after.root,..snapshot.before};
        record.before_account = snapshot.before.encode().unwrap();
        record.after_account = snapshot.after.encode().unwrap();
        record.asset_effect = Value::Null;
        record.kind = refund::FORMAT.into();
        let row = json!({"lots":"5","tick":"20","sompi":"10000","stage":"deferred","recipient":q.signer,
            "transaction":q.transaction,"root":snapshot.after.root,"accepting":q.accepting,
            "payoutKey":kaspa_consensus_core::palw_state_v2::palw_model_refund_payout_key_v1(&q.transaction)});
        record.funded_refund = Some(row.clone());
        let pin = parse(&record).unwrap();
        let wire = json!({"kind":refund::VIEW,"key":record.query,"observation":snapshot.encode().unwrap(),
            "assetEffect":null,"orderedWriters":null,"fundedRefund":row});
        let (s,mut answer) = decode_snapshot(&record.query,refund::VIEW,&wire.to_string()).unwrap();
        let doc = pin.reopen_answer(q,s,&answer).unwrap();
        assert_eq!(doc["fundedRefund"],row);
        assert_eq!(doc["nonceConsumedByOriginal"],false);
        assert!(doc["assetEffect"].is_null() && doc["settlement"].is_null());
        let mut extra = answer.clone();
        extra["orderedWriters"] = json!([
            {"transaction":h(8),"source":h(5),"sourceIndex":1,"rank":0,"nonce":"7","priorityCancel":false,"applied":false},
            {"transaction":h(19),"source":h(5),"sourceIndex":2,"rank":0,"nonce":"7","priorityCancel":false,"applied":false}
        ]);
        let checked = pin.reopen_answer(q,s,&extra).unwrap();
        assert!(checked.get("orderedWriters").is_none());
        extra["orderedWriters"][0]["applied"] = json!(true);
        assert!(pin.reopen_answer(q,s,&extra).is_err());
        answer["fundedRefund"]["stage"]=json!("coinbaseQueue");
        assert!(pin.reopen_answer(q,s,&answer).is_err());
        answer["fundedRefund"]=Value::Null;
        assert!(pin.reopen_answer(q,s,&answer).is_err());
        let mut bad = row.clone();
        bad["recipient"] = json!(h(51));
        record.funded_refund = Some(bad);
        assert!(parse(&record).is_err());
        record.funded_refund = Some(row);
        snapshot.after.signer_nonce = 8;
        snapshot.after.owner_nonce = 8;
        record.after_account = snapshot.after.encode().unwrap();
        assert!(parse(&record).is_err());

        // Inside the interval, require the same ordered proof of which
        // competing original used nonce 7. The refund row alone also
        // occurs when a successful bid is cancelled in this block.
        extra["orderedWriters"][0]["applied"] = json!(false);
        extra["orderedWriters"][1]["applied"] = json!(true);
        extra["orderedWriters"][1]["orderRecord"] = json!({"kind":"limit","orderId":h(19)});
        record.kind = FORMAT.into();
        let refund_row = record.funded_refund.take();
        let ordered = parse(&record).unwrap().with_ordered_rows(&extra["orderedWriters"]).unwrap();
        let mut retained: Record = serde_json::from_str(&ordered).unwrap();
        retained.kind = refund::FORMAT.into();
        retained.funded_refund = refund_row;
        let combined = parse(&retained).unwrap();
        let accepted = combined.reopen_answer(q,snapshot,&extra).unwrap();
        assert_eq!(accepted["nonceConsumedByOriginal"], false);
        assert_eq!(accepted["fundedRefund"], extra["fundedRefund"]);
        assert_eq!(accepted["orderedWriters"], extra["orderedWriters"]);
        extra["orderedWriters"][1]["sourceIndex"] = json!(3);
        assert!(combined.reopen_answer(q,snapshot,&extra).is_err());
        extra["orderedWriters"] = Value::Null;
        assert!(combined.reopen_answer(q,snapshot,&extra).is_err());
    }

    #[test]
    fn retained_order_record_is_part_of_the_original_writer_digest() {
        let (mut record, s) = fixture();
        record.asset_effect = Value::Null;
        let rows = json!([
            {"transaction":h(8),"source":h(5),"sourceIndex":1,"rank":0,"nonce":"7","priorityCancel":false,"applied":false},
            {"transaction":h(19),"source":h(5),"sourceIndex":2,"rank":0,"nonce":"7","priorityCancel":false,"applied":true,
             "orderRecord":{"kind":"cancel","orderId":h(88)}}
        ]);
        let raw = parse(&record).unwrap().with_ordered_rows(&rows).unwrap();
        let pin = ActionCheckpoint::parse(&raw, record.network, h(8)).unwrap();
        let mut reply = json!({"orderedWriters":rows,"assetEffect":null});
        let view = pin.reopen_answer(pin.original,s,&reply).unwrap();
        assert_eq!(view["nonceConsumedByOriginal"],false);
        assert!(view["assetEffect"].is_null());
        reply["orderedWriters"][1]["orderRecord"]["orderId"] = json!(h(89));
        assert!(pin.reopen_answer(pin.original,s,&reply).is_err());
        reply["orderedWriters"][1].as_object_mut().unwrap().remove("orderRecord");
        assert!(pin.reopen_answer(pin.original,s,&reply).is_err());
        reply["orderedWriters"][0]["orderRecord"] = json!({"kind":"limit","orderId":h(8)});
        reply["orderedWriters"][0]["applied"] = json!(true);
        reply["orderedWriters"][1]["applied"] = json!(false);
        assert!(parse(&record).unwrap().with_ordered_rows(&reply["orderedWriters"]).is_err());
    }

    #[test]
    fn target_pin_preserves_unrelated_ties_and_rechecks_the_exact_refund() {
        let (mut record, mut snapshot) = fixture();
        let q = Query::decode(&record.query).unwrap();
        let bid = Order { genesis:record.genesis, model:q.model, bond:None, deadline:55,
            side:Side::Limit {buy:true,period:1,lots:5,tick:20,max_fee:90,expires_ms:1,nonce:7} };
        record.order = hex::encode(bid.payload());
        snapshot.before.recipient = None;
        snapshot.after = Accounts {root:snapshot.after.root, signer_nonce:9, owner_nonce:9, ..snapshot.before};
        record.before_account = snapshot.before.encode().unwrap();
        record.after_account = snapshot.after.encode().unwrap();
        record.asset_effect = Value::Null;
        let due = json!({"lots":"5","tick":"20","sompi":"10000","stage":"coinbaseQueue","recipient":q.signer,
            "transaction":q.transaction,"root":snapshot.after.root,"accepting":q.accepting,
            "payoutKey":kaspa_consensus_core::palw_state_v2::palw_model_refund_payout_key_v1(&q.transaction)});
        let writer = |tx, index, nonce, applied:Value| json!({"transaction":h(tx),"source":q.source,"sourceIndex":index,
            "rank":0,"priorityCancel":false,"nonce":nonce,"applied":applied});
        let mut rows = json!([writer(8,1,"7",json!(false)), writer(19,2,"7",json!(true)),
            writer(20,3,"8",Value::Null), writer(21,4,"8",Value::Null), writer(22,5,"8",Value::Null)]);
        rows[1]["orderRecord"] = json!({"kind":"limit","orderId":h(19)});
        let mut draft = parse(&record).unwrap();
        draft.record.funded_refund = Some(due.clone());
        let raw = draft.with_ordered_rows(&rows).unwrap();
        let pin = ActionCheckpoint::parse(&raw, record.network, q.transaction).unwrap();
        assert_eq!(pin.record.kind, writers::TARGET_FORMAT);
        let wire = json!({"kind":TARGET_VIEW,"key":record.query,"observation":snapshot.encode().unwrap(),
            "assetEffect":null,"orderedWriters":rows,"fundedRefund":due}).to_string();
        assert!(decode_snapshot(&record.query,ORDERED_VIEW,&wire).is_err());
        let (cut,answer) = decode_snapshot(&record.query,TARGET_VIEW,&wire).unwrap();
        let reopened = pin.reopen_answer(q,cut,&answer).unwrap();
        assert_eq!(reopened["nonceConsumedByOriginal"],false);
        assert_eq!(reopened["kind"],TARGET_VIEW);
        assert_eq!(reopened["fundedRefund"],due);
        assert_eq!(reopened["orderedWriters"],rows);
        for (path,value) in [("/orderedWriters/3/applied",json!(false)),("/orderedWriters/3/transaction",json!(h(88))),
            ("/orderedWriters/0/applied",Value::Null),("/fundedRefund/sompi",json!("1"))] {
            let mut wrong=answer.clone();
            *wrong.pointer_mut(path).unwrap()=value;
            assert!(pin.reopen_answer(q,cut,&wrong).is_err());
        }
        // A refund for the target itself can disambiguate it without
        // identifying the writers of the next nonce.
        let mut excluded = rows.clone();
        excluded[1].as_object_mut().unwrap().remove("orderRecord");
        excluded[0]["refundRecord"] = json!({"stage":"coinbaseQueue","lots":"5","tick":"20","sompi":"10000"});
        let mut draft = parse(&record).unwrap();
        assert!(parse(&record).unwrap().with_ordered_rows(&excluded).is_err());
        draft.record.funded_refund = Some(due.clone());
        let raw = draft.with_ordered_rows(&excluded).unwrap();
        let recovered = ActionCheckpoint::parse(&raw, record.network, q.transaction).unwrap();
        let mut latest = json!({"orderedWriters":excluded,"fundedRefund":due,"assetEffect":null});
        let doc = recovered.reopen_answer(q, cut, &latest).unwrap();
        assert_eq!(doc["nonceConsumedByOriginal"], false);
        assert_eq!(doc["fundedRefund"], due);
        assert!(doc["orderedWriters"][2]["applied"].is_null());
        latest["orderedWriters"][0]["refundRecord"]["stage"] = json!("deferred");
        assert!(recovered.reopen_answer(q, cut, &latest).is_err());
        rows[2].as_object_mut().unwrap().remove("applied");
        assert!(parse(&record).unwrap().with_ordered_rows(&rows).is_err());
    }

    #[test]
    fn window_pin_binds_accepting_daa_and_rejects_legacy_or_rewritten_exclusions() {
        let (record, snapshot) = fixture();
        let rows = json!([
            {"transaction":h(8),"source":h(5),"sourceIndex":1,"rank":0,"priorityCancel":false,"nonce":"7","applied":true},
            {"transaction":h(20),"source":h(5),"sourceIndex":2,"rank":0,"priorityCancel":false,"nonce":"7","applied":false,
                "windowRecord":{"kind":"approve","deadline":"4050","reason":"too-long"}},
            {"transaction":h(21),"source":h(5),"sourceIndex":3,"rank":0,"priorityCancel":false,"nonce":"7","applied":false,
                "refundRecord":{"lots":"5","tick":"20","sompi":"10000","stage":"deferred"}}
        ]);
        let raw = parse(&record).unwrap().with_ordered_rows(&rows).unwrap();
        let pin = ActionCheckpoint::parse(&raw, record.network, h(8)).unwrap();
        assert_eq!(pin.record.kind, writers::WINDOW_WRITERS_FORMAT);
        let wire = json!({"kind":WINDOW_WRITERS_VIEW,"key":record.query,"observation":snapshot.encode().unwrap(),
            "assetEffect":record.asset_effect,"orderedWriters":rows,"fundedRefund":null}).to_string();
        assert!(decode_snapshot(&record.query, REFUND_WRITERS_VIEW, &wire).is_err());
        let (cut, answer) = decode_snapshot(&record.query, WINDOW_WRITERS_VIEW, &wire).unwrap();
        let doc = pin.reopen_answer(pin.original, cut, &answer).unwrap();
        assert_eq!(doc["kind"],WINDOW_WRITERS_VIEW);
        assert_eq!(doc["nonceConsumedByOriginal"],true);
        assert!(doc["fundedRefund"].is_null());
        for (path, value) in [
            ("/orderedWriters/1/windowRecord/deadline",json!("4049")),
            ("/orderedWriters/1/windowRecord/deadline",json!("4051")),
            ("/orderedWriters/1/windowRecord/deadline",json!("04050")),
            ("/orderedWriters/1/windowRecord/kind",json!("limit")),
            ("/orderedWriters/1/windowRecord/reason",json!("expired")),
            ("/orderedWriters/1/applied",Value::Null), ("/orderedWriters/1/priorityCancel",json!(true)),
            ("/orderedWriters/2/refundRecord/stage",json!("coinbaseQueue")),
        ] {
            let mut wrong = answer.clone();
            *wrong.pointer_mut(path).unwrap() = value;
            assert!(pin.reopen_answer(pin.original, cut, &wrong).is_err(), "{path}");
        }
        let mut wrong = rows.clone();
        wrong[1]["refundRecord"] = rows[2]["refundRecord"].clone();
        assert!(parse(&record).unwrap().with_ordered_rows(&wrong).is_err());
        let mut old = ActionCheckpoint::parse(&raw, record.network, h(8)).unwrap();
        old.record.kind = writers::REFUND_WRITERS_FORMAT.into();
        assert!(old.reopen_answer(old.original, cut, &answer).is_err());
        assert_eq!(skipped_window("transferFrom", u64::MAX, u64::MAX), None);
        assert_eq!(skipped_window("cancel", u64::MAX, u64::MAX - 1), Some("expired"));
        assert_eq!(skipped_window("replace", 0, u64::MAX), None);
    }

    #[test]
    fn funded_writer_pin_requires_the_same_refund_and_surviving_movement_after_restart() {
        let (record, snapshot) = fixture();
        let marker = json!({"lots":"5","tick":"20","sompi":"10000","stage":"deferred"});
        let rows = json!([
            {"transaction":h(8),"source":h(5),"sourceIndex":1,"rank":0,"priorityCancel":false,"nonce":"7","applied":true},
            {"transaction":h(20),"source":h(5),"sourceIndex":2,"rank":0,"priorityCancel":false,"nonce":"7","applied":false,
                "refundRecord":marker}
        ]);
        let raw = parse(&record).unwrap().with_ordered_rows(&rows).unwrap();
        let pin = ActionCheckpoint::parse(&raw, record.network, h(8)).unwrap();
        assert_eq!(pin.record.kind, writers::REFUND_WRITERS_FORMAT);
        let wire = json!({"kind":REFUND_WRITERS_VIEW,"key":record.query,"observation":snapshot.encode().unwrap(),
            "assetEffect":record.asset_effect,"orderedWriters":rows,"fundedRefund":null}).to_string();
        assert!(decode_snapshot(&record.query, TARGET_VIEW, &wire).is_err());
        let (cut, answer) = decode_snapshot(&record.query, REFUND_WRITERS_VIEW, &wire).unwrap();
        let doc = pin.reopen_answer(pin.original, cut, &answer).unwrap();
        assert_eq!(doc["kind"], REFUND_WRITERS_VIEW);
        assert_eq!(doc["nonceConsumedByOriginal"], true);
        assert_eq!(doc["assetEffect"], record.asset_effect);
        assert!(doc["fundedRefund"].is_null());
        for (path, value) in [("/orderedWriters/1/refundRecord/stage",json!("coinbaseQueue")),
            ("/orderedWriters/1/refundRecord/lots",json!("05")), ("/orderedWriters/1/refundRecord/sompi",json!("10001")),
            ("/orderedWriters/1/refundRecord",Value::Null), ("/orderedWriters/1/transaction",json!(h(23))),
            ("/orderedWriters/1/applied",json!(true)), ("/orderedWriters/0/applied",json!(false)),
            ("/fundedRefund",marker), ("/assetEffect",Value::Null)]
        {
            let mut wrong = answer.clone();
            *wrong.pointer_mut(path).unwrap() = value;
            assert!(pin.reopen_answer(pin.original, cut, &wrong).is_err(), "{path}");
        }
        let mut reduced = answer;
        reduced["orderedWriters"][1].as_object_mut().unwrap().remove("refundRecord");
        assert!(pin.reopen_answer(pin.original, cut, &reduced).is_err());
    }

    #[test]
    fn mandatory_movement_keeps_its_effect_and_unknown_neighbors_on_reopen() {
        let (mut record, mut snapshot) = fixture();
        snapshot.after.signer_nonce = 9;
        snapshot.after.owner_nonce = 9;
        record.after_account = snapshot.after.encode().unwrap();
        let rows = json!([
            {"transaction":h(8),"source":h(5),"sourceIndex":1,"rank":0,"priorityCancel":false,"nonce":"7","applied":true},
            {"transaction":h(20),"source":h(5),"sourceIndex":2,"rank":0,"priorityCancel":false,"nonce":"8","applied":null},
            {"transaction":h(21),"source":h(5),"sourceIndex":3,"rank":0,"priorityCancel":false,"nonce":"8","applied":null}
        ]);
        let raw = parse(&record).unwrap().with_ordered_rows(&rows).unwrap();
        let pin = ActionCheckpoint::parse(&raw, record.network, h(8)).unwrap();
        let answer = json!({"orderedWriters":rows,"assetEffect":record.asset_effect,"fundedRefund":null});
        let doc = pin.reopen_answer(pin.original,snapshot,&answer).unwrap();
        assert_eq!(doc["kind"],TARGET_VIEW);
        assert_eq!(doc["nonceConsumedByOriginal"],true);
        assert_eq!(doc["assetEffect"]["effectiveAtoms"],"9007199254740993");
        for (path, value) in [("/orderedWriters/1/applied",json!(true)),("/orderedWriters/2/transaction",json!(h(22))),
            ("/assetEffect/effectiveAtoms",json!("9007199254740992"))] {
            let mut changed = answer.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(pin.reopen_answer(pin.original,snapshot,&changed).is_err());
        }
    }

    #[test]
    fn ordered_wallet_receipt_requires_the_exact_local_sequence_after_reopen() {
        let (mut record, s) = fixture();
        let writer = |tx, slot, nonce, applied| json!({"transaction":h(tx),"source":h(5),"sourceIndex":slot,"rank":0,
            "priorityCancel":false,"nonce":nonce,"applied":applied});
        let rows = json!([writer(8,1,"7",true),writer(9,2,"6",false)]);
        let old = serde_json::to_value(&record).unwrap();
        assert!(old.get("orderedDigest").is_none());
        let raw = parse(&record).unwrap().with_ordered_rows(&rows).unwrap();
        let pin = ActionCheckpoint::parse(&raw, record.network, h(8)).unwrap();
        let mut answer = json!({"assetEffect":record.asset_effect,"orderedWriters":rows});
        let matched = pin.reopen_answer(pin.original,s,&answer).unwrap();
        assert_eq!(matched["kind"],ORDERED_VIEW);
        assert_eq!(matched["nonceConsumedByOriginal"],true);
        assert_eq!(matched["orderedWriters"],rows);
        assert_eq!(matched["assetEffect"]["effectiveAtoms"],"9007199254740993");
        let mut changed = answer.clone();
        changed["orderedWriters"][1]["transaction"] = json!(h(22));
        assert!(pin.reopen_answer(pin.original,s,&changed).is_err());
        assert!(pin.reopen_answer(pin.original,s,&record.asset_effect).is_err());
        answer["orderedWriters"][1]["nonce"] = json!("7");
        assert!(parse(&record).unwrap().with_ordered_rows(&answer["orderedWriters"]).is_err());
        answer["orderedWriters"] = json!([writer(8,1,"7",false),writer(9,2,"6",false)]);
        assert!(parse(&record).unwrap().with_ordered_rows(&answer["orderedWriters"]).is_err());
        record.asset_effect = Value::Null;
        let skipped = Snapshot { after:s.before, ..s };
        record.after_account = skipped.after.encode().unwrap();
        record.after_root = skipped.after.root;
        answer["assetEffect"] = Value::Null;
        let raw = parse(&record).unwrap().with_ordered_rows(&answer["orderedWriters"]).unwrap();
        let pin = ActionCheckpoint::parse(&raw, record.network, h(8)).unwrap();
        let view = pin.reopen_answer(pin.original,skipped,&answer).unwrap();
        assert_eq!(view["nonceConsumedByOriginal"],false);
        assert!(view["assetEffect"].is_null());
        answer["assetEffect"] = old["assetEffect"].clone();
        assert!(pin.reopen_answer(pin.original,skipped,&answer).is_err());
    }

    #[test]
    fn a_new_committing_child_preserves_the_exact_acceptance_and_original_pin() {
        let (mut record, s) = fixture();
        let pin = parse(&record).unwrap();
        let q = Query { tip:h(34), child:h(33), ..pin.original };
        let mut effect = record.asset_effect.clone();
        effect["committedBy"] = json!(q.child);
        let view = pin.reopened(q, s, &effect).unwrap();
        assert_eq!(view["previousCommittingChild"],json!(pin.original.child));
        assert_eq!(view["committedBy"],json!(q.child));
        assert_eq!(view["assetEffect"],effect);
        assert_eq!(pin.record.asset_effect,record.asset_effect);
        assert!(pin.reopened(q, s, &record.asset_effect).is_err());
        assert!(pin.reopened(q, Snapshot { before:Accounts { balance:1, ..s.before }, ..s }, &effect).is_err());
        for changed in [
            Query { accepting:h(90), ..q }, Query { source:h(90), ..q },
            Query { index:q.index+1, ..q }, Query { signed_hash:h(90), ..q },
        ] {
            assert!(pin.reopened(changed,s,&effect).is_err());
        }
        // A more capable peer cannot backfill an unknown local verdict.
        record.asset_effect = Value::Null;
        let unknown = parse(&record).unwrap().reopened(q,s,&effect).unwrap();
        assert!(unknown["assetEffect"].is_null());
        assert!(unknown["assetEffectSource"].is_null());
    }

    #[test]
    fn unchanged_tip_or_committing_child_cannot_withdraw_an_ancestor() {
        let (record, _) = fixture();
        let q = parse(&record).unwrap().original;
        for tip in [q.tip, q.child, q.accepting] {
            assert!(check_branch(q, tip, false).is_err());
            assert!(check_branch(q, tip, true).is_ok());
        }
        assert!(check_branch(q, h(100), false).is_ok());
    }

    #[test]
    fn same_selected_action_still_rejects_a_new_generation_epoch_or_effect() {
        let (record, s) = fixture();
        let first = (s,record.asset_effect.clone());
        assert!(same_snapshot(&first, &first, s.epoch, None).is_ok());
        assert!(same_snapshot(&first, &first, s.epoch, Some(s.generation)).is_ok());
        assert!(same_snapshot(&first, &first, s.epoch, Some(s.generation - 1)).is_err());
        assert!(same_snapshot(&first, &first, s.epoch + 1, None).is_err());
        for changed in [
            (Snapshot { generation:s.generation-1, ..s },record.asset_effect.clone()),
            (Snapshot { epoch:s.epoch+1, ..s },record.asset_effect.clone()),
            (s,Value::Null),
        ] {
            assert!(same_snapshot(&first,&changed,s.epoch,None).is_err());
        }
    }

    #[test]
    fn withdrawal_needs_complete_pages_without_a_second_fork_or_duplicate() {
        let mut path = PathPage::new(vec![],vec![],vec![]);
        let mut seen = std::collections::BTreeSet::new();
        let start = PathPage::new(vec![h(9),h(8)],vec![h(11),h(12)],vec![]);
        assert_eq!(withdrawal_page(&mut path,&mut seen,start,h(9),h(15)).unwrap(),h(12));
        for bad in [
            PathPage::new(vec![h(12)],vec![h(15)],vec![]),
            PathPage::new(vec![],vec![h(11),h(15)],vec![]),
            PathPage::new(vec![],vec![h(15),h(16)],vec![]),
            PathPage::new(vec![],vec![],vec![]),
        ] {
            assert!(withdrawal_page(&mut path.clone(),&mut seen.clone(),bad,h(9),h(15)).is_err());
        }
        let end = PathPage::new(vec![],vec![h(13),h(14),h(15)],vec![]);
        assert_eq!(withdrawal_page(&mut path,&mut seen,end,h(9),h(15)).unwrap(),h(15));
        assert_eq!(path.added_chain_block_hashes,vec![h(11),h(12),h(13),h(14),h(15)]);
    }

    #[test]
    fn action_checkpoint_binds_both_roots_signature_location_and_exact_atoms() {
        let (mut record, s) = fixture();
        let pin = parse(&record).unwrap();
        let raw = serde_json::to_string(&record).unwrap();
        assert!(ActionCheckpoint::parse(&raw, record.network, h(17)).is_err());
        assert!(ActionCheckpoint::parse(&raw, NetworkId::with_suffix(NetworkType::Testnet, 13), h(8)).is_err());
        assert!(ActionCheckpoint::parse(&raw.replacen('{', "{\"kind\":null,", 1), record.network, h(8)).is_err());
        assert!(Query::decode(&(record.query.clone() + "00")).is_err());
        assert!(Query::decode(&Query { index: 0, ..pin.original }.encode().unwrap()).is_err());
        assert_eq!(Snapshot::decode(&s.encode().unwrap()).unwrap(), s);
        assert!(Snapshot::decode(&(s.encode().unwrap() + "01")).is_err());
        let view = pin.project(h(20), s).unwrap();
        assert_eq!(view["virtualGeneration"], u64::MAX.to_string());
        assert_eq!(view["assetEffect"]["effectiveAtoms"], "9007199254740993");
        assert!(view["settlement"].is_null());
        assert!(pin.project(h(20), Snapshot { before: Accounts { root: h(18), ..s.before }, ..s }).is_err());
        assert!(pin.project(h(20), Snapshot { after: Accounts { root: h(18), ..s.after }, ..s }).is_err());
        assert!(pin.project(h(20), Snapshot { after: Accounts { balance: 0, ..s.after }, ..s }).is_err());
        let effect = record.asset_effect.clone();
        for (field, bad) in [
            ("sourceIndex", json!(2)),
            ("accepting", json!(h(5))),
            ("committedBy", json!(h(5))),
            ("signedHash", json!(h(99))),
            ("effectiveAtoms", json!("9007199254740992")),
            ("nonce", json!("07")),
            ("refundSompi", json!("3")),
            ("allowanceBeforeAtoms", json!("7")),
            ("heldAtoms", json!("0")),
        ] {
            record.asset_effect = effect.clone();
            record.asset_effect[field] = bad;
            assert!(parse(&record).is_err(), "{field}");
        }
    }

    #[test]
    fn delegated_checkpoint_preserves_a_later_owner_reset_without_reassigning_the_spend() {
        let (mut record, mut snapshot) = fixture();
        let order = Order {
            genesis: h(1),
            model: h(2),
            bond: None,
            deadline: 55,
            side: Side::TransferFrom { owner: h(20), recipient: h(3), atoms: 9007199254740993, nonce: 7 },
        };
        record.order = hex::encode(order.payload());
        record.asset_effect["kind"] = json!("transferFrom");
        record.asset_effect["allowanceBeforeAtoms"] = json!("9007199254740995");
        record.asset_effect["allowanceAfterAtoms"] = json!("2");
        snapshot.before.allowance = 9007199254740995;
        snapshot.after.allowance = 19;
        record.before_account = snapshot.before.encode().unwrap();
        record.after_account = snapshot.after.encode().unwrap();
        let pin = parse(&record).unwrap();
        let result = pin.reopened(pin.original, snapshot, &record.asset_effect).unwrap();
        assert_eq!(result["assetEffect"]["allowanceAfterAtoms"], "2");
        assert_eq!(result["after"]["allowanceAtoms"], "19");
        for owner_nonce in [6, 7] {
            record.after_account = Accounts { owner_nonce, ..snapshot.after }.encode().unwrap();
            assert!(parse(&record).is_err());
        }
        record.after_account = Accounts { owner_nonce: 7, allowance: 2, ..snapshot.after }.encode().unwrap();
        assert!(parse(&record).is_ok());
        record.after_account = Accounts { signer_nonce: 7, ..snapshot.after }.encode().unwrap();
        assert!(parse(&record).is_err());
    }

    #[test]
    fn listing_close_requires_a_later_nonce_and_never_refunds_the_new_order_twice() {
        use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::ROUND_BASE;
        let (mut record, mut s) = fixture();
        s.before.recipient = None;
        s.after.recipient = None;
        record.before_account = s.before.encode().unwrap();
        record.after_account = s.after.encode().unwrap();
        let order = Order {
            genesis: h(1),
            model: h(2),
            bond: None,
            deadline: 55,
            side: Side::Limit { period: ROUND_BASE, buy: false, tick: 100, lots: 5, max_fee: 9000, expires_ms: 600, nonce: 7 },
        };
        record.order = hex::encode(order.payload());
        let e = &mut record.asset_effect;
        e["kind"] = json!("limit");
        e["orderId"] = json!(h(8));
        e["version"] = json!(3);
        e["effectiveAtoms"] = Value::Null;
        e["filledAtoms"] = json!("0");
        e["reservedAtoms"] = json!("15");
        e["heldAtoms"] = json!("0");
        e["auctionClose"] =
            json!({"transaction":h(22),"nonce":"8","lotAtoms":"3","lots":"5","tick":"100","period":ROUND_BASE.to_string()});
        let expected = e.clone();
        assert!(parse(&record).is_err());
        s.after.signer_nonce = 9;
        s.after.owner_nonce = 9;
        record.after_account = s.after.encode().unwrap();
        assert!(parse(&record).is_ok());
        let rows = json!([
            {"transaction":h(8),"source":h(5),"sourceIndex":1,"rank":0,"nonce":"7","priorityCancel":false,"applied":true},
            {"transaction":h(21),"source":h(5),"sourceIndex":2,"rank":0,"nonce":"8","priorityCancel":false,"applied":false},
            {"transaction":h(22),"source":h(5),"sourceIndex":3,"rank":0,"nonce":"8","priorityCancel":false,"applied":true,
             "orderRecord":{"kind":"cancel","orderId":h(8)}}
        ]);
        let raw = parse(&record).unwrap().with_ordered_rows(&rows).unwrap();
        let pin = ActionCheckpoint::parse(&raw, record.network, h(8)).unwrap();
        let answer = json!({"assetEffect":expected, "orderedWriters":rows});
        assert_eq!(pin.reopen_answer(pin.original, s, &answer).unwrap()["assetEffect"], expected);
        for (path, value) in [("/2/orderRecord/orderId",json!(h(11))), ("/2/transaction",json!(h(23)))] {
            let mut wrong = rows.clone();
            *wrong.pointer_mut(path).unwrap() = value;
            assert!(parse(&record).unwrap().with_ordered_rows(&wrong).is_err());
        }
        let mut rival = rows.clone();
        rival[1]["transaction"] = json!(h(22));
        rival[2]["transaction"] = json!(h(21));
        assert!(parse(&record).unwrap().with_ordered_rows(&rival).is_err());
        for (key, bad) in [
            ("transaction", json!(h(8))),
            ("period", json!("0")),
            ("tick", json!("99")),
            ("lots", json!("4")),
            ("nonce", json!("7")),
            ("lotAtoms", json!("4")),
        ] {
            record.asset_effect = expected.clone();
            record.asset_effect["auctionClose"][key] = bad;
            assert!(parse(&record).is_err(), "{key}");
        }
        for (key, bad) in [
            ("version", json!(1)),
            ("releasedAtoms", json!("15")),
            ("heldAtoms", json!("15")),
            ("filledAtoms", json!("15")),
            ("placementRelease", Value::Null),
        ] {
            record.asset_effect = expected.clone();
            record.asset_effect[key] = bad;
            assert!(parse(&record).is_err(), "{key}");
        }
    }

    #[test]
    fn terminal_buy_receipt_cannot_double_count_savings_or_change_signed_terms() {
        use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::CONTINUOUS;
        let (mut record, s) = fixture();
        record.before_account = Accounts { recipient: None, ..s.before }.encode().unwrap();
        record.after_account = Accounts { recipient: None, ..s.after }.encode().unwrap();
        let order = Order {
            genesis: h(1),
            model: h(2),
            bond: None,
            deadline: 55,
            side: Side::Limit { period: CONTINUOUS, buy: true, tick: 100, lots: 5, max_fee: 9000, expires_ms: 600, nonce: 7 },
        };
        record.order = hex::encode(order.payload());
        let e = &mut record.asset_effect;
        e["kind"] = json!("limit");
        e["version"] = json!(2);
        e["orderId"] = json!(h(8));
        e["effectiveAtoms"] = Value::Null;
        e["filledAtoms"] = json!("6");
        e["reservedSompi"] = json!("50000");
        e["heldSompi"] = json!("0");
        e["priceImprovementSompi"] = json!("300");
        e["placementRelease"] = json!({"cause":"self-match-prevented","tick":"100","lots":"5","lotAtoms":"3",
            "buyerCostSompi":"19700","unfilledLots":"3","returnedSompi":"30000","returnedAtoms":null});
        let expected = e.clone();
        assert!(parse(&record).is_ok());
        for (key, bad) in [
            ("returnedSompi", "30300"),
            ("unfilledLots", "0"),
            ("tick", "101"),
            ("buyerCostSompi", "18446744073709551615"),
            ("lotAtoms", "340282366920938463463374607431768211455"),
        ] {
            record.asset_effect = expected.clone();
            record.asset_effect["placementRelease"][key] = json!(bad);
            assert!(parse(&record).is_err(), "{key}");
        }
        record.asset_effect = expected;
        record.asset_effect["version"] = json!(1);
        assert!(parse(&record).is_err());
        record.asset_effect.as_object_mut().unwrap().remove("placementRelease");
        record.asset_effect["heldSompi"] = json!("30000");
        assert!(parse(&record).is_ok());
        record.asset_effect["heldSompi"] = json!("30001");
        assert!(parse(&record).is_err());
    }

    #[test]
    fn action_nonce_and_aggregate_difference_never_create_a_receipt() {
        let (mut record, s) = fixture();
        record.asset_effect = Value::Null;
        let pin = parse(&record).unwrap();
        let view = pin.project(h(20), s).unwrap();
        assert!(view["assetEffect"].is_null() && view["assetEffectSource"].is_null());
        assert_eq!(view["before"]["sourceAtoms"], "9007199254740995");
        assert_eq!(view["after"]["sourceAtoms"], "2");
        assert_eq!(view["resendAuthorized"], false);
        assert_eq!(view["externalWithdrawalAuthorized"], false);
    }
}
