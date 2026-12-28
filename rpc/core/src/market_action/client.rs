//! Portable evidence from a trusted local position-receipt. Never parse a
//! checkpoint supplied by the peer as local evidence. Only the public query
//! crosses the wire. A reported delta must also match the local receipt.
use super::*;
use crate::{
    GetPalwFenceScheduleRequest, RpcResult,
    api::rpc::RpcApi,
    error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError},
    market_order::{Publication, Unique},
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
}

pub struct ActionCheckpoint {
    record: Record,
    original: Query,
    order: Order,
    daa: u64,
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
            asset_effect: effect["assetEffect"].clone(),
        };
        let raw = serde_json::to_string(&record)?;
        Self::parse(&raw, params.net, q.transaction)?;
        Ok(Some(raw))
    }

    /// The expected transaction is an independent input. Keep the exact
    /// original checkpoint in private storage even on removal or read error.
    pub fn parse(raw: &str, network: NetworkId, transaction: Hash64) -> io::Result<Self> {
        if raw.len() > 16384 {
            return Err(InvalidInput.into());
        }
        let Unique(value) = serde_json::from_str(raw).map_err(|_| InvalidInput)?;
        let record: Record = serde_json::from_value(value).map_err(|_| InvalidInput)?;
        let original = Query::decode(&record.query)?;
        let bytes = hex::decode(&record.order).map_err(|_| InvalidInput)?;
        let order: Order = borsh::from_slice(bytes.get(8..).ok_or(InvalidInput)?)?;
        let daa = record.accepting_daa.parse::<u64>().map_err(|_| InvalidInput)?;
        if record.kind != FORMAT
            || record.network != network
            || original.transaction != transaction
            || record.consensus_params_id == Hash::default()
            || record.consensus_schedule_id == Hash::default()
            || [record.genesis, record.before_root, record.after_root, record.accepted_id_root].contains(&Hash64::default())
            || [record.before_commitment, record.after_commitment].contains(&Hash64::default())
            || Accounts::decode(&record.before_account)?.root != record.before_root
            || Accounts::decode(&record.after_account)?.root != record.after_root
            || record.genesis != order.genesis
            || original.model != order.model
            || record.order != hex::encode(order.payload())
            || daa.to_string() != record.accepting_daa
            || terms(order.side).is_none()
        {
            return Err(InvalidInput.into());
        }
        let pin = Self { record, original, order, daa };
        pin.validate_effect()?;
        Ok(pin)
    }

    pub fn identity(&self) -> (Hash64, Hash, Hash) {
        (self.record.genesis, self.record.consensus_params_id, self.record.consensus_schedule_id)
    }
    pub fn transaction(&self) -> Hash64 {
        self.original.transaction
    }

    fn validate_effect(&self) -> io::Result<()> {
        let e = &self.record.asset_effect;
        if e.is_null() {
            return Ok(());
        }
        let q = self.original;
        let (kind, nonce) = terms(self.order.side).ok_or(InvalidInput)?;
        if e["version"] != 1
            || e["kind"] != kind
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

async fn read_snapshot(client: &(impl RpcApi + ?Sized), key: &str, daa: u64) -> RpcResult<(Snapshot, Value)> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Answer {
        kind: String,
        key: String,
        observation: String,
        #[serde(rename = "assetEffect")]
        effect: Unique,
    }
    let reply = client.get_palw_fence_schedule(GetPalwFenceScheduleRequest { view: VIEW.into(), key: key.into() }).await?;
    if !reply.available || !reply.found {
        return Err(missing());
    }
    if reply.now_daa != daa || reply.view_json.len() > 12288 {
        return Err(corrupt());
    }
    let answer: Answer = serde_json::from_str(&reply.view_json).map_err(|_| corrupt())?;
    if answer.kind != VIEW || answer.key != key {
        return Err(corrupt());
    }
    Ok((Snapshot::decode(&answer.observation).map_err(|_| corrupt())?, answer.effect.0))
}

