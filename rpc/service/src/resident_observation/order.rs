//! One order, one authenticated native publication and at most one retained
//! comparison point. This view has no authority to release external funds.
use super::{ConsensusApi, Hash64, Params, SETTLEMENT_VIEW, bad, input, payout, pending};
use serde_json::{Value, json};
use std::io::{self, ErrorKind};

type Anchor = (Hash64, Hash64);
const DISPLAY_FILLS: usize = 64;

fn decimal(v: &mut Value) {
    match v {
        Value::Array(values) => values.iter_mut().for_each(decimal),
        Value::Object(fields) => fields.values_mut().for_each(decimal),
        Value::Number(n) => *v = Value::String(n.to_string()),
        _ => {}
    }
}

fn snapshot(api: &dyn ConsensusApi, params: &Params, daa: u64, block: Hash64, order: Hash64) -> io::Result<Value> {
    // Publication and ancestry are checked separately. Read this block's
    // post-state directly, without walking all descendants for a cursor.
    payout::read(api, block, block, |state| {
        let at = state.last_point().ok_or(ErrorKind::WouldBlock)?.daa_score;
        let book = params.palw_market_book_at(at).ok_or(ErrorKind::WouldBlock)?;
        if Some(book) != params.palw_market_book_at(daa) || params.palw_tx_profile_at(at) != params.palw_tx_profile_at(daa) {
            return Err(pending("market snapshot belongs to another contract"));
        }
        let profile = params.isolated_gc2_profile_at(at).ok_or(ErrorKind::Unsupported)?;
        state.check_gc2_configured_state(params)?;
        if state.gc2_consensus_fault_receipt(profile.id())?.is_some() {
            return Err(bad("GC2 fault at market snapshot"));
        }
        let elapsed = state.batch_elapsed_ms().map_err(|_| bad("invalid market clock"))?.ok_or(ErrorKind::WouldBlock)?;
        let mut row = state.checked_auction_order(book, order).map_err(|_| bad("invalid market order"))?;
        decimal(&mut row);
        Ok(json!({"block":block,"root":state.state_root(),"daa":at.to_string(),"elapsedMs":elapsed.to_string(),"row":row}))
    })
}

fn terminal(row: &Value) -> bool {
    matches!(row["status"].as_str(), Some("closed" | "filled" | "cancelled" | "expired" | "self-match-prevented"))
}

fn fills(row: &Value) -> &[Value] {
    row["fills"].as_array().map_or(&[], Vec::as_slice)
}

fn trim(row: &mut Value) {
    if let Some(items) = row.get_mut("fills").and_then(Value::as_array_mut) {
        if items.len() > DISPLAY_FILLS {
            items.truncate(DISPLAY_FILLS);
            row["fillsTruncated"] = json!(true);
            // The client cannot reconcile an undisclosed part of this split.
            if let Some(fields) = row.as_object_mut() {
                fields.remove("executionSplit");
            }
        }
    }
}

fn complete(row: &Value) -> bool {
    row["fillsTruncated"] != true && fills(row).len() <= DISPLAY_FILLS
}

fn classify(latest: &mut Value, protected: &mut Value) -> io::Result<&'static str> {
    // Never transfer finality by order id, DAA, cumulative quantity or
    // sequence number. Compare the complete native result before labelling.
    let missing = latest["status"] == "not-found";
    let absent = protected["status"] == "not-found";
    if (terminal(protected) && latest != protected)
        || (missing && !absent)
        || (latest["fillsTruncated"] != true && protected["fillsTruncated"] != true && !fills(latest).starts_with(fills(protected)))
        || (latest["fillsTruncated"] != true
            && protected["fillsTruncated"] == true
            && fills(protected).iter().any(|f| !fills(latest).contains(f)))
    {
        return Err(bad("selected order contradicts the protected prefix"));
    }
    let label = if missing {
        "not-observed"
    } else if terminal(protected) && complete(protected) {
        "settled"
    } else {
        "provisional"
    };
    // Clients can verify only the protected legs actually carried in this
    // bounded reply. Do not use a hidden leg to promote a displayed fill.
    trim(protected);
    latest["settlement"] = json!(label);
    if let Some(items) = latest.get_mut("fills").and_then(Value::as_array_mut) {
        for item in items.iter_mut().take(DISPLAY_FILLS) {
            item["settlement"] = json!(if fills(protected).contains(item) {
                "settled"
            } else if protected["fillsTruncated"] == true {
                "unknown"
            } else {
                "provisional"
            });
        }
    }
    protected["settlement"] = json!(if absent {
        "not-observed"
    } else if terminal(protected) && complete(protected) {
        "settled"
    } else if terminal(protected) {
        "protected-incomplete"
    } else {
        "protected-open"
    });
    if let Some(items) = protected.get_mut("fills").and_then(Value::as_array_mut) {
        for item in items.iter_mut().take(DISPLAY_FILLS) {
            item["settlement"] = json!("settled");
        }
    }
    trim(latest);
    Ok(label)
}

