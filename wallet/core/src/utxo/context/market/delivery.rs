//! Immutable, local-only copies of the V1 operator journal inspection.
//! No provider, ledger guard, P2 payment, balance or dispatch is involved.
use super::{Error, Hash64, NetworkId, Result, UtxoContext, id, invalid, observation_guard};
use crate::utxo::payments::{ActiveRead, begin_adapter_read, market_checkpoint};
use kaspa_consensus_core::market_external_v1::Request;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::{Mutex, atomic::Ordering};

const PREFIX: &str = "wallet-external-delivery-v1:";

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Record {
    kind: String,
    genesis: String,
    policy: String,
    source: String,
    request: String,
    read_only: bool,
    resend_authorized: bool,
    safety_stop: bool,
    status: String,
    current_fulfillment: (),
    #[serde(deserialize_with = "Option::deserialize")]
    recorded_receipt: Option<Receipt>,
    reservation: Original,
    journal_evidence: Evidence,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Receipt {
    request: String,
    external_reference: String,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Original {
    network: String,
    owner: String,
    asset: String,
    amount: String,
    nonce: String,
    destination: String,
    protected_block: String,
    protected_root: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Evidence {
    #[serde(deserialize_with = "Option::deserialize")]
    stop_request: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    handoff: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    original_acceptance: Option<Acceptance>,
    frontier: Frontier,
    resume_condition: String,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Frontier {
    block: String,
    root: String,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Acceptance {
    source: Accepted,
    intent: Accepted,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Accepted {
    block: String,
    transaction: String,
}

fn handle_digest(input: &str) -> Result<[u8; 32]> {
    let hex = input.strip_prefix(PREFIX).ok_or_else(invalid)?;
    let mut digest = [0; 32];
    if hex.len() != 64 || !hex.bytes().all(|ch| ch.is_ascii_digit() || matches!(ch, b'a'..=b'f')) {
        return Err(invalid());
    }
    faster_hex::hex_decode(hex.as_bytes(), &mut digest).map_err(|_| invalid())?;
    Ok(digest)
}

#[derive(Clone, Copy)]
enum Local<'a> {
    Save,
    Read,
    Compare(&'a str),
}

fn difference<T: Eq>(left: &Option<T>, right: &Option<T>) -> &'static str {
    match (left,right) {
        (None,None) => "unobserved",
        (Some(_),None) => "left-only",
        (None,Some(_)) => "right-only",
        (Some(a),Some(b)) if a == b => "same",
        _ => "conflict",
    }
}

// Both records were restored under the same scope. There is no authenticated
// temporal ordering between copies. A stop can apply to another request.
fn compare(left: &str, right: &str) -> Result<String> {
    let a: Record = serde_json::from_str(left).map_err(|_| invalid())?;
    let b: Record = serde_json::from_str(right).map_err(|_| invalid())?;
    let (x,y) = (&a.journal_evidence,&b.journal_evidence);
    let origin_matches = a.reservation == b.reservation;
    let receipt = difference(&a.recorded_receipt, &b.recorded_receipt);
    let acceptance = difference(&x.original_acceptance, &y.original_acceptance);
    let stop = a.safety_stop || b.safety_stop;
    let frontier = if x.frontier == y.frontier { "same" }
        else if x.frontier.block == y.frontier.block { "conflict" } else { "different" };
    let mismatch = !origin_matches || [receipt,acceptance,frontier].contains(&"conflict")
        || [&x.frontier,&y.frontier].iter().any(|f|
            [&a.reservation,&b.reservation].iter().any(|r| r.protected_block == f.block && r.protected_root != f.root));
    let resume = if stop { "reconcile-safety-stop" }
        else if mismatch { "reconcile-original-records" }
        else if receipt == "unobserved" { "lookup-original-request" }
        else { "recheck-recorded-receipt" };
    Ok(serde_json::json!({
        "kind":"external-delivery-comparison-v1","genesis":a.genesis,"policy":a.policy,"source":a.source,"request":a.request,
        "readOnly":true,"resendAuthorized":false,"currentFulfillment":null,"chronology":null,
        "sameReservation":origin_matches,"originalAcceptance":acceptance,"recordedReceipt":receipt,"frontier":frontier,
        "leftHandoff":x.handoff,"rightHandoff":y.handoff,"leftStop":x.stop_request,"rightStop":y.stop_request,
        "stopObserved":stop,"conflictingEvidence":mismatch,"resumeCondition":resume
    }).to_string())
}

struct Scope {
    genesis: Hash64,
    policy: Hash64,
    source: Hash64,
    request: Hash64,
}

impl Scope {
    fn new(genesis: &str, policy: &str, source: &str, request: &str) -> Result<Self> {
        Ok(Self { genesis:id(genesis)?, policy:id(policy)?, source:id(source)?, request:id(request)? })
    }

    fn check(&self, raw: &str) -> Result<()> {
        if raw.len() > 16_384 {
            return Err(invalid());
        }
        let record: Record = serde_json::from_str(raw).map_err(|_| invalid())?;
        let () = record.current_fulfillment;
        let row = record.reservation;
        let evidence = record.journal_evidence;
        let original = Request {
            network:id(&row.network)?, genesis:id(&record.genesis)?, owner:id(&row.owner)?, asset:id(&row.asset)?,
            amount:row.amount.parse().map_err(|_| invalid())?, destination:id(&row.destination)?,
            nonce:row.nonce.parse().map_err(|_| invalid())?, source:id(&record.source)?, policy:id(&record.policy)?,
        };
        let request = id(&record.request)?;
        if (original.genesis, original.policy, original.source, request) != (self.genesis, self.policy, self.source, self.request) {
            return Err(Error::custom("external delivery belongs to another genesis, policy, source or request"));
        }
        if record.kind != "recorded-external-delivery-v1" || !record.read_only || record.resend_authorized
            || original.amount.to_string() != row.amount || original.nonce.to_string() != row.nonce
            || original.id().map_err(|_| invalid())? != request
        {
            return Err(invalid());
        }
        let origin = (id(&row.protected_block)?, id(&row.protected_root)?);
        let frontier = (id(&evidence.frontier.block)?, id(&evidence.frontier.root)?);
        if origin.0 == frontier.0 && origin.1 != frontier.1 {
            return Err(invalid());
        }
        let received = record.recorded_receipt.is_some();
        if let Some(receipt) = record.recorded_receipt {
            if id(&receipt.request)? != self.request {
                return Err(invalid());
            }
            id(&receipt.external_reference)?;
        }
        match (evidence.handoff.as_deref(), evidence.original_acceptance) {
            (None, None) => {} // Legacy journal without independent handoff evidence.
            (Some(phase), Some(pair)) => {
                match phase {
                    "receipt-recorded" if received => {}
                    "before-provider" | "provider-outcome-unknown" if !received => {}
                    _ => return Err(invalid()),
                }
                for item in [pair.source, pair.intent] {
                    id(&item.block)?;
                    id(&item.transaction)?;
                }
            }
            _ => return Err(invalid()),
        }
        let (status, resume) = if let Some(stop) = evidence.stop_request {
            id(&stop)?; // A different request may have stopped the entire journal.
            ("safety-stop", "reconcile-safety-stop")
        } else if received {
            ("receipt-recorded", "recheck-recorded-receipt")
        } else {
            ("awaiting-provider-lookup", "lookup-original-request")
        };
        if record.status != status || record.safety_stop != (status == "safety-stop") || evidence.resume_condition != resume {
            return Err(invalid());
        }
        Ok(())
    }

    fn digest(&self, network: NetworkId, raw: &[u8]) -> [u8; 32] {
        let mut digest = Sha256::new();
        digest.update(format!("{PREFIX}{network}/"));
        for key in [self.genesis, self.policy, self.source, self.request] {
            digest.update(key.as_bytes());
        }
        digest.update(raw);
        digest.finalize().into()
    }

    fn restore(&self, network: NetworkId, digest: [u8; 32], bytes: Vec<u8>) -> Result<String> {
        let raw = String::from_utf8(bytes).map_err(|_| invalid())?;
        self.check(&raw)?;
        if self.digest(network, raw.as_bytes()) != digest {
            return Err(Error::custom("stored external delivery record changed"));
        }
        Ok(raw)
    }

    async fn local(&self, ctx: &UtxoContext, input: &str, operation: Local<'_>) -> Result<String> {
        let processor = ctx.processor();
        let network = processor.network_id()?;
        let generation = processor.utxo_observation_generation();
        // No socket is needed. If one is bound, reuse its observation clock
        // so a late IndexedDB response cannot replace a more recent read.
        static ACTIVE: Mutex<Vec<ActiveRead<super::super::Inner>>> = Mutex::new(Vec::new());
        let key = format!("wallet/external-delivery/{}", self.request);
        let local = begin_adapter_read(&ACTIVE, &ctx.inner, &key)?;
        let session = processor.try_rpc_api().map(|rpc| observation_guard(&rpc, &key)).transpose()?;
        let valid = || {
            if let Some(current) = &session {
                current()?;
            }
            if !local.load(Ordering::Acquire) || processor.utxo_observation_generation() != generation || processor.network_id()? != network
                || !ctx.network_matches_processor()
            {
                return Err(Error::StaleUtxoObservation);
            }
            Ok(())
        };
        valid()?;
        let (digest, import) = if matches!(operation, Local::Save) {
            self.check(input)?;
            (self.digest(network, input.as_bytes()), Some(input.as_bytes().to_vec()))
        } else {
            let digest = handle_digest(input)?;
            (digest, None)
        };
        let result = market_checkpoint(network, digest, import, false).await;
        valid()?;
        let raw = self.restore(network, digest, result?)?;
        valid()?;
        if let Local::Compare(second) = operation {
            let other = handle_digest(second)?;
            let result = market_checkpoint(network, other, None, false).await;
            valid()?;
            let right = self.restore(network, other, result?)?;
            let comparison = compare(&raw, &right)?;
            valid()?;
            return Ok(comparison);
        }
        if matches!(operation, Local::Save) {
            Ok(format!("{PREFIX}{}", faster_hex::hex_string(&digest)))
        } else {
            Ok(raw)
        }
    }
}

impl UtxoContext {
    /// Import only an operator's trusted local delivery-receipt JSON and
    /// retain the immutable handle with the independent original identities.
    pub async fn remember_external_delivery(
        &self, genesis: &str, policy: &str, source: &str, request: &str, record: &str,
    ) -> Result<String> {
        Scope::new(genesis, policy, source, request)?.local(self, record, Local::Save).await
    }

    /// Reopen the historical copy without asking a peer or a provider.
    /// A receipt is never promoted into current fulfillment by a local read.
    pub async fn read_external_delivery(
        &self, genesis: &str, policy: &str, source: &str, request: &str, handle: &str,
    ) -> Result<String> {
        Scope::new(genesis, policy, source, request)?.local(self, handle, Local::Read).await
    }

    /// Compare two immutable copies in one observation. Neither copy is
    /// assumed newer. A missing receipt never releases a reservation.
    pub async fn compare_external_delivery(
        &self, genesis: &str, policy: &str, source: &str, request: &str, left: &str, right: &str,
    ) -> Result<String> {
        Scope::new(genesis, policy, source, request)?.local(self, left, Local::Compare(right)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::network::NetworkType;
    use serde_json::{Value, json};

    fn copy() -> (Scope, Value) {
        let h = Hash64::from_u64_word;
        let original = Request {
            network:h(1), genesis:h(2), owner:h(3), asset:h(4), amount:u128::MAX,
            destination:h(5), nonce:u64::MAX, source:h(6), policy:h(7),
        };
        let scope = Scope { genesis:h(2), policy:h(7), source:h(6), request:original.id().unwrap() };
        let json = json!({
            "kind":"recorded-external-delivery-v1", "readOnly":true, "resendAuthorized":false,
            "genesis":h(2), "policy":h(7), "source":h(6), "request":scope.request, "safetyStop":false,
            "status":"awaiting-provider-lookup","currentFulfillment":null,"recordedReceipt":null,
            "reservation":{"network":h(1),"owner":h(3),"asset":h(4),"amount":u128::MAX.to_string(),
                "nonce":u64::MAX.to_string(),"destination":h(5),"protectedBlock":h(8),"protectedRoot":h(9)},
            "journalEvidence":{"stopRequest":null,"originalAcceptance":{
                "source":{"block":h(10),"transaction":h(11)},"intent":{"block":h(12),"transaction":h(13)}
            },"handoff":"provider-outcome-unknown","frontier":{"block":h(14),"root":h(15)},
            "resumeCondition":"lookup-original-request"}
        });
        (scope, json)
    }

    #[test]
    fn delivery_comparison_never_orders_frontiers_or_clears_a_stop() {
        let (scope, a) = copy();
        let h = Hash64::from_u64_word;
        let read = |left:&Value, right:&Value| {
            scope.check(&left.to_string()).unwrap();
            scope.check(&right.to_string()).unwrap();
            let doc = compare(&left.to_string(),&right.to_string()).unwrap();
            let result:Value = serde_json::from_str(&doc).unwrap();
            assert!(result["currentFulfillment"].is_null() && result["chronology"].is_null());
            assert_eq!(result["resendAuthorized"],false);
            result
        };
        let mut b=a.clone();
        b["journalEvidence"]["frontier"]=json!({"block":h(16),"root":h(17)});
        assert_eq!(read(&a,&b)["frontier"],"different");
        b["journalEvidence"]["frontier"]["block"]=json!(h(14));
        assert_eq!(read(&a,&b)["conflictingEvidence"],true);
        b["journalEvidence"]["frontier"]=a["journalEvidence"]["frontier"].clone();
        b["journalEvidence"]["originalAcceptance"]["intent"]["transaction"]=json!(h(23));
        assert_eq!(read(&a,&b)["originalAcceptance"],"conflict");
        b["journalEvidence"]["originalAcceptance"]=Value::Null;
        b["journalEvidence"]["handoff"]=Value::Null;
        assert_eq!(read(&a,&b)["originalAcceptance"],"left-only");
        b["reservation"]["protectedRoot"]=json!(h(22));
        assert_eq!(read(&a,&b)["resumeCondition"],"reconcile-original-records");
        b["status"]=json!("safety-stop");
        b["safetyStop"]=json!(true);
        b["journalEvidence"]["stopRequest"]=json!(h(25));
        b["journalEvidence"]["resumeCondition"]=json!("reconcile-safety-stop");
        for doc in [read(&a,&b),read(&b,&a)] {
            assert_eq!(doc["stopObserved"],true);
            assert_eq!(doc["resumeCondition"],"reconcile-safety-stop");
        }
    }

    #[test]
    fn interrupted_delivery_copy_keeps_legacy_and_safety_stop_historical() {
        let (scope, mut raw) = copy();
        let check = |v: &Value| scope.check(&v.to_string());
        let pending = raw.to_string();
        check(&raw).unwrap();
        raw["recordedReceipt"] = json!({"request":scope.request, "externalReference":Hash64::from_u64_word(19)});
        assert!(check(&raw).is_err());
        raw["status"] = json!("receipt-recorded");
        raw["journalEvidence"]["handoff"] = json!("receipt-recorded");
        raw["journalEvidence"]["resumeCondition"] = json!("recheck-recorded-receipt");
        check(&raw).unwrap();
        let network = NetworkId::new(NetworkType::Mainnet);
        let recorded = scope.digest(network, raw.to_string().as_bytes());
        assert_ne!(recorded, scope.digest(network, pending.as_bytes()));
        assert!(scope.restore(network, recorded, pending.as_bytes().to_vec()).is_err());
        assert_eq!(scope.restore(network, recorded, raw.to_string().into_bytes()).unwrap(), raw.to_string());
        let mut replacement = raw.clone();
        replacement["recordedReceipt"]["externalReference"] = json!(Hash64::from_u64_word(88));
        assert!(scope.restore(network, recorded, replacement.to_string().into_bytes()).is_err());
        let conflict = compare(&raw.to_string(),&replacement.to_string()).unwrap();
        let conflict:Value=serde_json::from_str(&conflict).unwrap();
        assert_eq!(conflict["recordedReceipt"],"conflict");
        assert_eq!(conflict["resumeCondition"],"reconcile-original-records");
        assert_ne!(recorded, scope.digest(NetworkId::new(NetworkType::Simnet), raw.to_string().as_bytes()));
        raw["journalEvidence"]["handoff"] = Value::Null;
        assert!(check(&raw).is_err());
        raw["journalEvidence"]["originalAcceptance"] = Value::Null;
        check(&raw).unwrap();
        raw["safetyStop"] = json!(true);
        raw["status"] = json!("safety-stop");
        raw["journalEvidence"]["stopRequest"] = json!(Hash64::from_u64_word(77));
        raw["journalEvidence"]["resumeCondition"] = json!("reconcile-safety-stop");
        check(&raw).unwrap();
        raw["recordedReceipt"]["request"] = json!(Hash64::from_u64_word(77));
        assert!(check(&raw).is_err());
    }

    #[test]
    fn delivery_copy_rejects_changed_identity_amount_root_and_current_claims() {
        let (scope, raw) = copy();
        for field in ["genesis", "policy", "source", "request"] {
            let mut changed = raw.clone();
            changed[field] = json!(Hash64::from_u64_word(99));
            assert!(scope.check(&changed.to_string()).is_err());
        }
        for field in ["owner", "destination", "network", "asset", "nonce", "amount"] {
            let mut changed = raw.clone();
            changed["reservation"][field] = json!(if field == "amount" || field == "nonce" {
                "0".to_string()
            } else {
                Hash64::from_u64_word(31).to_string()
            });
            assert!(scope.check(&changed.to_string()).is_err());
        }
        for field in ["currentFulfillment", "resendAuthorized", "paymentConfirmed"] {
            let mut changed = raw.clone();
            changed[field] = json!(true);
            assert!(scope.check(&changed.to_string()).is_err());
        }
        let mut changed = raw.clone();
        changed["journalEvidence"]["frontier"]["block"] = raw["reservation"]["protectedBlock"].clone();
        assert!(scope.check(&changed.to_string()).is_err());
        let duplicate = raw.to_string().replacen('{', "{\"readOnly\":false,", 1);
        assert!(scope.check(&duplicate).is_err());
    }
}