async fn header(client: &(impl RpcApi + ?Sized), block: Hash64) -> RpcResult<(bool, Hash64, crate::RpcHeader)> {
    let raw = client.get_block(block, false).await?;
    let h = kaspa_consensus_core::header::Header::try_from(&raw.header).map_err(|_| corrupt())?;
    let details = raw.verbose_data.ok_or_else(missing)?;
    if raw.header.hash != block || kaspa_consensus_core::hashing::header::hash(&h) != block || details.hash != block {
        return Err(corrupt());
    }
    Ok((details.is_chain_block, details.selected_parent_hash, raw.header))
}

/// The transport owner also checks connection lifetime and latest-request
/// ordering. A failure never advances the cursor or retains a displayed delta.
pub async fn read_action(client: &(impl RpcApi + ?Sized), pin: &ActionCheckpoint) -> RpcResult<Value> {
    let tip = client.get_sink().await?.sink;
    let publication = Publication::read(client, tip).await?;
    let epoch = publication.epoch.ok_or_else(missing)?;
    let (genesis, params, schedule) = pin.identity();
    if publication.network != pin.record.network
        || publication.genesis != genesis.to_string()
        || publication.params != params.to_string()
        || publication.schedule != schedule.to_string()
    {
        return Err(changed());
    }
    let q = Query { tip, ..pin.original };
    let (live, _, sink) = header(client, tip).await?;
    if !live {
        return Err(changed());
    }
    let (selected, parent, a) = header(client, q.accepting).await?;
    let doc = if !selected {
        // A missing block, changed tip, or missing child alone is insufficient
        // evidence that the former acceptance was withdrawn.
        let path = client.get_virtual_chain_from_block(q.accepting, false, Some(0)).await?;
        if path.removed_chain_block_hashes.first() != Some(&q.accepting)
            || path.added_chain_block_hashes.last() != Some(&tip)
            || path.added_chain_block_hashes.contains(&q.accepting)
            || path.removed_chain_block_hashes.contains(&tip)
            || header(client, q.accepting).await?.0
        {
            return Err(changed());
        }
        json!({"kind":VIEW,"network":publication.network.to_string(),"genesis":genesis,"tip":tip,
            "status":"previousAcceptanceRemoved","previousAccepting":q.accepting,"transaction":q.transaction,
            "signedHash":q.signed_hash,"importEpoch":epoch.to_string(),"assetEffect":null,"settlement":null,
            "readOnly":true,"resendAuthorized":false,"externalWithdrawalAuthorized":false})
    } else {
        let (child_selected, accepted, child) = header(client, q.child).await?;
        if parent != q.parent || !child_selected || accepted != q.accepting {
            return Err(changed());
        }
        if a.palw_state_root != pin.record.before_commitment
            || child.palw_state_root != pin.record.after_commitment
            || a.daa_score != pin.daa
            || a.accepted_id_merkle_root != pin.record.accepted_id_root
        {
            return Err(corrupt());
        }
        let key = q.encode().map_err(|_| corrupt())?;
        let first = read_snapshot(client, &key, sink.daa_score).await?;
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
        if q.order(tx, genesis).map_err(|_| corrupt())? != pin.order {
            return Err(corrupt());
        }
        drop(body);
        if read_snapshot(client, &key, sink.daa_score).await? != first {
            return Err(changed());
        }
        if !pin.record.asset_effect.is_null() && first.1 != pin.record.asset_effect {
            return Err(if first.1.is_null() { missing() } else { corrupt() });
        }
        pin.project(tip, first.0).map_err(|_| corrupt())?
    };
    if Publication::read(client, tip).await? != publication || client.get_sink().await?.sink != tip {
        return Err(changed());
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
        ] {
            record.asset_effect = effect.clone();
            record.asset_effect[field] = bad;
            assert!(parse(&record).is_err(), "{field}");
        }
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
