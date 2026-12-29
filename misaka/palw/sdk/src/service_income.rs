//! Read-only service income. A service share, the whole payment output and
//! change from an accepted Job carrier are three different amounts. Neither
//! the miner's POSITION allocation nor an Original refund is a service share.
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    mldsa87_primitives::p2pkh_mldsa87_spk,
    tx::{TransactionOutpoint, UtxoEntry},
};
pub use kaspa_rpc_core::service_income::{Query, receipt::Output};
use kaspa_rpc_core::{api::rpc::RpcApi, service_income::IncomeContract};
use serde_json::{Value, json};
use std::io;

fn bad(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
fn field<T: std::str::FromStr + ToString>(v: &Value) -> io::Result<T> {
    let raw = v.as_str().ok_or_else(|| bad("service payment field is missing"))?;
    raw.parse::<T>().ok().filter(|n| n.to_string() == raw).ok_or_else(|| bad("invalid service payment field"))
}

/// The caller provides the wallet's own settlement, reservation and mempool
/// observations for exactly this outpoint. None denotes absence from its index.
#[derive(Clone, Copy)]
pub struct WalletEntry<'a> {
    pub point: TransactionOutpoint,
    pub entry: &'a UtxoEntry,
    pub mature: bool,
    pub bonded: bool,
    pub reserved: bool,
    pub pending_spend: bool,
}
fn check_output(output: Output, recipient: Hash64, observed: Option<WalletEntry<'_>>) -> io::Result<bool> {
    match observed {
        None if !output.live => Ok(false),
        Some(w)
            if output.live
                && w.point == output.point
                && w.entry.amount == output.amount
                && w.entry.block_daa_score == output.daa
                && w.entry.is_coinbase == output.coinbase
                && w.entry.script_public_key == p2pkh_mldsa87_spk(&recipient.as_bytes()) =>
        {
            Ok(w.mature && !w.bonded && !w.reserved && !w.pending_spend)
        }
        _ => Err(bad("service payment differs from the wallet UTXO index")),
    }
}

pub struct Income {
    query: Query,
    document: Value,
    progress: Value,
    source: Output,
    change: Option<Output>,
}

impl Income {
    pub fn document(&self) -> &Value {
        &self.document
    }
    /// Derived from the authenticated carrier, separate from the raw
    /// document re-read for continuity.
    pub fn progress(&self) -> &Value { &self.progress }

    pub fn source(&self) -> Output {
        self.source
    }
    pub fn change(&self) -> Option<Output> {
        self.change
    }

    /// A sink hash can survive a new UTXO publication or a completed
    /// import. Never combine two such reads, even for the same payment.
    pub fn same_publication(&self, other: &Self) -> bool {
        self.query.tip == other.query.tip
            && self.document["state"]["protocolProfile"] == other.document["state"]["protocolProfile"]
            && [
                "genesis",
                "consensusParamsId",
                "consensusScheduleId",
                "nativeMinimalActivation",
                "configuredMinimalActivation",
                "nativePostStateRoot",
                "selectedDaa",
                "importEpoch",
                "virtualGeneration",
            ]
            .iter()
            .all(|key| self.document[*key] == other.document[*key])
    }

    /// Join the verified resident_job::intake result to this live payment
    /// before using it as the named service input. The wallet may already
    /// be at a later virtual DAA. Its verdict cannot advance the selected
    /// parent. This check does not replace local reservations or recheck().
    pub fn check_reinvestment_intake(&self, intake: &Value) -> io::Result<()> {
        let doc = &self.document;
        let selected = field::<u64>(&doc["selectedDaa"])?;
        let root = field::<Hash64>(&doc["nativePostStateRoot"])?;
        if self.query.tip == Hash64::default() || field::<Hash64>(&doc["selectedBlock"])? != self.query.tip
            || field::<Hash64>(&intake["selectedBlock"])? != self.query.tip
            || root == Hash64::default() || field::<Hash64>(&intake["nativePostStateRoot"])? != root
            || field::<u64>(&intake["selectedDaa"])? != selected
            || field::<u64>(&intake["importEpoch"])? != field::<u64>(&doc["importEpoch"])?
            || field::<u64>(&intake["virtualGeneration"])? != field::<u64>(&doc["virtualGeneration"])?
        {
            return Err(bad("service payment and Job intake publications differ; repeat both reads"));
        }
        if self.query.successor.is_some() || !self.source.coinbase || !self.source.live || self.change.is_some() {
            return Err(bad("service payment is not a live source; reconcile the original spend"));
        }
        if self.progress["maturityFloorReached"] != true
            || field::<u64>(&self.progress["coinbaseMaturityDaa"])? > selected
        {
            return Err(bad("service payment maturity is not confirmed at the selected parent; recheck the same output"));
        }
        Ok(())
    }

