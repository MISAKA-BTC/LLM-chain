//! Read-only RFC-0019 order query shared by native and browser clients.
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_market_observation_v1::{Anchor, OrderContract, SETTLEMENT_VIEW, check_order_result, valid_query},
};
use serde_json::Value;
mod cancellation;
mod credits;
pub use credits::{CreditHistory, compare_order_credits};

/// Network and local import generation must not change across a market
/// read, including a read spanning both sides of a replacement. Legacy
/// peers without import counters cannot attest an epoch.
#[derive(PartialEq,Eq)]
pub(super) struct Publication {
    pub(super) protection: Option<crate::gc2_protection::Sample>,
    pub(super) network: kaspa_consensus_core::network::NetworkId,
    pub(super) genesis: String,
    pub(super) params: String,
    pub(super) schedule: String,
    pub(super) epoch: Option<u64>,
    pub(super) salt: String,
}

impl Publication {
    pub(super) async fn read(client:&(impl crate::api::rpc::RpcApi + ?Sized),tip:Hash64) -> crate::RpcResult<Self> {
        use crate::error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError};
        let info=client.get_server_info().await?;
        let status=client.get_palw_node_status().await?;
        if !info.is_synced || (status.import_session_available && (!status.pruning_import_stable
            || !status.import_session_point.is_empty() || !matches!(status.import_session_phase.as_str(),"idle"|"legacy-stable"))) {
            let mut d=RpcDiagnostic::new(DiagnosticCode::NativeUnavailable, RetryClass::AfterStateChange,
                "waiting for a stable synchronized market publication".into());
            d.parent=Some(tip);
            return Err(RpcError::Diagnostic(Box::new(d)));
        }
        let protection=crate::gc2_protection::read(client,info.network_id,&status,Some(tip)).await?;
        Ok(Self {protection,network:info.network_id,genesis:status.genesis_hash,params:status.consensus_params_id,
            schedule:status.consensus_schedule_id,epoch:status.import_session_available.then_some(status.import_session_epoch),
            salt:status.drill_salt_id})
    }

    fn matches(&self,doc:&Value) -> bool {
        doc["network"]==self.network.to_string() && doc["genesis"]==self.genesis
            && doc["consensusParamsId"]==self.params && doc["consensusScheduleId"]==self.schedule
    }
}

/// Pin the caller's selected tip. A changed publication requires a fresh
/// observation, never a mix of rows from two tips.
pub async fn read_order_settlement(
    client: &(impl crate::api::rpc::RpcApi + ?Sized),
    params: &Params,
    tip: Hash64,
    order: Hash64,
    previous: Option<Anchor>,
) -> Result<Value, crate::error::RpcError> {
    read(client, tip, order, previous, |doc| check_order_result(doc, params, tip, order, previous)).await
}

fn moved(tip:Hash64) -> crate::error::RpcError {
    use crate::error::{DiagnosticCode,RetryClass,RpcDiagnostic,RpcError};
    let mut d=RpcDiagnostic::new(DiagnosticCode::Conflict,RetryClass::Replan,"order changed while reading refund history".into());
    d.parent=Some(tip);
    RpcError::Diagnostic(Box::new(d))
}

/// Read a strict order projection and a separate, optional repayment.
/// A payment cannot change the protected order prefix or authorize a spend.
pub async fn read_order_review(
    client:&(impl crate::api::rpc::RpcApi + ?Sized), params:&Params, tip:Hash64, order:Hash64, previous:Option<Anchor>,
)->crate::RpcResult<(Value,Value,Option<u64>)>{
    let before=Publication::read(client,tip).await?;
    let doc=read_order_settlement(client,params,tip,order,previous).await?;
    let payment=crate::market_action::order_payment(client,tip,&doc,&before).await?;
    if !before.matches(&doc) || !payment.is_null() && doc!=read_order_settlement(client,params,tip,order,previous).await?
        || Publication::read(client,tip).await?!=before || client.get_sink().await?.sink!=tip {
        return Err(moved(tip))
    }
    Ok((doc,payment,before.epoch))
}