fn comparison(mut previous: Value, latest: &Value, relation: &str) -> Value {
    let old = &previous["row"];
    let new = &latest["row"];
    let changed = old != new;
    let complete = complete(old) && complete(new);
    // Caller-supplied history need never have been selected. Report only
    // which retained results are absent, never why they were not accepted.
    let mut removed = Vec::new();
    let detached = matches!(relation, "off-branch" | "rolled-back");
    if detached && self::complete(new) {
        for (index, fill) in fills(old).iter().take(DISPLAY_FILLS).enumerate() {
            if !fills(new).contains(fill) {
                removed.push(index);
            }
        }
    }
    let receipt = (detached && old["clearing"] != new["clearing"]).then(|| old["clearing"]["receipt"].clone());
    trim(&mut previous["row"]);
    previous["row"]["settlement"] = json!("historical");
    json!({"relation":relation,"previous":previous,"rowChanged":changed,"removedFillIndices":removed,
        "fillComparisonComplete":complete,"removedClearingReceipt":receipt,"currentStatus":new["status"]})
}

fn compare(
    api: &dyn ConsensusApi,
    params: &Params,
    daa: u64,
    tip: Hash64,
    order: Hash64,
    anchor: Anchor,
    latest: &Value,
    settled: &Value,
) -> io::Result<Value> {
    let (block, root) = anchor;
    // Both endpoints were already authenticated for this publication. A
    // second history lookup could misreport a known row as unavailable.
    let protected = settled["block"] == json!(block);
    let previous = if block == tip {
        latest.clone()
    } else if protected {
        settled.clone()
    } else {
        snapshot(api, params, daa, block, order)?
    };
    if previous["root"] != json!(root) {
        return Err(input());
    }
    let relation = if block == tip {
        "same"
    } else if protected || api.palw_gc2_checked_ancestor_v1(block, tip)? {
        "extended"
    } else if api.palw_gc2_checked_ancestor_v1(tip, block)? {
        "rolled-back"
    } else {
        "off-branch"
    };
    Ok(comparison(previous, latest, relation))
}

