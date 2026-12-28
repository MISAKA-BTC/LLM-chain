//! Re-read a protected native transfer identified by a locally trusted
//! four-reader checkpoint. A remote response alone cannot issue a checkpoint,
//! authorize another transfer, or certify an external provider's delivery.
use super::*;
use crate::{
    GetPalwFenceScheduleRequest, RpcResult,
    api::rpc::RpcApi,
    error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError},
    market_position::PositionPublication,
};
use kaspa_consensus_core::{
    Hash, config::params::Params, market_external_v2::PayoutPolicy, mldsa87_primitives::p2pkh_mldsa87_spk, network::NetworkId,
};
use serde_json::{Value, json};

pub fn decode_observation(key: &str, raw: &str) -> io::Result<Response> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Document {
        kind: String,
        key: String,
        observation: String,
    }
    if raw.len() > 40_000 {
        return Err(ErrorKind::InvalidData.into());
    }
    let doc: Document = serde_json::from_str(raw).map_err(|_| ErrorKind::InvalidData)?;
    if doc.kind != VIEW || doc.key != key {
        return Err(ErrorKind::InvalidData.into());
    }
    let response = Response::decode(&doc.observation)?;
    if response.encode()? != doc.observation {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(response)
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Wire {
    kind: String,
    network: NetworkId,
    consensus_params_id: Hash,
    consensus_schedule_id: Hash,
    request_id: Hash64,
    // Fixed-size Borsh data preserves u64/u128 amounts and DAA in JS.
    payment_hex: String,
}

#[derive(BorshSerialize, BorshDeserialize)]
struct Payment {
    policy: PayoutPolicy,
    funding: [Funding; 3],
    row: LockRow,
    protected: Prefix,
}

pub struct ProtectedPayment {
    wire: Wire,
    payment: Payment,
}

impl ProtectedPayment {
    /// The caller authenticates both local signed transactions and the
    /// protected payment against the original journal before export.
    pub fn export(
        params: &Params,
        policy: PayoutPolicy,
        funding: [Funding; 3],
        row: LockRow,
        protected: Prefix,
    ) -> io::Result<String> {
        if params.genesis.hash != policy.genesis
            || params.market_external_payout_policy(row.daa) != Some(policy)
            || row.paid.is_none_or(|p| params.market_external_payout_policy(p.daa) != Some(policy))
        {
            return Err(ErrorKind::InvalidInput.into());
        }
        let wire = Wire {
            kind: "market-payout-checkpoint-v1".into(),
            network: params.net,
            consensus_params_id: params.consensus_params_id(),
            consensus_schedule_id: params.consensus_schedule_id(),
            request_id: row.request.id()?,
            payment_hex: hex::encode(borsh::to_vec(&Payment { policy, funding, row, protected })?),
        };
        let encoded = serde_json::to_string(&wire).map_err(|_| ErrorKind::InvalidInput)?;
        Self::parse(&encoded, params.net, wire.request_id)?;
        Ok(encoded)
    }

    /// Pin the checkpoint from the original local status command independently
    /// of the RPC transport. The request ID is a separate caller input.
    pub fn parse(raw: &str, network: NetworkId, id: Hash64) -> io::Result<Self> {
        if raw.len() > 12_288 {
            return Err(ErrorKind::InvalidInput.into());
        }
        let wire: Wire = serde_json::from_str(raw).map_err(|_| ErrorKind::InvalidInput)?;
        let bytes = hex::decode(&wire.payment_hex).map_err(|_| ErrorKind::InvalidInput)?;
        let payment: Payment = borsh::from_slice(&bytes)?;
        let row = payment.row;
        let paid = row.paid.ok_or(ErrorKind::InvalidInput)?;
        let [source, fee, pay] = payment.funding.map(|f| f.point);
        if wire.kind != "market-payout-checkpoint-v1"
            || wire.network != network
            || wire.request_id != id
            || wire.consensus_params_id == Hash::default()
            || wire.consensus_schedule_id == Hash::default()
            || id == Hash64::default()
            || row.request.id()? != id
            || !payment.policy.matches(&row.request)
            || wire.payment_hex != hex::encode(borsh::to_vec(&payment)?)
            || row.daa < payment.policy.activation_daa
            || paid.daa <= row.daa
            || !(1..=payment.policy.max_lock_fee).contains(&row.fee)
            || !(1..=payment.policy.max_payout_fee).contains(&paid.fee)
            || source != TransactionOutpoint::new(row.source_tx, row.source_index)
            || fee != TransactionOutpoint::new(row.fee_tx, row.fee_index)
            || pay != TransactionOutpoint::new(paid.fee_tx, paid.fee_index)
            || [row.intent_tx, row.block, paid.tx, paid.block, paid.prefix.block, paid.prefix.root].contains(&Hash64::default())
            || row.block == paid.block
            || row.intent_tx == paid.tx
            || [row.block, paid.block].contains(&paid.prefix.block)
            || [paid.prefix.block, row.block].contains(&payment.protected.block)
        {
            return Err(ErrorKind::InvalidInput.into());
        }
        let pin = Self { wire, payment };
        Query::decode(&pin.query(pin.payment.protected.block).encode()?)?;
        Ok(pin)
    }

    pub fn identity(&self) -> (Hash64, Hash, Hash) {
        (self.payment.policy.genesis, self.wire.consensus_params_id, self.wire.consensus_schedule_id)
    }
    pub fn request_id(&self) -> Hash64 {
        self.wire.request_id
    }
    fn query(&self, tip: Hash64) -> Query {
        Query { tip, request: self.payment.row.request, funding: self.payment.funding, previous: Some(self.payment.protected) }
    }
    fn project(&self, tip: Hash64, answer: &Response) -> io::Result<Value> {
        let row = self.payment.row;
        let paid = row.paid.ok_or(ErrorKind::InvalidData)?;
        let mut doc = json!({"kind":"market-payout-recheck-v1","network":self.wire.network.to_string(),
            "genesis":row.request.genesis,"tip":tip,"requestId":self.request_id(),"readOnly":true,
            "externalUseAuthorized":false,"externalProviderReceipt":null,"protectedPaymentReceipt":null,
            "recipientLive":null,"status":"pending"});
        match answer {
            Response::SafetyStop => doc["status"] = json!("safetyStop"),
            Response::Pending => (),
            Response::Observed(s) => {
                if s.row != Some(row)
                    || !s.lock_protected
                    || !s.payment_protected
                    || s.available
                    || s.prefix.block == Hash64::default()
                    || s.prefix.root == Hash64::default()
                    || [paid.prefix.block, row.block].contains(&s.prefix.block)
                    || (s.prefix.block == self.payment.protected.block && s.prefix != self.payment.protected)
                    || s.escrow.is_some()
                    || s.funding.iter().any(Option::is_some)
                    || s.recipient.as_ref().is_some_and(|utxo| {
                        utxo.is_coinbase
                            || utxo.block_daa_score != paid.daa
                            || u128::from(utxo.amount) != row.request.amount
                            || utxo.script_public_key != p2pkh_mldsa87_spk(&row.request.destination.as_bytes())
                    })
                {
                    return Err(ErrorKind::InvalidData.into());
                }
                doc["status"] = json!("payoutProtected");
                doc["recipientLive"] = json!(s.recipient.is_some());
                doc["protectedPaymentReceipt"] = protected_receipt(row, s.prefix)?;
                doc["originalProtectedBlock"] = json!(self.payment.protected.block);
                doc["originalProtectedRoot"] = json!(self.payment.protected.root);
            }
        }
        Ok(doc)
    }
}

pub fn protected_receipt(row: LockRow, prefix: Prefix) -> io::Result<Value> {
    let paid = row.paid.ok_or(ErrorKind::InvalidData)?;
    Ok(json!({"version":1,"kind":VIEW,"requestId":row.request.id()?,
        "policy":row.request.policy,"sourceId":row.request.source,"destination":row.request.destination,
        "amountSompi":row.request.amount.to_string(),"lockTx":row.intent_tx,"payoutTx":paid.tx,
        "outputIndex":0,"acceptingBlock":paid.block,"acceptingDaa":paid.daa.to_string(),
        "protectedBlock":prefix.block,"protectedRoot":prefix.root}))
}

fn error(code: DiagnosticCode, retry: RetryClass, message: &str) -> RpcError {
    RpcError::Diagnostic(Box::new(RpcDiagnostic::new(code, retry, message.into())))
}

fn changed() -> RpcError {
    error(DiagnosticCode::Conflict, RetryClass::Replan, "payment observation changed during receipt review")
}
fn invalid() -> RpcError {
    error(DiagnosticCode::Corrupt, RetryClass::AfterRecovery, "payment differs from the pinned request or acceptance history")
}

async fn selected(client: &(impl RpcApi + ?Sized), id: Hash64) -> RpcResult<u64> {
    let block = client.get_block(id, false).await?;
    let header = kaspa_consensus_core::header::Header::try_from(&block.header).map_err(|_| invalid())?;
    if block.header.hash != id
        || kaspa_consensus_core::hashing::header::hash(&header) != id
        || !block.verbose_data.is_some_and(|b| b.hash == id && b.is_chain_block)
    {
        return Err(changed());
    }
    Ok(header.daa_score)
}

async fn snapshot(client: &(impl RpcApi + ?Sized), key: &str, daa: u64) -> RpcResult<Response> {
    let reply = client.get_palw_fence_schedule(GetPalwFenceScheduleRequest { view: VIEW.into(), key: key.into() }).await?;
    if !reply.available || !reply.found || reply.now_daa != daa {
        return Err(error(
            DiagnosticCode::NativeUnavailable,
            RetryClass::AfterStateChange,
            "protected payment publication unavailable",
        ));
    }
    decode_observation(key, &reply.view_json).map_err(|_| invalid())
}

fn generations(epoch: Option<u64>, generation: Option<u64>) -> RpcResult<(u64,u64)> {
    epoch.zip(generation).ok_or_else(|| error(
        DiagnosticCode::NativeUnavailable, RetryClass::AfterStateChange,
        "payment recheck needs both import and virtual publication generations",
    ))
}

/// Callers additionally bind the operation to the lifetime of their connection.
/// Keep the original trusted checkpoint on failure, including a safety stop.
pub async fn read_protected_payment(client: &(impl RpcApi + ?Sized), pin: &ProtectedPayment) -> RpcResult<Value> {
    let tip = client.get_sink().await?.sink;
    let (genesis, params, schedule) = pin.identity();
    let before = PositionPublication::read(client, pin.wire.network, genesis, tip).await?;
    let publication = before.node();
    let (epoch, generation) = generations(before.import_epoch(), before.virtual_generation())?;
    if publication.network != pin.wire.network
        || publication.genesis != genesis.to_string()
        || publication.params != params.to_string()
        || publication.schedule != schedule.to_string()
    {
        return Err(changed());
    }
    let daa = selected(client, tip).await?;
    let row = pin.payment.row;
    let paid = row.paid.ok_or_else(invalid)?;
    if daa < paid.daa || before.selected_daa() != Some(daa) {
        return Err(changed());
    }
    let key = pin.query(tip).encode().map_err(|_| invalid())?;
    let first = snapshot(client, &key, daa).await?;
    if let Response::Observed(current) = &first {
        let signed = selected(client, paid.prefix.block).await?;
        let cut = selected(client, current.prefix.block).await?;
        let original = selected(client, pin.payment.protected.block).await?;
        if selected(client, row.block).await? != row.daa
            || selected(client, paid.block).await? != paid.daa
            || !(row.daa < signed && signed <= paid.daa && paid.daa <= original && original <= cut && cut <= daa)
        {
            return Err(invalid());
        }
    }
    if first != snapshot(client, &key, daa).await?
        || PositionPublication::read(client, pin.wire.network, genesis, tip).await? != before
        || client.get_sink().await?.sink != tip
    {
        return Err(changed());
    }
    let mut doc = pin.project(tip, &first).map_err(|_| invalid())?;
    doc["importEpoch"] = json!(epoch.to_string());
    doc["virtualGeneration"] = json!(generation.to_string());
    doc["consensusParamsId"] = json!(params);
    doc["consensusScheduleId"] = json!(schedule);
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{market_external_v2::Payment as Paid, network::NetworkType};

    #[test]
    fn payment_recheck_does_not_upgrade_legacy_import_only_publications() {
        assert!(generations(Some(3), None).is_err());
        assert!(generations(None, Some(0)).is_err());
        assert_eq!(generations(Some(3), Some(0)).unwrap(), (3,0));
        assert_ne!(generations(Some(3), Some(u64::MAX)).unwrap(), generations(Some(3), Some(u64::MAX-1)).unwrap());
    }

    fn fixture() -> (Wire, Payment) {
        let h = Hash64::from_u64_word;
        let policy = PayoutPolicy {
            network: h(1),
            genesis: h(2),
            tx_profile: h(3),
            activation_daa: 10,
            service: h(4),
            asset: h(5),
            destination: h(6),
            escrow: h(7),
            owner: h(8),
            max_amount: 9_007_199_254_740_993,
            max_lock_fee: 41,
            max_payout_fee: 42,
            max_pending: 1,
            max_rows: 4,
            max_bytes: 1 << 20,
        };
        let funding = [9, 10, 11].map(|n| Funding { point: TransactionOutpoint::new(h(n), 3), accepting_block: h(n + 10) });
        let req = Request {
            network: policy.network,
            genesis: policy.genesis,
            owner: policy.owner,
            asset: policy.asset,
            amount: policy.max_amount.into(),
            destination: policy.destination,
            nonce: u64::MAX,
            source: Request::source_id(&funding[0].point),
            policy: policy.id(),
        };
        let row = LockRow {
            request: req,
            source_tx: h(9),
            source_index: 3,
            fee_tx: h(10),
            fee_index: 3,
            fee: 41,
            intent_tx: h(25),
            block: h(26),
            daa: 19,
            paid: Some(Paid {
                tx: h(28),
                block: h(29),
                daa: 21,
                fee_tx: h(11),
                fee_index: 3,
                prefix: Prefix { block: h(27), root: h(37) },
                fee: 42,
            }),
        };
        let payment = Payment { policy, funding, row, protected: Prefix { block: h(30), root: h(40) } };
        (
            Wire {
                kind: "market-payout-checkpoint-v1".into(),
                network: NetworkId::new(NetworkType::Mainnet),
                consensus_params_id: Hash::from_u64_word(1),
                consensus_schedule_id: Hash::from_u64_word(2),
                request_id: req.id().unwrap(),
                payment_hex: hex::encode(borsh::to_vec(&payment).unwrap()),
            },
            payment,
        )
    }

    #[test]
    fn payout_checkpoint_rejects_wrong_request_network_and_fee_aliases() {
        let (mut wire, mut payment) = fixture();
        let raw = serde_json::to_string(&wire).unwrap();
        let network = wire.network;
        let id = wire.request_id;
        assert!(ProtectedPayment::parse(&raw, network, id).is_ok());
        assert!(ProtectedPayment::parse(&raw, network, Hash64::from_u64_word(9)).is_err());
        assert!(ProtectedPayment::parse(&raw, NetworkId::with_suffix(NetworkType::Testnet, 12), id).is_err());
        payment.funding[2].point.index += 1;
        wire.payment_hex = hex::encode(borsh::to_vec(&payment).unwrap());
        assert!(ProtectedPayment::parse(&serde_json::to_string(&wire).unwrap(), network, id).is_err());
    }

    #[test]
    fn protected_payment_recheck_keeps_spent_output_unknown_and_fault_separate() {
        let h = Hash64::from_u64_word;
        let (wire, p) = fixture();
        let pin = ProtectedPayment::parse(&serde_json::to_string(&wire).unwrap(), wire.network, wire.request_id).unwrap();
        let mut s = Snapshot {
            prefix: p.protected,
            row: Some(p.row),
            lock_protected: true,
            payment_protected: true,
            funding: [None, None, None],
            escrow: None,
            recipient: None,
            available: false,
        };
        let view = |s: &Snapshot| pin.project(h(41), &Response::Observed(s.clone()));
        let doc = view(&s).unwrap();
        assert_eq!(doc["protectedPaymentReceipt"]["amountSompi"], "9007199254740993");
        assert_eq!(doc["recipientLive"], false);
        assert!(doc["externalProviderReceipt"].is_null());
        for response in [Response::Pending, Response::SafetyStop] {
            let doc = pin.project(h(41), &response).unwrap();
            assert!(doc["protectedPaymentReceipt"].is_null() && doc["recipientLive"].is_null());
            assert_eq!(doc["externalUseAuthorized"], false);
        }
        s.recipient = Some(UtxoEntry::new(p.policy.max_amount, p2pkh_mldsa87_spk(&p.policy.destination.as_bytes()), 21, false));
        assert_eq!(view(&s).unwrap()["recipientLive"], true);
        s.recipient.as_mut().unwrap().amount -= 1;
        assert!(view(&s).is_err());
        s.recipient = None;
        s.prefix.root = h(49);
        assert!(view(&s).is_err());
        s.prefix = p.protected;
        s.row.as_mut().unwrap().paid.as_mut().unwrap().block = h(50);
        assert!(view(&s).is_err());
    }
}