/// All three documents are scoped to the same stable publication. The
/// older refund-only API and strict settlement wire remain available.
pub async fn read_order_payments(
    client:&(impl crate::api::rpc::RpcApi + ?Sized),params:&Params,tip:Hash64,order:Hash64,previous:Option<Anchor>,
)->crate::RpcResult<(Value,Value,Value,Option<u64>)>{
    let before=Publication::read(client,tip).await?;
    let doc=read_order_settlement(client,params,tip,order,previous).await?;
    let refund=crate::market_action::order_payment(client,tip,&doc,&before).await?;
    let contract=OrderContract::from_params(params,doc["daa"].as_str().and_then(|s|s.parse().ok()).ok_or_else(||moved(tip))?)
        .map_err(|_|moved(tip))?;
    let trades=crate::market_action::trade_payments(client,tip,&doc,&before,&contract).await?;
    if !before.matches(&doc) || (!refund.is_null()||!trades.is_null()) && doc!=read_order_settlement(client,params,tip,order,previous).await?
        || Publication::read(client,tip).await?!=before || client.get_sink().await?.sink!=tip{
        return Err(moved(tip))
    }
    Ok((doc,refund,trades,before.epoch))
}

/// Pinned, read-only transport for clients without native genesis assembly.
pub async fn read_pinned(
    client: &(impl crate::api::rpc::RpcApi + ?Sized),
    contract: &OrderContract,
    tip: Hash64,
    order: Hash64,
    previous: Option<Anchor>,
) -> Result<Value, crate::error::RpcError> {
    read(client, tip, order, previous, |doc| contract.check_result(doc, tip, order, previous)).await
}

async fn read(
    client: &(impl crate::api::rpc::RpcApi + ?Sized),
    tip: Hash64,
    order: Hash64,
    previous: Option<Anchor>,
    validate: impl FnOnce(&Value) -> Result<(), &'static str>,
) -> Result<Value, crate::error::RpcError> {
    use crate::{
        GetPalwFenceScheduleRequest,
        error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError},
    };
    let error = |code, retry, why: &str| {
        let mut d = RpcDiagnostic::new(code, retry, why.into());
        d.parent = Some(tip);
        RpcError::Diagnostic(Box::new(d))
    };
    let invalid = |why: &str| error(DiagnosticCode::Corrupt, RetryClass::AfterRecovery, why);
    if !valid_query(tip, order, previous) {
        return Err(error(DiagnosticCode::InvalidRequest, RetryClass::Never, "invalid market order query"));
    }
    let key = match previous {
        Some((b, r)) => format!("{tip}/{order}/{b}/{r}"),
        None => format!("{tip}/{order}"),
    };
    let request = GetPalwFenceScheduleRequest { view: SETTLEMENT_VIEW.into(), key };
    let publication = Publication::read(client,tip).await?;
    let reply = client.get_palw_fence_schedule(request.clone()).await?;
    if !reply.available || !reply.found {
        return Err(error(DiagnosticCode::NativeUnavailable, RetryClass::AfterStateChange, "order observation unavailable"));
    }
    let doc = decode(&reply).map_err(invalid)?;
    validate(&doc).map_err(invalid)?;
    // The sink can stay unchanged across republication. A generation is
    // node-local and can be reused on restart, so compare the complete
    // validated projection, including the comparison and protected prefix.
    // Pending and safety-stop have no rows and must remain visible.
    if doc.get("generation").is_some() {
        let again = client.get_palw_fence_schedule(request).await?;
        if !same_observation(&doc, &again).map_err(invalid)? {
            return Err(error(DiagnosticCode::Conflict, RetryClass::Replan, "market publication changed during order read"));
        }
    }
    if !publication.matches(&doc) || Publication::read(client,tip).await? != publication || client.get_sink().await?.sink != tip {
        return Err(error(DiagnosticCode::Conflict, RetryClass::Replan, "selected tip changed during market read"));
    }
    Ok(doc)
}

fn same_observation(first: &Value, reply: &crate::GetPalwFenceScheduleResponse) -> Result<bool, &'static str> {
    Ok(reply.available && reply.found && first == &decode(reply)?)
}

