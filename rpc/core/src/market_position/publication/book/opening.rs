//! Read the listing's own selected header under the caller's publication
//! guard. The DAA comparison alone cannot establish the opening contract.
mod control;
use super::*;
use kaspa_consensus_core::errors::consensus::ConsensusError;

fn unavailable(e: &RpcError, block: Hash64) -> bool {
    match e {
        RpcError::ConsensusError(
            ConsensusError::BlockNotFound(h) | ConsensusError::HeaderNotFound(h) | ConsensusError::MissingData(h),
        ) => *h == block,
        RpcError::General(msg) | RpcError::RpcSubsystem(msg) => [
            format!("cannot find full block {block}"),
            format!("cannot find header {block}"),
            format!("some data is missing for block {block}"),
            "Not implemented".into(),
        ]
        .contains(msg),
        RpcError::ConsensusInTransitionalIbdState => false,
        _ => e.diagnostic().is_some_and(|d| matches!(d.code, DiagnosticCode::NativeUnavailable | DiagnosticCode::Unsupported)),
    }
}

fn review(book: &Value, block: Hash64, opened: Option<u64>, activation: Option<u64>) -> Check<Value> {
    let at = number(&book["selectedDaa"])?;
    let market = &book["market"];
    check(
        book["status"] == "provisional"
            && hash(&market["listingBlock"])? == block
            && market["model"] == book["model"]
            && activation.is_none_or(|h| h <= at)
            && opened.is_none_or(|n| n <= at && (book["selectedBlock"] != json!(block) || n == at)),
    )?;
    if market["marketRules"] == "T13-MARKET-1" {
        check(opened.zip(activation).is_none_or(|(n, h)| n >= h))?;
        control::check_draw(market)?;
    }
    Ok(json!({"kind":"moe3-selected-listing-origin-v1","model":book["model"],"listingBlock":block,
        "openedMs":market["openedMs"],"selectedBlock":book["selectedBlock"],"selectedRoot":book["selectedRoot"],
        "importEpoch":book["importEpoch"],"virtualGeneration":book["virtualGeneration"],
        "openingDaa":opened.map(|n|n.to_string()),"t13ActivationDaa":activation.map(|n|n.to_string()),
        "openingAtOrAfterActivation":opened.zip(activation).map(|(n,h)|n>=h),
        "individualRulesVerified":null,"orderAuthorized":false}))
}

impl PositionPublication {
    /// Both results belong to the same read. Bracket the operation with
    /// another publication and a live connection check, as for owner_book.
    pub async fn owner_book_with_opening(
        &self,
        client: &(impl RpcApi + ?Sized),
        owner: Hash64,
        account: &crate::GetMoe3PositionResponse,
        reserved: Option<u128>,
        params: Option<&Params>,
    ) -> RpcResult<(Option<Value>, Option<Value>)> {
        let Some(book) = self.owner_book(client, owner, account, reserved, params).await? else { return Ok((None, None)) };
        if book["status"] != "provisional" {
            return Ok((Some(book), None));
        }
        let bad = || diagnostic(self.tip, true);
        let at = self.selected_daa().ok_or_else(bad)?;
        let activation =
            params.filter(|p| p.t13_market_1_at(at)).and_then(|p| p.palw_tx_profile_at(at)).map(|p| p.activation_daa);
        // A history-only profile may expose a retained v7 observation.
        // Leave its activation unknown until the local intake cut is active.
        let block = hash(&book["market"]["listingBlock"]).map_err(|_| bad())?;
        let opened = match crate::market_action::selected_header(client, block).await {
            Ok((true, _, header)) => Some(header.daa_score),
            Ok((false, _, _)) => return Err(diagnostic(self.tip, false)),
            Err(e) if unavailable(&e, block) => None,
            Err(e) => return Err(e),
        };
        let origin = review(&book, block, opened, activation).map_err(|_| bad())?;
        Ok((Some(book), Some(origin)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn listing_origin_uses_its_own_inclusive_boundary_and_preserves_unknowns() {
        let h = Hash64::from_u64_word;
        let at = 9_007_199_254_740_993u64;
        let mut book = json!({"status":"provisional","model":h(1),"selectedBlock":h(2),"selectedDaa":at.to_string(),
            "market":{"model":h(1),"listingBlock":h(3),"openedMs":"0"}});
        for (opened, activation, expected) in [
            (Some(at), Some(at), json!(true)),
            (Some(at - 1), Some(at), json!(false)),
            (Some(0), Some(0), json!(true)),
            (None, Some(at), Value::Null),
            (Some(at), None, Value::Null),
        ] {
            let r = review(&book, h(3), opened, activation).unwrap();
            assert_eq!(r["openingAtOrAfterActivation"], expected);
            assert_eq!(r["openingDaa"], json!(opened.map(|n| n.to_string())));
            assert_eq!(r["individualRulesVerified"], Value::Null);
        }
        assert!(review(&book, h(4), Some(at), None).is_err());
        assert!(review(&book, h(3), Some(at + 1), None).is_err());
        book["selectedBlock"] = json!(h(3));
        assert!(review(&book, h(3), Some(at - 1), None).is_err());
        assert!(unavailable(&RpcError::ConsensusError(ConsensusError::HeaderNotFound(h(3))), h(3)));
        assert!(!unavailable(&RpcError::ConsensusError(ConsensusError::HeaderNotFound(h(4))), h(3)));
        assert!(unavailable(&RpcError::General("Not implemented".into()), h(3)));
        assert!(!unavailable(&RpcError::ClientRequestTimeout, h(3)));
        assert!(!unavailable(&RpcError::ConsensusInTransitionalIbdState, h(3)));
    }
}
