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
    source: Output,
    change: Option<Output>,
}

impl Income {
    pub fn document(&self) -> &Value {
        &self.document
    }
    pub fn source(&self) -> Output {
        self.source
    }
    pub fn change(&self) -> Option<Output> {
        self.change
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
    let (document, source, change) =
        IncomeContract::from_params(params, resident)?.read(client, q).await.map_err(|e| io::Error::other(e.to_string()))?;
    Ok(Income { query: q, document, source, change })
}

/// Collect the distinct live payment outputs for one recipient and selected
/// publication. Never sum one pooled output per Claim, or count change as
/// freshly earned income. Wallet reservations must still be checked separately.
pub fn unique_live_payments(incomes: &[Income]) -> io::Result<Vec<Output>> {
    use std::collections::HashMap;
    let Some(first) = incomes.first() else { return Ok(vec![]) };
    let mut seen = HashMap::new();
    let mut claims = HashMap::new();
    let mut result = vec![];
    for i in incomes {
        if i.query.recipient != first.query.recipient
            || i.query.tip != first.query.tip
            || [
                "genesis",
                "consensusParamsId",
                "consensusScheduleId",
                "nativePostStateRoot",
                "selectedDaa",
                "importEpoch",
                "virtualGeneration",
            ]
            .iter()
            .any(|k| i.document[*k] != first.document[*k])
        {
            return Err(bad("service payments span recipients or publications"));
        }
        let s = &i.document["state"];
        let id = field::<Hash64>(&s["incomeId"])?;
        if let Some(previous) = seen.insert(i.source.point, (id, i.source, i.change, &s["paymentAcceptingBlock"], &s["directSpend"])) {
            if previous != (id, i.source, i.change, &s["paymentAcceptingBlock"], &s["directSpend"]) {
                return Err(bad("conflicting service payment for one outpoint"));
            }
            continue;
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
        Income { query, source, document, change: None }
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