fn decode(reply: &crate::GetPalwFenceScheduleResponse) -> Result<Value, &'static str> {
    if reply.view_json.len() > 512 * 1024 {
        return Err("oversized order observation");
    }
    let Unique(doc) = serde_json::from_str(&reply.view_json).map_err(|_| "invalid or ambiguous order JSON")?;
    if doc["daa"] != reply.now_daa.to_string() {
        return Err("order observation DAA mismatch");
    }
    Ok(doc)
}

// Value's default deserializer silently overwrites duplicate fields, even
// inside the previous anchor or a fill. The only JSON numbers on this wire
// are unsigned indices and the version. Economic amounts are decimal text.
pub(crate) struct Unique(pub(crate) Value);

impl<'de> serde::Deserialize<'de> for Unique {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::{Error, MapAccess, SeqAccess, Visitor};
        struct OrderValue;
        impl<'de> Visitor<'de> for OrderValue {
            type Value = Unique;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("unambiguous order observation")
            }
            fn visit_unit<E>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_bool<E>(self, b: bool) -> Result<Unique, E> {
                Ok(Unique(b.into()))
            }
            fn visit_u64<E>(self, n: u64) -> Result<Unique, E> {
                Ok(Unique(n.into()))
            }
            fn visit_str<E>(self, s: &str) -> Result<Unique, E> {
                Ok(Unique(s.into()))
            }
            fn visit_seq<S: SeqAccess<'de>>(self, mut items: S) -> Result<Unique, S::Error> {
                let mut values = Vec::new();
                while let Some(Unique(v)) = items.next_element()? {
                    values.push(v);
                }
                Ok(Unique(Value::Array(values)))
            }
            fn visit_map<M: MapAccess<'de>>(self, mut fields: M) -> Result<Unique, M::Error> {
                let mut values = serde_json::Map::new();
                while let Some((key, Unique(v))) = fields.next_entry::<String, Unique>()? {
                    if values.insert(key, v).is_some() {
                        return Err(M::Error::custom("duplicate order observation field"));
                    }
                }
                Ok(Unique(Value::Object(values)))
            }
        }
        deserializer.deserialize_any(OrderValue)
    }
}

fn parse_id(text: &str) -> Option<Hash64> {
    if text.len() != 128 {
        return None;
    }
    text.parse::<Hash64>().ok().filter(|h| *h != Hash64::default() && h.to_string() == text)
}

fn order_request(order: &str, block: Option<&str>, root: Option<&str>) -> Option<(Hash64, Option<Anchor>)> {
    let previous = match (block, root) {
        (None, None) => None,
        (Some(b), Some(r)) => Some((parse_id(b)?, parse_id(r)?)),
        _ => return None,
    };
    Some((parse_id(order)?, previous))
}

/// Browser/wallet adapter. The contract is independent local configuration.
/// The response stays JSON text to preserve decimal strings and native IDs.
pub async fn read_order_json(
    client: &(impl crate::api::rpc::RpcApi + ?Sized),
    network: kaspa_consensus_core::network::NetworkId,
    trusted_contract: &str,
    order: &str,
    previous_block: Option<&str>,
    previous_root: Option<&str>,
) -> Result<String, crate::error::RpcError> {
    use crate::error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError};
    let invalid =
        |why: &str| RpcError::Diagnostic(Box::new(RpcDiagnostic::new(DiagnosticCode::InvalidRequest, RetryClass::Never, why.into())));
    let (order, previous) =
        order_request(order, previous_block, previous_root).ok_or_else(|| invalid("invalid order or anchor pair"))?;
    let contract = OrderContract::from_trusted_json(trusted_contract, network).map_err(invalid)?;
    let tip = client.get_sink().await?.sink;
    Ok(read_pinned(client, &contract, tip, order, previous).await?.to_string())
}

/// A single local comparison, possibly covering both sides of a replacement.
/// The caller supplies the order IDs independently of the saved point. The
/// point and trusted contract are never forwarded to the remote node.
pub struct OrderUpdate {
    contract: OrderContract,
    order: Hash64,
    replaced: Option<Hash64>,
    saved: Option<kaspa_consensus_core::palw_market_observation_v1::OrderCheckpoint>,
    prior_credits: Option<CreditHistory>,
    cancellation: Option<cancellation::Link>,
}