    /// A wallet candidate is not signing authority. The particular Job must
    /// still satisfy its source allowlist, independent fee, collateral and caps.
    pub fn check_wallet(&self, source: Option<WalletEntry<'_>>, change: Option<WalletEntry<'_>>) -> io::Result<Value> {
        let status = |entry: Option<WalletEntry<'_>>| {
            entry.map(|coin| {
                json!({
                    "mature": coin.mature, "bonded": coin.bonded,
                    "reserved": coin.reserved, "pendingSpend": coin.pending_spend
                })
            })
        };
        let source_available = check_output(self.source, self.query.recipient, source)?;
        let change_available = match self.change {
            Some(c) => check_output(c, self.query.recipient, change)?,
            None if change.is_none() => false,
            _ => return Err(bad("unexpected service payment change")),
        };
        Ok(json!({
            "paymentBodyChecked":true,
            "directJobCarrierChecked":self.change.is_some(),
            "sourceWallet":status(source),
            "changeWallet":status(change),
            "sourceSelectable":source_available,
            "changeSelectable":change_available,
            "spendingAuthorized":false,
        }))
    }

    /// Call after a separate wallet page walk to reject mixed publications,
    /// including a reorg back to the same sink or a concurrent import.
    pub async fn recheck(&self, client: &(impl RpcApi + ?Sized), params: &Params) -> io::Result<()> {
        if IncomeContract::from_params(params, field(&self.document["selectedDaa"])?)?
            .query_view(client, self.query)
            .await
            .map_err(|e| io::Error::other(e.to_string()))?
            != self.document
            || client.get_sink().await.map_err(|e| io::Error::other(e.to_string()))?.sink != self.query.tip
        {
            return Err(bad("service payment publication changed during review"));
        }
        Ok(())
    }
}

pub async fn read_service_income(client: &(impl RpcApi + ?Sized), params: &Params, q: Query) -> io::Result<Income> {
    let resident = params.palw_resident_service_v3.ok_or_else(|| bad("resident service is not configured"))?;
    let (document, source, change, progress) =
        IncomeContract::from_params(params, resident)?.read_progress(client, q).await.map_err(|e| io::Error::other(e.to_string()))?;
    Ok(Income { query: q, document, source, change, progress })
}

