//! Immutable local copies of the V1 operator journal inspection. The explicit
//! isolated reservation read sends only chain coordinates to the node. No
//! provider, payment, balance or dispatch is involved.
use super::{Error, Hash64, NetworkId, Result, UtxoContext, id, invalid};
use crate::utxo::payments::market_checkpoint;
use kaspa_rpc_core::delivery_record::DeliveryScope;
use sha2::{Digest, Sha256};

const PREFIX: &str = "wallet-external-delivery-v1:";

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
    Review(&'a str),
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

    fn binding(&self) -> DeliveryScope {
        DeliveryScope { genesis: self.genesis, policy: self.policy, source: self.source, request: self.request }
    }

    fn check(&self, raw: &str) -> Result<()> {
        self.binding().check(raw).map_err(|_| invalid())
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
        let network = ctx.processor().network_id()?;
        let key = format!("wallet/external-delivery/{}", self.request);
        let valid = ctx.market_storage_guard(network, &key)?;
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
        if let Local::Review(lookup) = operation {
            let review = self.binding().review(&raw, lookup).map_err(|_| invalid())?.to_string();
            valid()?;
            return Ok(review);
        }
        if let Local::Compare(second) = operation {
            let other = handle_digest(second)?;
            let result = market_checkpoint(network, other, None, false).await;
            valid()?;
            let right = self.restore(network, other, result?)?;
            let comparison = self.binding().compare(&raw, &right).map_err(|_| invalid())?.to_string();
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

    /// Check the protected reservation only. Operator receipts are never
    /// sent to the node and cannot establish current provider fulfillment.
    pub async fn observe_isolated_delivery_reservation(
        &self, genesis:&str, policy:&str, source:&str, request:&str, handle:&str, output_index:u32,
    )->Result<String>{
        let scope=Scope::new(genesis,policy,source,request)?;
        let network=self.processor().network_id()?;
        if network.to_string()!="devnet-1" {return Err(invalid())}
        let subject=format!("wallet/isolated-delivery/{}",scope.request);
        self.read_guarded_market(&subject,network,async {
            let original=scope.local(self,handle,Local::Read).await?;
            Ok((scope.genesis,None,super::Request::IsolatedDelivery(scope.binding(),original,output_index,None)))
        }).await
    }

    /// Compare a local, compact CLI isolated-receiver export with the saved
    /// original and this wallet's live reservation. The wallet does not
    /// contact a provider or treat an imported report as current delivery.
    pub async fn compare_isolated_receiver_export(
        &self, genesis:&str, policy:&str, source:&str, request:&str, handle:&str, output_index:u32, report:&str,
    )->Result<String>{
        let scope = Scope::new(genesis,policy,source,request)?;
        let network = self.processor().network_id()?;
        if network.to_string() != "devnet-1" || report.len() > kaspa_rpc_core::delivery_record::MAX_BYTES {
            return Err(invalid());
        }
        let subject = format!("wallet/isolated-delivery/{}",scope.request);
        self.read_guarded_market(&subject,network,async {
            let saved = scope.local(self,handle,Local::Read).await?;
            Ok((scope.genesis,None,super::Request::IsolatedDelivery(scope.binding(),saved,output_index,Some(report.to_owned()))))
        }).await
    }

    /// Reopen a saved complete record against a fresh local delivery-receipt
    /// export, even when the lookup could not recover the reservation.
    pub async fn review_external_delivery(
        &self, genesis: &str, policy: &str, source: &str, request: &str, saved: &str, lookup: &str,
    ) -> Result<String> {
        Scope::new(genesis, policy, source, request)?.local(self, saved, Local::Review(lookup)).await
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
    use kaspa_consensus_core::{market_external_v1::Request, network::NetworkType};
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
    fn reservation_reader_reopens_the_exact_output_and_never_forwards_the_receipt() {
        let (mut scope, mut record) = copy();
        let h = Hash64::from_u64_word;
        let source = kaspa_consensus_core::tx::TransactionOutpoint::new(h(11), 3);
        scope.source = Request::source_id(&source);
        scope.request = Request {
            network:h(1), genesis:h(2), owner:h(3), asset:h(4), amount:u128::MAX,
            destination:h(5), nonce:u64::MAX, source:scope.source, policy:h(7),
        }.id().unwrap();
        record["source"] = json!(scope.source);
        record["request"] = json!(scope.request);
        let query = |doc:&Value, index| scope.binding().isolated_query(&doc.to_string(),h(99),index);
        let before = query(&record,3).unwrap().unwrap();
        assert_eq!(before.accepted,[(h(10),h(11)),(h(12),h(13))]);
        assert!(query(&record,4).is_err());
        record["recordedReceipt"] = json!({"request":scope.request,"externalReference":h(45)});
        record["journalEvidence"]["handoff"] = json!("receipt-recorded");
        record["journalEvidence"]["resumeCondition"] = json!("recheck-recorded-receipt");
        record["status"] = json!("receipt-recorded");
        assert_eq!(query(&record,3).unwrap(),Some(before));
        use kaspa_rpc_core::delivery_record::isolated::{Read,Check};
        use kaspa_consensus_core::market_external_v1::{Prefix,isolated_receipt_reference};
        let reference = isolated_receipt_reference(scope.request);
        record["recordedReceipt"]["externalReference"] = json!(reference);
        let saved = record.to_string();
        let view = Read { query:before, epoch:3, generation:4,
            check:Check::Protected { latest:Prefix { block:h(99), root:h(100) }, settled:Prefix {block:h(17),root:h(18)} } };
        let mut report = record.clone();
        report["isolatedReview"] = json!({
            "kind":"isolated-receiver-review-v1","readOnly":true,"currentFulfillment":null,"resendAuthorized":false,
            "status":"receipt-matched","ledger":view.coordinates(),"matchedReference":reference
        });
        let compare = |r:&Value| view.compare_receiver_export(&scope.binding(), &saved, &r.to_string());
        let checked = compare(&report).unwrap();
        assert_eq!(checked["providerRechecked"],false);
        assert_eq!(checked["resendAuthorized"],false);
        assert_eq!(checked["currentFulfillment"],Value::Null);
        assert!(Read{generation:5,..view}.compare_receiver_export(&scope.binding(),&saved,&report.to_string()).is_err());
        for (path,value) in [
            ("/journalEvidence/handoff",json!("before-provider")),
            ("/isolatedReview/ledger/intentTransaction",json!(h(8))),
            ("/isolatedReview/matchedReference",json!(h(19))),
            ("/isolatedReview/resendAuthorized",json!(true)),
        ] {
            let mut altered=report.clone();
            *altered.pointer_mut(path).unwrap()=value;
            assert!(compare(&altered).is_err());
        }
        report["isolatedReview"]["status"]=json!("provider-unknown");
        report["isolatedReview"]["matchedReference"]=Value::Null;
        assert_eq!(compare(&report).unwrap()["savedReceiverStatus"],"provider-unknown");
        record["journalEvidence"]["handoff"] = Value::Null;
        record["journalEvidence"]["originalAcceptance"] = Value::Null;
        assert_eq!(query(&record,3).unwrap(),None);
        assert!(view.compare_receiver_export(&scope.binding(),&record.to_string(),&report.to_string()).is_err());
    }

    #[test]
    fn delivery_comparison_never_orders_frontiers_or_clears_a_stop() {
        let (scope, a) = copy();
        let h = Hash64::from_u64_word;
        let read = |left:&Value, right:&Value| {
            scope.check(&left.to_string()).unwrap();
            scope.check(&right.to_string()).unwrap();
            let result = scope.binding().compare(&left.to_string(),&right.to_string()).unwrap();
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
    fn delivery_review_preserves_missing_originals_and_both_journal_stops() {
        let (scope, pending) = copy();
        let binding = scope.binding();
        let h = Hash64::from_u64_word;
        let mut saved = pending.clone();
        saved["recordedReceipt"] = json!({"request":scope.request,"externalReference":h(19)});
        saved["status"] = json!("receipt-recorded");
        saved["journalEvidence"]["handoff"] = json!("receipt-recorded");
        saved["journalEvidence"]["resumeCondition"] = json!("recheck-recorded-receipt");
        let review = |a: &Value, b: &Value| binding.review(&a.to_string(), &b.to_string()).unwrap();
        let earlier = review(&saved, &pending);
        assert_eq!(earlier["resumeCondition"], "restore-original-evidence");
        assert_eq!(earlier["comparison"]["recordedReceipt"], "left-only");
        assert!(earlier["comparison"].get("resumeCondition").is_none());
        let mut lookup = pending.clone();
        lookup.as_object_mut().unwrap().remove("reservation");
        lookup["status"] = json!("unobserved");
        lookup["journalEvidence"] = json!({"frontier":null,"stopRequest":null,"originalAcceptance":null,
            "handoff":null,"resumeCondition":"restore-original-reservation"});
        let missing = review(&saved, &lookup);
        assert_eq!(missing["resumeCondition"], "restore-original-reservation");
        assert_eq!(missing["receiptMissingFromLookup"], true);
        assert_eq!(missing["acceptanceMissingFromLookup"], true);
        assert_eq!(missing["saved"]["recordedReceipt"], saved["recordedReceipt"]);
        assert_eq!(missing["saved"]["originalAcceptance"], saved["journalEvidence"]["originalAcceptance"]);
        assert!(missing["currentFulfillment"].is_null() && missing["chronology"].is_null());
        assert_eq!(missing["resendAuthorized"], false);
        assert!(scope.check(&lookup.to_string()).is_err());
        assert!(binding.compare(&saved.to_string(), &lookup.to_string()).is_err());
        assert!(binding.review(&lookup.to_string(), &saved.to_string()).is_err());
        for key in ["reservation", "unknown", "request", "currentFulfillment", "recordedReceipt"] {
            let mut bad = lookup.clone();
            bad[key] = if key == "reservation" { Value::Null } else { json!(h(55)) };
            assert!(binding.review(&saved.to_string(), &bad.to_string()).is_err());
        }
        let mut positional = lookup.clone();
        positional["journalEvidence"]["frontier"] = json!([h(14), h(15)]);
        assert!(binding.review(&saved.to_string(), &positional.to_string()).is_err());
        let duplicate = lookup.to_string().replacen('{', "{\"readOnly\":true,", 1);
        assert!(binding.review(&saved.to_string(), &duplicate).is_err());
        for block in [h(8), h(14)] {
            lookup["journalEvidence"]["frontier"] = json!({"block":block,"root":h(39)});
            assert_eq!(review(&saved, &lookup)["resumeCondition"], "reconcile-original-records");
        }
        let stop = |row: &mut Value, key| {
            row["safetyStop"] = json!(true);
            row["status"] = json!("safety-stop");
            row["journalEvidence"]["stopRequest"] = json!(h(key));
            row["journalEvidence"]["resumeCondition"] = json!("reconcile-safety-stop");
        };
        stop(&mut saved, 73);
        assert_eq!(review(&saved, &lookup)["resumeCondition"], "reconcile-safety-stop");
        stop(&mut lookup, 74);
        assert_eq!(review(&pending, &lookup)["resumeCondition"], "reconcile-safety-stop");
        let both = review(&saved, &lookup);
        assert_eq!(both["saved"]["stopRequest"], json!(h(73)));
        assert_eq!(both["lookup"]["stopRequest"], json!(h(74)));
        assert_eq!(both["conflictingEvidence"], true);
        assert_eq!(both["resendAuthorized"], false);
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
        let conflict = scope.binding().compare(&raw.to_string(),&replacement.to_string()).unwrap();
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
