//! Projection of a single selected GC2CRT03 record. The caller verifies
//! the Original in this carriage and fences publication and connection
//! changes around the entire read. The projection grants no release right.
use super::{Hash64, Value, bad, io, json};
use kaspa_consensus_core::{
    palw_gc2::court_v3::{Failure, MaterialAccount, Window},
    palw_state_v2::{CourtPointV3, PalwChainStateV2},
    tx::TransactionOutpoint,
};

// Bound each nested series entry, but compute totals across the full account.
const DISPLAY: usize = kaspa_consensus_core::palw_gc2::court_v3::upload::DISPLAYED_FILINGS;
mod dispatch;
pub use dispatch::{batch::court_failure_display_v3, court_storage_with_funding_v3, selected_court_with_payments_v3};
mod filings;
pub use filings::{court_storage_page_v3, selected_court_storage_v3};
mod payments;
mod sources;

fn point(p: CourtPointV3) -> Value {
    json!({"block":p.block,"daa":p.daa.to_string(),"ms":p.ms.to_string()})
}

fn reference((p, id): (CourtPointV3, Hash64)) -> Value {
    let mut v = point(p);
    v["id"] = json!(id);
    v
}

fn output(o: TransactionOutpoint) -> Value {
    json!({"transactionId":o.transaction_id,"index":o.index})
}

fn materials(account: &MaterialAccount, turn: impl Fn(Hash64) -> io::Result<Option<(u64, u64, Option<u64>)>>) -> io::Result<Value> {
    // The native reader has deduplicated shared fees by transaction.
    // Never infer an actor's cost from the number of requested coordinates.
    let paid = account.paid()?;
    let unresolved = account.duties.values().filter(|d| d.reply.is_none() && d.inconclusive.is_none());
    let pending = unresolved.clone().count();
    let deadline = unresolved.map(|d| d.deadline_exclusive_daa).min();
    let duties: Vec<_> = account
        .duties
        .iter()
        .take(DISPLAY)
        .map(|(actor, d)| {
            let end = d.deadline_exclusive_daa;
            let slot = turn(*actor)?;
            if d.requested.daa >= end || d.reply.is_some_and(|p| p.daa >= end)
                || slot.is_some_and(|(start, through, retry)| start > through ||
                    retry.is_some_and(|r| r <= start || r > through || r >= end || d.reply.is_some()))
            {
                return Err(bad("material response differs from original interval"));
            }
            Ok(json!({"actor":actor,"offence":d.offence,"bond":output(d.bond.0),"lot":d.lot.to_string(),
            "deadlineExclusiveDaa":end.to_string(),
            "turn":slot.map(|(start,through,retry)|json!({"firstDaa":start.to_string(),"throughDaa":through.to_string(),
                "retryDaa":retry.map(|v|v.to_string())})),
            "requested":point(d.requested),"reply":d.reply.map(point),"inconclusive":d.inconclusive.map(point)}))
        })
        .collect::<io::Result<_>>()?;
    let charges: Vec<_> = account.charges.iter().take(DISPLAY).map(|(tx,c)| {
        json!({"transactionId":tx,"block":c.block,"input":output(c.input),"payer":c.payer,"amountSompi":c.amount.to_string(),
            "response":c.response,"reference":c.reference})
    }).collect();
    Ok(json!({"paidSompi":paid.to_string(),"pending":pending != 0,"pendingCount":pending.to_string(),
        "earliestPendingDeadlineExclusiveDaa":deadline.map(|v|v.to_string()),
        "dutyCount":account.duties.len().to_string(),"chargeCount":account.charges.len().to_string(),
        "complete":duties.len()==account.duties.len() && charges.len()==account.charges.len(),
        "responseFunding":account.responses.as_ref().map(payments::responses),
        "duties":duties,"charges":charges}))
}

fn window(w: Window) -> Value {
    json!({"block":w.origin.block,"group":w.origin.group,"order":w.origin.order,
        "ms":w.origin.ms.to_string(),"noticeEndMs":w.notice_end.to_string(),"resolveEndMs":w.resolve_end.to_string()})
}