/// Collect the distinct live payment outputs for one recipient and selected
/// publication. Never sum one pooled output per Claim, or count change as
/// freshly earned income. Wallet reservations must still be checked separately.
pub fn unique_live_payments(incomes: &[Income]) -> io::Result<Vec<Output>> {
    use std::collections::{HashMap, HashSet};
    let Some(first) = incomes.first() else { return Ok(vec![]) };
    let mut seen = HashMap::new();
    let mut claims = HashMap::new();
    let mut successors = HashSet::new();
    let mut changes = HashSet::new();
    let mut result = vec![];
    for i in incomes {
        if i.query.recipient != first.query.recipient || !first.same_publication(i) {
            return Err(bad("service payments span recipients or publications"));
        }
        let s = &i.document["state"];
        let id = field::<Hash64>(&s["incomeId"])?;
        let entry = (id, i.source, i.change, i.query.successor, &s["paymentAcceptingBlock"], &s["directSpend"], &s["contributions"]);
        if let Some(previous) = seen.insert(i.source.point, entry) {
            if previous != entry {
                return Err(bad("conflicting service payment for one outpoint"));
            }
            continue;
        }
        // Each checked direct Job carrier has exactly one input and one
        // change output. It cannot consume two distinct service payments.
        match (i.query.successor, i.change, i.source.live) {
            (Some(offer), Some(change), false) if successors.insert(offer) && changes.insert(change.point) => {}
            (None, None, true) => {}
            _ => return Err(bad("direct Job carrier or change overlaps another payment")),
        }
        for c in s["contributions"].as_array().ok_or_else(|| bad("missing service contributions"))? {
            if claims.insert(field::<Hash64>(&c["claim"])?, i.source.point).is_some() {
                return Err(bad("one service contribution appears in multiple outputs"));
            }
        }
        if i.source.live {
            result.push(i.source);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn sample(claim: Hash64) -> Income {
        let query = Query { tip: h(1), claim, recipient: h(2), successor: None };
        let source = Output { point: TransactionOutpoint::new(h(3), 0), amount: 90, daa: 120, coinbase: true, live: true };
        let document = json!({"virtualGeneration":"4","state":{"incomeId":h(4),"paymentAcceptingBlock":h(5),
            "claim":claim,"contributions":[{"claim":h(6),"serviceSompi":"40"},{"claim":h(7),"serviceSompi":"50"}]}});
        Income { query, source, document, change: None, progress:Value::Null }
    }

    #[test]
    fn pooled_coinbase_is_counted_once_and_requires_the_exact_output() {
        let first = sample(h(6));
        let second = sample(h(7));
        let source = first.source;
        assert_eq!(unique_live_payments(&[first, second]).unwrap(), vec![source]);
        let mut partial = sample(h(6));
        partial.source.amount = 40;
        assert!(unique_live_payments(&[sample(h(7)), partial]).is_err());
    }

    #[test]
    fn income_observations_cannot_mix_reorgs_or_reassign_a_share() {
        let mut second = sample(h(7));
        second.document["virtualGeneration"] = json!("5");
        assert!(unique_live_payments(&[sample(h(6)), second]).is_err());
        let mut second = sample(h(7));
        second.document["state"]["paymentAcceptingBlock"] = json!(h(8));
        assert!(unique_live_payments(&[sample(h(6)), second]).is_err());
        let mut second = sample(h(7));
        second.source.point.index = 1;
        second.document["state"]["incomeId"] = json!(h(8));
        assert!(unique_live_payments(&[sample(h(6)), second]).is_err());
    }

    #[test]
    fn publication_and_contributions_are_checked_before_deduplication() {
        let first = sample(h(6));
        let mut other = sample(h(7));
        assert!(first.same_publication(&other));
        other.document["importEpoch"] = json!("9");
        assert!(!first.same_publication(&other));
        let mut other = sample(h(7));
        other.document["state"]["contributions"][0]["serviceSompi"] = json!("41");
        assert!(unique_live_payments(&[first, other]).is_err());
    }

    #[test]
    fn distinct_payments_cannot_claim_the_same_single_input_job_or_change() {
        fn spent(n: u64, offer: u64, change: u64) -> Income {
            let mut income = sample(h(n));
            income.query.successor = Some(h(offer));
            income.source.point = TransactionOutpoint::new(h(n + 10), 0);
            income.source.live = false;
            income.document["state"]["incomeId"] = json!(h(n + 20));
            income.document["state"]["contributions"] = json!([{"claim":h(n),"serviceSompi":"90"}]);
            income.change = Some(Output {
                point: TransactionOutpoint::new(h(change), 0), amount: 85, daa: 150, coinbase: false, live: true,
            });
            income
        }
        assert!(unique_live_payments(&[spent(1, 31, 41), spent(2, 31, 42)]).is_err());
        assert!(unique_live_payments(&[spent(1, 31, 41), spent(2, 32, 41)]).is_err());
        assert!(unique_live_payments(&[spent(1, 31, 41), spent(2, 32, 42)]).unwrap().is_empty());
        assert!(unique_live_payments(&[spent(1, 31, 41), spent(1, 31, 41)]).unwrap().is_empty());
    }

    #[test]
    fn reinvestment_requires_the_same_resident_cut_and_selected_maturity() {
        let mut income = sample(h(6));
        let intake = json!({"selectedBlock":h(1),"selectedDaa":"130","candidateDaa":"141",
            "nativePostStateRoot":h(9),"importEpoch":"8","virtualGeneration":"9007199254740993"});
        income.document.as_object_mut().unwrap().extend(intake.as_object().unwrap().clone());
        income.progress = json!({"coinbaseMaturityDaa":"130","maturityFloorReached":true});
        income.check_reinvestment_intake(&intake).unwrap();
        for (key, value) in [
            ("selectedBlock",json!(h(11))), ("nativePostStateRoot",json!(h(10))),
            ("importEpoch",json!("9")), ("virtualGeneration",json!("9007199254740992")),
            ("selectedDaa",json!("141")), ("selectedDaa",json!("0130")),
        ] {
            let mut other = intake.clone();
            other[key] = value;
            assert!(income.check_reinvestment_intake(&other).is_err(), "{key}");
            other[key] = Value::Null;
            assert!(income.check_reinvestment_intake(&other).is_err(), "{key}");
        }
        // The wallet's virtual clock may already have reached the floor.
        // Keep that observation independent from the selected payment cut.
        let entry = UtxoEntry::new(90, p2pkh_mldsa87_spk(&income.query.recipient.as_bytes()), 120, true);
        let coin = WalletEntry { point:income.source.point, entry:&entry, mature:true, bonded:false, reserved:false, pending_spend:false };
        income.progress = json!({"coinbaseMaturityDaa":"131","maturityFloorReached":false});
        assert_eq!(income.check_wallet(Some(coin), None).unwrap()["sourceSelectable"], true);
        assert!(income.check_reinvestment_intake(&intake).is_err());
        income.progress["maturityFloorReached"] = json!(true);
        assert!(income.check_reinvestment_intake(&intake).is_err());
        income.progress["coinbaseMaturityDaa"] = Value::Null;
        assert!(income.check_reinvestment_intake(&intake).is_err());
        income.progress["coinbaseMaturityDaa"] = json!("130");
        income.source.live = false;
        assert!(income.check_reinvestment_intake(&intake).is_err());
    }

    #[test]
    fn payment_must_match_wallet_maturity_locks_and_pending_spends() {
        let i = sample(h(6));
        let entry = UtxoEntry::new(90, p2pkh_mldsa87_spk(&i.query.recipient.as_bytes()), 120, true);
        let candidate = || WalletEntry {
            point: i.source.point,
            entry: &entry,
            mature: true,
            bonded: false,
            reserved: false,
            pending_spend: false,
        };
        assert!(i.check_wallet(None, None).is_err());
        let good = i.check_wallet(Some(candidate()), None).unwrap();
        assert_eq!(good["sourceSelectable"], true);
        assert_eq!(good["spendingAuthorized"], false);
        for w in [
            WalletEntry { mature: false, ..candidate() },
            WalletEntry { bonded: true, ..candidate() },
            WalletEntry { reserved: true, ..candidate() },
            WalletEntry { pending_spend: true, ..candidate() },
        ] {
            assert_eq!(i.check_wallet(Some(w), None).unwrap()["sourceSelectable"], false);
        }
        let wrong = UtxoEntry::new(90, entry.script_public_key.clone(), 119, true);
        assert!(i.check_wallet(Some(WalletEntry { entry: &wrong, ..candidate() }), None).is_err());
    }

    #[test]
    fn accepted_job_consumes_the_source_even_after_change_is_spent() {
        let mut i = sample(h(6));
        i.query.successor = Some(h(8));
        i.source.live = false;
        let change = Output { point: TransactionOutpoint::new(h(9), 0), amount: 80, daa: 150, coinbase: false, live: true };
        i.change = Some(change);
        let entry = UtxoEntry::new(80, p2pkh_mldsa87_spk(&i.query.recipient.as_bytes()), 150, false);
        let observed =
            || WalletEntry { point: change.point, entry: &entry, mature: true, bonded: false, reserved: false, pending_spend: false };
        assert!(i.check_wallet(None, None).is_err());
        let review = i.check_wallet(None, Some(observed())).unwrap();
        assert_eq!(review["sourceSelectable"], false);
        assert_eq!(review["changeSelectable"], true);
        i.change = Some(Output { live: false, ..change });
        assert!(i.check_wallet(None, Some(observed())).is_err());
        let review = i.check_wallet(None, None).unwrap();
        assert_eq!(review["changeSelectable"], false);
        assert_eq!(review["directJobCarrierChecked"], true);
        assert!(unique_live_payments(&[i]).unwrap().is_empty());
    }
}
