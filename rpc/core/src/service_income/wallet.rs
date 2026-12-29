//! Payment and direct Job reads must use the same selected publication even
//! when the selected block is unchanged during a virtual merge or reimport.
use super::{
    IncomeContract, Query, VIEW, id,
    receipt::{Output, verify_receipt},
};
use crate::{
    GetPalwFenceScheduleRequest,
    api::rpc::RpcApi,
    error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError},
};
use kaspa_consensus_core::{Hash64, network::NetworkId};
use serde_json::Value;

fn failure(code: DiagnosticCode, retry: RetryClass, reason: &str) -> RpcError {
    RpcError::Diagnostic(Box::new(RpcDiagnostic::new(code, retry, reason.into())))
}

fn invalid(reason: &str) -> RpcError {
    failure(DiagnosticCode::InvalidRequest, RetryClass::Never, reason)
}

fn changed() -> RpcError {
    failure(DiagnosticCode::Conflict, RetryClass::Replan, "service payment publication changed during read")
}

fn same_publication(before: &Value, after: &Value, q: Query, sink: Hash64) -> Result<(), RpcError> {
    if sink != q.tip || before != after {
        return Err(changed());
    }
    Ok(())
}

impl IncomeContract {
    async fn protection(&self, client: &(impl RpcApi + ?Sized), q: Query) -> Result<Option<crate::gc2_protection::Sample>, RpcError> {
        if kaspa_consensus_core::pq_accounts::trust_anchor::checked_release(self.network, self.stage.genesis)
            .map_err(|_| changed())?.is_none() {
            return Ok(None);
        }
        let status = client.get_palw_node_status().await?;
        if status.genesis_hash != self.stage.genesis.to_string() {
            return Err(changed());
        }
        crate::gc2_protection::read(client, self.network, &status, Some(q.tip)).await
    }

    async fn checked_document(&self, client: &(impl RpcApi + ?Sized), q: Query) -> Result<Value, RpcError> {
        let key = q.encode();
        Query::decode(&key).map_err(|_| invalid("invalid service income query"))?;
        let reply = client.get_palw_fence_schedule(GetPalwFenceScheduleRequest { view: VIEW.into(), key }).await?;
        if !reply.available || !reply.found {
            return Err(failure(
                DiagnosticCode::NativeUnavailable,
                RetryClass::AfterStateChange,
                "no selected service income observation available",
            ));
        }
        self.check_reply(reply.now_daa, q, &reply.view_json).map_err(|_| {
            failure(
                DiagnosticCode::Corrupt,
                RetryClass::AfterRecovery,
                "service income differs from pinned contract or requested payment",
            )
        })
    }

    pub async fn query_view(&self, client: &(impl RpcApi + ?Sized), q: Query) -> Result<Value, RpcError> {
        let checked = self.checked_document(client, q).await?;
        self.protection(client, q).await?;
        Ok(checked)
    }

    pub async fn read(&self, client: &(impl RpcApi + ?Sized), q: Query) -> Result<(Value, Output, Option<Output>), RpcError> {
        let (doc, source, change, _) = self.read_progress(client, q).await?;
        Ok((doc, source, change))
    }

    /// Keep the raw document intact for the observer's final publication check.
    pub async fn read_progress(
        &self, client: &(impl RpcApi + ?Sized), q: Query,
    ) -> Result<(Value, Output, Option<Output>, Value), RpcError> {
        let before = self.protection(client, q).await?;
        let document = self.checked_document(client, q).await?;
        let (source, change, terms) =
            verify_receipt(client, q, &document, |daa| self.stage.profile.active_at(daa).then_some(self.stage.profile))
                .await
                .map_err(|_| {
                    failure(DiagnosticCode::NativeUnavailable, RetryClass::Replan, "cannot verify service receipt at the selected tip")
                })?;
        let after = self.checked_document(client, q).await?;
        same_publication(&document, &after, q, client.get_sink().await?.sink)?;
        if before != self.protection(client, q).await? {
            return Err(changed());
        }
        let progress = super::progress::selected(&document, source, self.maturity, terms)
            .map_err(|_| invalid("invalid service payment progress"))?;
        Ok((document, source, change, progress))
    }
}

fn subject(claim: &str, recipient: &str, successor: Option<&str>) -> Result<(Hash64, Hash64, Option<Hash64>), RpcError> {
    let parse = |s: &str| id(s).map_err(|_| invalid("invalid service income identifier"));
    let claim = parse(claim)?;
    let successor = successor.map(parse).transpose()?;
    if successor == Some(claim) {
        return Err(invalid("successor must identify a Job offer"));
    }
    Ok((claim, parse(recipient)?, successor))
}

/// Read only. The native wallet separately checks its own UTXO index, locks,
/// maturity, reservations and pending spends before reporting selectability.
pub async fn read_income_json(
    client: &(impl RpcApi + ?Sized),
    network: NetworkId,
    trusted_contract: &str,
    claim: &str,
    recipient: &str,
    successor: Option<&str>,
) -> Result<String, RpcError> {
    let (claim, recipient, successor) = subject(claim, recipient, successor)?;
    let contract =
        IncomeContract::from_trusted_json(trusted_contract, network).map_err(|_| invalid("invalid pinned income contract"))?;
    let q = Query { tip: client.get_sink().await?.sink, claim, recipient, successor };
    let (mut document, _, _, progress) = contract.read_progress(client, q).await?;
    document["serviceProgress"] = progress;
    Ok(document.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn browser_requires_exact_claim_recipient_and_optional_offer() {
        let [c, r, o] = [11, 12, 13].map(Hash64::from_u64_word);
        let [claim, recipient, offer] = [c, r, o].map(|id| id.to_string());
        assert_eq!(subject(&claim, &recipient, Some(&offer)).unwrap(), (c, r, Some(o)));
        assert_eq!(subject(&claim, &recipient, None).unwrap(), (c, r, None));
        for raw in ["".to_owned(), "0".repeat(128), claim.to_uppercase(), format!("{claim}/job/{offer}")] {
            assert!(subject(&raw, &recipient, None).is_err());
            assert!(subject(&claim, &raw, None).is_err());
            assert!(subject(&claim, &recipient, Some(&raw)).is_err());
        }
        assert!(subject(&claim, &recipient, Some(&claim)).is_err());
    }

    #[test]
    fn same_block_is_insufficient_after_reimport_or_spend() {
        let h = Hash64::from_u64_word;
        let q = Query { tip: h(1), claim: h(2), recipient: h(3), successor: None };
        let doc = json!({"selectedBlock":q.tip,"importEpoch":"7","virtualGeneration":"9007199254740993",
            "nativePostStateRoot":h(9),"state":{"sourceLive":true}});
        same_publication(&doc, &doc, q, q.tip).unwrap();
        assert!(same_publication(&doc, &doc, q, h(4)).is_err());
        for (key, value) in [
            ("importEpoch", json!("8")),
            ("virtualGeneration", json!("9007199254740992")),
            ("nativePostStateRoot", json!(h(8))),
            ("state", json!({"sourceLive":false})),
        ] {
            let mut stale = doc.clone();
            stale[key] = value;
            assert!(same_publication(&doc, &stale, q, q.tip).is_err());
        }
    }
}