impl OrderUpdate {
    pub fn parse(
        network: kaspa_consensus_core::network::NetworkId,
        contract: &str,
        order: &str,
        replaced: Option<&str>,
        saved: Option<&str>,
    ) -> Result<Self, crate::error::RpcError> {
        use crate::error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError};
        let invalid = |why: &str| {
            RpcError::Diagnostic(Box::new(RpcDiagnostic::new(DiagnosticCode::InvalidRequest, RetryClass::Never, why.into())))
        };
        let parse = |v: &str| parse_id(v).ok_or_else(|| invalid("invalid market order ID"));
        let order = parse(order)?;
        let replaced = replaced.map(parse).transpose()?;
        if replaced == Some(order) {
            return Err(invalid("replacement repeats its original order"));
        }
        let contract = OrderContract::from_trusted_json(contract, network).map_err(invalid)?;
        let (link, inner) = if let Some(raw) = saved.filter(|v| v.starts_with(cancellation::PREFIX)) {
            let (link, cursor) = cancellation::Link::open(raw, &contract, order, replaced).map_err(invalid)?;
            (Some(link), cursor)
        } else {
            (None, None)
        };
        // Decode the inner cursor with the existing, non-recursive parser.
        let cursor = if link.is_some() { inner.as_deref() } else { saved };
        let (saved, prior_credits) = if let Some(raw) = cursor {
            let (point, credits) = credits::decode(raw).map_err(invalid)?;
            point.check_scope(&contract, order, replaced).map_err(invalid)?;
            (Some(point), credits)
        } else {
            (None, None)
        };
        Ok(Self { contract, order, replaced, saved, prior_credits, cancellation: link })
    }

    /// Call both reads at the same selected tip. Network errors retain the
    /// existing structured diagnostic and never yield a partial pair.
    pub async fn read(
        &self,
        client: &(impl crate::api::rpc::RpcApi + ?Sized),
        tip: Hash64,
        original: bool,
    ) -> Result<Option<Value>, crate::error::RpcError> {
        let id = if original { self.replaced } else { Some(self.order) };
        let Some(id) = id else { return Ok(None) };
        read_pinned(client, &self.contract, tip, id, self.saved.map(|s| s.anchor())).await.map(Some)
    }

    /// The server has one resident observation permit. Parallel requests
    /// for both sides of the replacement would compete for that permit.
    /// Bracket the old order with a fresh read of the primary. Also compare
    /// their full publication identities in finish before moving the cursor.
    pub async fn read_pair(
        &self, client: &(impl crate::api::rpc::RpcApi + ?Sized), tip: Hash64,
    ) -> Result<(Option<Value>, Option<Value>), crate::error::RpcError> {
        use crate::error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError};
        let before = if self.replaced.is_some() { Some(Publication::read(client,tip).await?) } else { None };
        let primary = self.read(client, tip, false).await?;
        let old = self.read(client, tip, true).await?;
        if old.is_some() && (primary != self.read(client, tip, false).await? || Some(Publication::read(client,tip).await?) != before) {
            let mut d = RpcDiagnostic::new(DiagnosticCode::Conflict, RetryClass::Replan,
                "replacement changed while reading its original order".into());
            d.parent = Some(tip);
            return Err(RpcError::Diagnostic(Box::new(d)));
        }
        Ok((primary, old))
    }

    /// nextPaymentCheckpoint is optional and local. Consumers tracking
    /// outputs retain their prior string on incomplete reads. The legacy
    /// nextCheckpoint continues to represent the order snapshots only.
    pub async fn read_with_refunds(
        &self, client:&(impl crate::api::rpc::RpcApi + ?Sized), tip:Hash64,
    )->crate::RpcResult<String>{
        let before=Publication::read(client,tip).await?;
        let cut = if self.cancellation.is_some() {
            let genesis = parse_id(&before.genesis).ok_or_else(|| moved(tip))?;
            Some(crate::market_position::PositionPublication::read(client, before.network, genesis, tip).await?)
        } else { None };
        let (primary,old)=self.read_pair(client,tip).await?;
        let mut result:Value=serde_json::from_str(&self.finish_orders(tip,primary.clone(),old.clone())?).map_err(|_|moved(tip))?;
        let mut observed=false;
        for (name,cash,doc) in [("orderRefund","orderPayments",primary.as_ref()),("replacedOrderRefund","replacedOrderPayments",old.as_ref())] {
            let Some(doc)=doc else {continue};
            if !before.matches(doc) {return Err(moved(tip))}
            let payment=crate::market_action::order_payment(client,tip,doc,&before).await?;
            if !payment.is_null() {observed=true; result[name]=payment;}
            let trades=crate::market_action::trade_payments(client,tip,doc,&before,&self.contract).await?;
            if !trades.is_null() {observed=true; result[cash]=trades;}
        }
        if observed && self.read_pair(client,tip).await? != (primary,old) {
            return Err(moved(tip));
        }
        let mut publication_known = false;
        if let Some(cut) = cut {
            let doc = &result["settlement"];
            publication_known = before.epoch.is_some() && cut.virtual_generation().is_some() && doc["generation"].is_string();
            let genesis = parse_id(&before.genesis).ok_or_else(|| moved(tip))?;
            if cut.import_epoch() != before.epoch || cut.selected_daa().is_some_and(|n| doc["daa"] != n.to_string())
                || cut.virtual_generation().is_some_and(|n| doc.get("generation").is_some_and(|v| v != &serde_json::json!(n.to_string())))
                || cut != crate::market_position::PositionPublication::read(client, before.network, genesis, tip).await?
            {
                return Err(moved(tip));
            }
        }
        if Publication::read(client,tip).await?!=before || client.get_sink().await?.sink!=tip {
            return Err(moved(tip))
        }
        credits::attach(&mut result,self.prior_credits.as_ref(),before.epoch).and_then(|()| {
            if let Some(link) = &self.cancellation {
                link.attach(&self.contract, &mut result, publication_known)?;
            }
            Ok(())
        }).map_err(|why|{
            use crate::error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError};
            let mut d=RpcDiagnostic::new(DiagnosticCode::Corrupt, RetryClass::AfterRecovery, why.into());
            d.parent=Some(tip);
            RpcError::Diagnostic(Box::new(d))
        })?;
        Ok(result.to_string())
    }

    pub fn finish(&self, tip: Hash64, primary: Option<Value>, old: Option<Value>) -> Result<String, crate::error::RpcError> {
        let raw = self.finish_orders(tip, primary, old)?;
        let Some(link) = &self.cancellation else { return Ok(raw) };
        // A settlement-only read has no current allocation evidence. Keep
        // the trusted pin on its cursor but never publish a current match.
        let mut result = serde_json::from_str(&raw).map_err(|_| moved(tip))?;
        link.attach(&self.contract, &mut result, false).map_err(|_| moved(tip))?;
        Ok(result.to_string())
    }

    fn finish_orders(&self, tip: Hash64, primary: Option<Value>, old: Option<Value>) -> Result<String, crate::error::RpcError> {
        use crate::error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError};
        let invalid = |why: &str| {
            let mut d = RpcDiagnostic::new(DiagnosticCode::Corrupt, RetryClass::AfterRecovery, why.into());
            d.parent = Some(tip);
            RpcError::Diagnostic(Box::new(d))
        };
        let doc = primary.ok_or_else(|| invalid("missing primary order observation"))?;
        if self.replaced.is_some() != old.is_some() {
            return Err(invalid("missing or unexpected replacement observation"));
        }
        if let Some(other) = &old
            && let Err(why) = kaspa_consensus_core::palw_market_observation_v1::check_order_publication(&doc, other)
        {
            let mut d = RpcDiagnostic::new(DiagnosticCode::Conflict, RetryClass::Replan, why.into());
            d.parent = Some(tip);
            return Err(RpcError::Diagnostic(Box::new(d)));
        }
        let next = self.contract.next_checkpoint(
            tip, self.saved.map(|p| p.anchor()), self.saved.as_ref(), self.order, &doc, self.replaced.zip(old.as_ref()),
        ).map_err(invalid)?;
        let checkpoint = next.map(|point| serde_json::to_string(&point)).transpose()
            .map_err(|_| invalid("failed to encode local market checkpoint"))?;
        Ok(serde_json::json!({
            "kind":"moe3-order-update-v1", "settlement":doc, "replacedSettlement":old,
            "previousSnapshotMatched":self.saved.is_some() && next.is_some(),
            "nextCheckpoint":checkpoint, "externalWithdrawalAuthorized":false,
        }).to_string())
    }
}