// Replies at the lock still precede the sweep. Neither threshold creates
// a new event by itself. Require the corresponding selected record.
fn matches_cut(now: u64, publication: u64, lock: u64, published: bool, missed: Option<u64>, locked: Option<u64>) -> bool {
    publication < lock
        && match missed {
            Some(t) => !published && publication < t && t <= now,
            None => published || now <= publication,
        }
        && match locked {
            Some(t) => lock <= t && t <= now && (published || missed.is_some_and(|m| m <= t)),
            None => now < lock,
        }
}

/// Absence of a selected v3 entry is not a zero-fee or completed account.
/// Never consult the current registration or a local delivery log instead.
pub fn selected_court_v3(
    state: &PalwChainStateV2,
    claim: Hash64,
    reservation: Hash64,
    original: Hash64,
    work: Option<Hash64>,
) -> io::Result<Option<Value>> {
    inspect_court_v3(state, claim, reservation, original, work, |_, _, _, _| Ok(()))
}

fn inspect_court_v3(
    state: &PalwChainStateV2,
    claim: Hash64,
    reservation: Hash64,
    original: Hash64,
    work: Option<Hash64>,
    inspect: impl FnOnce(&kaspa_consensus_core::palw_gc2::court_v3::upload::Book, Option<CourtPointV3>, Option<CourtPointV3>, Option<dispatch::batch::ExpectedBatch>) -> io::Result<()>,
) -> io::Result<Option<Value>> {
    let Some(row) = state.gc2_selected_court_v3(claim)? else { return Ok(None) };
    if row.claim != claim || row.reservation != reservation || row.original.block != original || Some(row.work) != work {
        return Err(bad("GC2CRT03 differs from the selected Original or its reservation"));
    }
    let contract = state.gc2_court_registration_v3(reservation)?.ok_or_else(|| bad("missing GC2CRT03 original limits"))?;
    let limits = contract.limits;
    let account = state.gc2_court_material_account_v3(claim)?.ok_or_else(|| bad("missing selected GC2CRT03 account"))?;
    let selected_ms = state.selected_rate_clock_ms()?.ok_or_else(|| bad("missing selected GC2CRT03 clock"))?;
    // The absence of a missed cut after T_pub is valid only with the
    // selected economic receipt. A certificate alone is insufficient.
    let (journal, ordinary) = state.gc2_court_service_basis_v3(claim)?.unzip();
    let times = journal.as_ref().map(|book| &book.times);
    let published = times.as_ref().is_some_and(|t| t.economic.is_some());
    let deposits = match (&journal, account.failure) {
        (Some(book), Some(f)) => Some(book.failure_deposits(&contract.sources, &contract.failure, f)?),
        _ => None,
    };
    let publication = if let Some(book) = &journal {
        let t = &book.times;
        t.check()?;
        let g14 = t.g14.ok_or_else(|| bad("missing first G14 supply position"))?;
        if t.claim != claim
            || t.original != original
            || t.limits != limits
            || t.clock > selected_ms
            || row.g14.is_none_or(|(a, _)| a.ms > g14.origin.ms)
            || t.economic.is_some_and(|w| {
                row.certificate
                    .is_none_or(|(c, id)| c.block == w.origin.block || c.ms > w.origin.ms || t.certified.map(|v| v.0) != Some(id))
            })
        {
            return Err(bad("publication differs from selected GC2CRT03 approval or certificate"));
        }
        let batch=match (&deposits,account.failure) {
            (Some(amounts), Some(f)) if amounts.values().any(|d|d.at_failure.is_some()) => {
                Some(dispatch::batch::ExpectedBatch::new(&contract,f,book,amounts)?)
            }
            _=>None,
        };
        inspect(book, row.missed.map(|(p, _)| p), account.failure.as_ref().and_then(|f| f.lock),batch)?;
        Some(json!({"manifest":t.manifest,"lease":t.lease,"g14":window(g14),
            "economic":t.economic.map(window),"maxParts":limits.max_parts()?,"filings":filings::project(book, deposits.as_ref())?}))
    } else {
        None
    };
    let unresolved = account.failure.as_ref().map_or(0, |f| f.inconclusive_at_lock);
    if row.original.ms > selected_ms
        || !matches_cut(
            selected_ms,
            limits.publication_ms,
            limits.lock_ms,
            published,
            row.missed.map(|(p, _)| p.ms),
            row.locked.map(|p| p.ms),
        )
    {
        return Err(bad("selected GC2CRT03 clock differs from its recorded cuts"));
    }
    let mut report = materials(&account, |actor| {
        let interval = state.qf1_material_request_turn(claim, actor);
        let retry = state.qf1_material_retry_turn(claim, actor);
        if retry.is_some_and(|r| interval.is_none() || state.qf1_reserved_material_turn_at(r) != Some((claim, actor))) {
            return Err(bad("material retry differs from selected reservation"));
        }
        Ok(interval.map(|(start, through)| (start, through, retry)))
    })?;
    let missed = row.missed.map(|(at, failure)| {
        let mut v = point(at);
        v["reason"] = json!(match failure {
            Failure::NotCertified => "notCertified",
            Failure::CertifiedUnsettled => "certifiedUnsettled",
            Failure::Inconclusive => "inconclusive",
        });
        v
    });
    let inventory = account.failure.map(|f| {
        let booked = journal.as_ref().map(|book| &book.spent);
        let earlier = deposits.iter().flat_map(|rows| rows.iter())
            .filter_map(|(&source, d)| d.at_failure.is_some().then_some(source)).collect();
        let mut inventory = sources::project(&contract.failure, &contract.sources, f, booked)?;
        inventory["fundingAtCut"] = sources::original_order(&contract.sources, booked, &earlier, f.lock == Some(f.fixed))?;
        Ok::<_, io::Error>(inventory)
    }).transpose()?;
    let recoveries = if row.adverse.is_some() {
        let pairs = state.gc2_court_recoveries_v3(claim)?.ok_or_else(||bad("missing Court recovery records"))?;
        Some(payments::recoveries(&pairs)?)
    } else {
        None
    };
    let subject = json!({
        "ordinaryBasis":ordinary.map(|b| json!({"id":b.id,"counts":b.counts.map(|n|n.to_string())})),
        "materialBasis":account.fee_basis_v3(claim)?.map(|f| f.basis),
        "recoveries":recoveries,
        "failureSources":inventory,
        "claim":claim,"reservation":reservation,"work":row.work,"original":point(row.original),
        "g14":row.g14.map(reference),"certificate":row.certificate.map(reference),
        "locked":row.locked.map(point),"missed":missed,"adverse":row.adverse.map(|(at,_)|point(at)),
        "selectedMs":selected_ms.to_string(),"lockMs":limits.lock_ms.to_string(),"publicationMs":limits.publication_ms.to_string(),
        "protectedUntilMs":limits.protected_until_ms.to_string(),
        "leaseUntilMs":limits.lease_until_ms.to_string(),
        "retainedUntilMs":limits.retained_until_ms.to_string(),
        "publication":publication,"inconclusiveCount":unresolved.to_string()
    });
    if let (Value::Object(into), Value::Object(fields)) = (&mut report, subject) {
        into.extend(fields);
    }
    Ok(Some(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        palw_gc2::court_v3::{MaterialCharge, MaterialDuty},
        palw_state_v2::PalwBondKeyV2,
    };
    fn h(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }
    fn out(n: u8) -> TransactionOutpoint {
        TransactionOutpoint { transaction_id: h(n), index: 1 }
    }

    #[test]
    fn publication_is_inclusive_and_lock_requires_a_selected_sweep() {
        let check = |now, missed, locked| matches_cut(now, 10, 15, false, missed, locked);
        assert!(check(10, None, None));
        assert!(!check(10, Some(10), None));
        assert!(!check(11, None, None));
        assert!(check(14, Some(11), None));
        assert!(!check(14, Some(11), Some(15)));
        assert!(!check(15, Some(11), None));
        assert!(check(15, Some(15), Some(15)));
        assert!(!check(17, Some(17), Some(16)));
        assert!(!check(17, Some(16), Some(18)));
    }

    #[test]
    fn a_selected_economic_publication_survives_the_cut_and_jump_to_lock() {
        assert!(matches_cut(11, 10, 15, true, None, None));
        assert!(matches_cut(19, 10, 15, true, None, Some(19)));
        assert!(!matches_cut(19, 10, 15, true, Some(11), Some(19)));
        assert!(!matches_cut(19, 10, 15, true, None, None));
        assert!(!matches_cut(19, 10, 15, false, None, Some(19)));
    }

    #[test]
    fn one_shared_charge_survives_a_withdrawn_reply_without_becoming_two_payments() {
        let mut a = MaterialAccount::default();
        let point = CourtPointV3 { block: h(7), daa: 13, ms: 9_007_199_254_740_993 };
        let reply = CourtPointV3 { block: h(8), daa: 14, ms: point.ms + 1 };
        let charge = MaterialCharge { block: point.block, daa: point.daa, ms: point.ms, response: false, reference: false, input: out(3), payer: h(4), amount: 9_007_199_254_740_993 };
        a.charges.insert(h(9), charge);
        for actor in [1, 2] {
            a.duties.insert(
                h(actor),
                MaterialDuty {
                    offence: h(actor + 10),
                    bond: PalwBondKeyV2(out(actor)),
                    lot: 17,
                    requested: point,
                    deadline_exclusive_daa: 15,
                    reply: None,
                    inconclusive: None,
                },
            );
        }
        a.duties.get_mut(&h(1)).unwrap().reply = Some(reply);
        a.charges.insert(h(10), MaterialCharge { block: reply.block, daa: reply.daa, ms: reply.ms, response: true, input: out(5), amount: 5, ..charge });
        let before = materials(&a, |_| Ok(None)).unwrap();
        assert_eq!(before["pendingCount"], "1");
        assert_eq!(before["earliestPendingDeadlineExclusiveDaa"], "15");
        assert_eq!(before["duties"][0]["deadlineExclusiveDaa"], "15");
        let retry = materials(&a, |actor| Ok((actor == h(2)).then_some((13, 14, Some(14))))).unwrap();
        assert_eq!(retry["duties"][1]["turn"]["retryDaa"], "14");
        assert!(materials(&a, |_| Ok(Some((13, 15, Some(15))))).is_err());
        assert!(materials(&a, |_| Ok(Some((13, 14, Some(14))))).is_err());
        assert_eq!(before["paidSompi"], "9007199254740998");
        a.duties.get_mut(&h(1)).unwrap().reply = None;
        a.charges.remove(&h(10));
        let after = materials(&a, |_| Ok(None)).unwrap();
        assert_eq!(after["pendingCount"], "2");
        assert_eq!(after["paidSompi"], "9007199254740993");
        assert!(after["duties"][0]["reply"].is_null());
        assert_eq!(after["chargeCount"], "1");
    }

    #[test]
    fn hidden_material_rows_still_contribute_to_totals_and_overflow_is_rejected() {
        let mut a = MaterialAccount::default();
        for n in 1..=DISPLAY as u8 + 1 {
            a.charges.insert(h(n), MaterialCharge { block: h(n), daa: u64::from(n), ms: u64::from(n), response: false, reference: false, input: out(n), payer: h(3), amount: 2 });
        }
        for n in 1..=DISPLAY as u8 + 1 {
            a.duties.insert(h(n), MaterialDuty {
                offence: h(n), bond: PalwBondKeyV2(out(n)), lot: 1, requested: CourtPointV3 {block: h(n), daa: u64::from(n), ms: 1},
                deadline_exclusive_daa: if n == 33 { 50 } else { 100 }, reply: None, inconclusive: None,
            });
        }
        let partial = materials(&a, |_| Ok(None)).unwrap();
        assert_eq!(partial["earliestPendingDeadlineExclusiveDaa"], "50");
        assert_eq!(partial["complete"], false);
        assert_eq!(partial["charges"].as_array().unwrap().len(), DISPLAY);
        assert_eq!(partial["paidSompi"], "66");
        a.charges.get_mut(&h(33)).unwrap().amount = u64::MAX;
        assert!(materials(&a, |_| Ok(None)).is_err());
    }
}