pub(super) fn observe(
    api: &dyn ConsensusApi,
    params: &Params,
    daa: u64,
    tip: Hash64,
    order: Hash64,
    previous: Option<Anchor>,
) -> io::Result<Value> {
    params.palw_market_book_at(daa).and_then(|p| p.listing).ok_or(ErrorKind::Unsupported)?;
    let tx = params.palw_tx_profile_at(daa).ok_or(ErrorKind::Unsupported)?;
    let mut doc = json!({"kind":SETTLEMENT_VIEW,"version":1,"network":params.net.to_string(),"genesis":params.genesis.hash,
        "consensusParamsId":params.consensus_params_id(),"consensusScheduleId":params.consensus_schedule_id(),
        "profileId":tx.id(),"order":order,"tip":tip,"daa":daa.to_string(),"externalWithdrawalAuthorized":false,
        "previousAnchor":previous.map(|(block,root)|json!({"block":block,"root":root})),
        "latest":null,"safe":null,"settled":null,"comparison":null});
    let read = || -> io::Result<Value> {
        let first @ (generation, selected, confirmed) = api.palw_order_publication_v1()?;
        if selected != tip {
            return Err(pending("market publication moved"));
        }
        let result = (|| -> io::Result<_> {
            if !api.palw_gc2_checked_ancestor_v1(confirmed, tip)? {
                return Err(bad("invalid protected market prefix"));
            }
            let mut latest = snapshot(api, params, daa, tip, order)?;
            if latest["daa"] != daa.to_string() {
                return Err(bad("market snapshot DAA mismatch"));
            }
            let mut settled = if confirmed == tip { latest.clone() } else { snapshot(api, params, daa, confirmed, order)? };
            let change = match previous {
                None => Value::Null,
                Some(anchor) => match compare(api, params, daa, tip, order, anchor, &latest, &settled) {
                    Ok(change) => change,
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::NotFound | ErrorKind::Unsupported) => {
                        json!({"relation":"previous-unavailable","fillComparisonComplete":false})
                    }
                    Err(e) if e.kind() == ErrorKind::InvalidData => return Err(input()),
                    Err(e) => return Err(e),
                },
            };
            let status = classify(&mut latest["row"], &mut settled["row"])?;
            let mut answer = doc.clone();
            answer["generation"] = json!(generation.to_string());
            answer["status"] = json!(status);
            answer["safe"] = json!({"block":confirmed,"root":settled["root"]});
            answer["latest"] = latest;
            answer["settled"] = settled;
            answer["comparison"] = change;
            // Raw RPC users and typed clients must see the same lineage
            // rules. Recheck the publication below even on a contradiction.
            kaspa_consensus_core::palw_market_observation_v1::check_order_result(&answer, params, tip, order, previous)
                .map_err(bad)?;
            Ok(answer)
        })();
        if api.palw_order_publication_v1()? != first {
            return Err(pending("market generation changed"));
        }
        result
    };
    doc["status"] = match read() {
        Ok(answer) => return Ok(answer),
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::NotFound) => json!("pending"),
        Err(e) if e.kind() == ErrorKind::InvalidData => json!("safety-stop"),
        Err(e) => return Err(e),
    };
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::super::{Query, parse};
    use super::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn leg(i: u64) -> Value {
        json!({"block":h(7),"taker":h(4),"maker":h(5),"tradeSequence":"3","tradeIndex":i.to_string(),"tick":"9","feeSompi":"8"})
    }

    #[test]
    fn strict_pair_and_single_order_only() {
        let (tip, order, block, root) = (h(1), h(2), h(3), h(4));
        let key = format!("{tip}/{order}");
        let full = format!("{key}/{block}/{root}");
        assert_eq!(parse(SETTLEMENT_VIEW, &key).unwrap(), Query::Settlement { tip, order, previous: None });
        assert_eq!(parse(SETTLEMENT_VIEW, &full).unwrap(), Query::Settlement { tip, order, previous: Some((block, root)) });
        for invalid in [
            format!("{key}/{block}"),
            format!("{full}/"),
            format!("{key}/{block}/{}", Hash64::default()),
            format!("{}/{}", "A".repeat(128), order),
            key[..key.len() - 1].to_string(),
        ] {
            assert!(parse(SETTLEMENT_VIEW, &invalid).is_err());
        }
    }

    #[test]
    fn protected_fill_does_not_finalize_a_later_cancellation() {
        let mut latest = json!({"status":"cancelled","unfilledLots":"2","fills":[leg(0),leg(1)]});
        let mut protected = json!({"status":"partial","fills":[leg(0)]});
        assert_eq!(classify(&mut latest, &mut protected).unwrap(), "provisional");
        assert_eq!(latest["fills"][0]["settlement"], "settled");
        assert_eq!(latest["fills"][1]["settlement"], "provisional");
        let mut end = latest.clone();
        assert_eq!(classify(&mut latest, &mut end).unwrap(), "settled");
        assert_eq!(latest["status"], "cancelled");
        assert_eq!(latest, end);
    }

    #[test]
    fn changed_cost_or_order_cannot_reuse_finality() {
        let row = json!({"status":"partial","fills":[leg(0),leg(1)]});
        for field in ["block", "tick", "tradeIndex", "feeSompi"] {
            let mut altered = row.clone();
            altered["fills"][0][field] = json!("10");
            assert!(classify(&mut altered, &mut row.clone()).is_err());
            let old = json!({"row":row});
            let new = json!({"row":altered});
            for relation in ["off-branch", "rolled-back"] {
                let change = comparison(old.clone(), &new, relation);
                assert_eq!(change["removedFillIndices"], json!([0]));
                assert_eq!(change["rowChanged"], true);
            }
        }
        let mut reversed = row.clone();
        reversed["fills"].as_array_mut().unwrap().reverse();
        assert!(classify(&mut reversed, &mut row.clone()).is_err());
    }

    #[test]
    fn auction_rows_do_not_acquire_a_spurious_null_fill_list() {
        for status in ["not-found", "cancelled", "closed", "open"] {
            let mut latest = json!({"status":status});
            let mut safe = latest.clone();
            classify(&mut latest, &mut safe).unwrap();
            assert!(latest.get("fills").is_none() && safe.get("fills").is_none());
            let old = comparison(json!({"row":latest}), &json!({"row":safe}), "same");
            assert!(old["previous"]["row"].get("fills").is_none());
        }
    }

    #[test]
    fn bounded_or_missing_history_is_not_revocation_or_full_settlement() {
        let mut new = json!({"status":"filled","fills":[leg(1)],"fillsTruncated":true});
        let mut old = json!({"status":"partial","fills":[leg(0)],"fillsTruncated":true});
        let change = comparison(json!({"row":old}), &json!({"row":new}), "off-branch");
        assert_eq!(change["fillComparisonComplete"], false);
        assert_eq!(change["removedFillIndices"], json!([]));
        assert_eq!(classify(&mut new, &mut old).unwrap(), "provisional");
        assert_eq!(new["fills"][0]["settlement"], "unknown");
        let mut missing = json!({"status":"not-found"});
        assert_eq!(classify(&mut missing.clone(), &mut missing).unwrap(), "not-observed");
        let mut end = json!({"status":"filled","fills":(0..=DISPLAY_FILLS as u64).map(leg).collect::<Vec<_>>()});
        end["executionSplit"] = json!({"makerLots":65});
        assert_eq!(classify(&mut end.clone(), &mut end).unwrap(), "provisional");
        assert!(end.get("executionSplit").is_none());
        assert_eq!(fills(&end).len(), DISPLAY_FILLS);
        assert_eq!(end["fillsTruncated"], true);
    }

    #[test]
    fn integers_survive_json_clients_and_clearing_changes_are_explicit() {
        let mut old = json!({"row":{"status":"closed","clearing":{"receipt":h(1),"priceSompi":u64::MAX}}});
        decimal(&mut old);
        assert_eq!(old["row"]["clearing"]["priceSompi"], u64::MAX.to_string());
        let new = json!({"row":{"status":"not-found"}});
        assert_eq!(comparison(old, &new, "off-branch")["removedClearingReceipt"], json!(h(1)));
    }
}