fn decode_checkpoint(raw: &str) -> Option<kaspa_consensus_core::palw_market_observation_v1::OrderCheckpoint> {
    if raw.len() > 2048 {
        return None;
    }
    let point = serde_json::from_str(raw).ok()?;
    // This is an opaque, locally generated value. Do not normalize partially
    // edited inputs or treat a malformed checkpoint as a first observation.
    (serde_json::to_string(&point).ok()? == raw).then_some(point)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unchanged_tip_or_reused_generation_cannot_hide_republication() {
        use serde_json::json;
        let first = json!({"tip":"A","daa":"7","order":"O","generation":"4","latest":{"root":"a"},
            "safe":{"block":"P","root":"p"},"comparison":{"relation":"extended","previous":{"root":"b"}}});
        let reply =
            |doc: &Value| crate::GetPalwFenceScheduleResponse { available: true, found: true, now_daa: 7, view_json: doc.to_string() };
        assert_eq!(same_observation(&first, &reply(&first)), Ok(true));
        for field in ["/generation", "/order", "/latest/root", "/safe/root", "/comparison/previous/root", "/comparison/relation"] {
            let mut second = first.clone();
            *second.pointer_mut(field).unwrap() = json!("changed");
            assert_eq!(same_observation(&first, &reply(&second)), Ok(false));
        }
        let mut stale = reply(&first);
        stale.now_daa = 8;
        assert!(same_observation(&first, &stale).is_err());
        stale.available = false;
        assert_eq!(same_observation(&first, &stale), Ok(false));
    }

    #[test]
    fn ambiguous_order_or_anchor_keys_are_rejected_before_comparison() {
        for json in [
            r#"{"daa":"7","order":"A","order":"B"}"#,
            r#"{"daa":"7","previousAnchor":{"root":"A","r\u006fot":"B"}}"#,
            r#"{"daa":"7","fills":[{"block":"A","block":"B"}]}"#,
        ] {
            let reply = crate::GetPalwFenceScheduleResponse { available: true, found: true, now_daa: 7, view_json: json.into() };
            assert!(decode(&reply).is_err());
        }
    }

    #[test]
    fn checkpoint_is_bounded_and_not_silently_restarted() {
        let h = Hash64::from_u64_word;
        let raw = format!(
            r#"{{"anchor":["{}","{}"],"scope":"{}","primary":"{}","replaced":null}}"#,
            h(1), h(2), h(3), h(4),
        );
        assert_eq!(decode_checkpoint(&raw).unwrap().anchor(), (h(1), h(2)));
        for malformed in ["null", "{}", &format!(" {raw}"), &" ".repeat(2049), &raw.replace("primary", "scope")] {
            assert!(decode_checkpoint(malformed).is_none());
        }
    }

    #[test]
    fn wallet_accepts_only_complete_canonical_order_anchors() {
        let [o, b, r] = [11, 12, 13].map(Hash64::from_u64_word);
        let [order, block, root] = [o, b, r].map(|h| h.to_string());
        assert_eq!(order_request(&order, None, None), Some((o, None)));
        assert_eq!(order_request(&order, Some(&block), Some(&root)), Some((o, Some((b, r)))));
        assert!(order_request(&order, Some(&block), None).is_none());
        assert!(order_request(&order, None, Some(&root)).is_none());
        for raw in ["0".repeat(128), order.to_uppercase(), format!("{order}/"), order[..64].to_owned()] {
            assert!(order_request(&raw, None, None).is_none());
            assert!(order_request(&order, Some(&block), Some(&raw)).is_none());
        }
    }
}
