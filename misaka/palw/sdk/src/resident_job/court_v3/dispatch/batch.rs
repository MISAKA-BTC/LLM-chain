//! Derive receipts from the verified registration and selected deposits.
//! The operator contributes only the historical paid split. Reconstruct
//! the queue remainder independently, even outside the displayed prefix.
use super::*;
use kaspa_consensus_core::{
    api::CourtServiceCutV3,
    palw_gc2::court_v3::{
        FailureRecord, Position, Scope,
        registration::Contract,
        settlement::{
            Plan, Prior,
            history::{BookedServices, ServiceBatch},
        },
        upload::{Book, DepositAtCut, DepositHistory},
    },
};
use kaspa_rpc_core::court_payments::{BATCH_VIEW, BOOKED_VIEW, BatchObservation, BookedObservation, ReporterObservation};
use sha2::{Digest, Sha512};
use std::collections::BTreeMap;

pub(crate) struct ExpectedBatch {
    scope: Scope,
    fixed: FailureRecord,
    plan: Plan,
    amounts: BTreeMap<Hash64, (DepositAtCut, u64)>,
}

pub(super) enum Read {
    Legacy,
    Verified(&'static str, Value, InventoryObservation, Option<ReporterObservation>),
}

fn priors(
    order: impl Iterator<Item = Hash64>,
    amounts: &BTreeMap<Hash64, (DepositAtCut, u64)>,
    paid: &[u64],
    cut: &CourtServiceCutV3,
) -> Option<BTreeMap<Hash64, Prior>> {
    if paid.len() != amounts.len() || cut.sources != paid.len() as u64 || paid.is_empty() {
        return None;
    }
    let mut prior = BTreeMap::new();
    let mut total = (0u128, 0u128);
    for (i, id) in order.enumerate() {
        let (d, created) = *amounts.get(&id)?;
        let actual = *paid.get(i)?;
        let queued = d.due.checked_sub(actual)?;
        if queued < created || prior.insert(id, d.prior(actual, queued).ok()?).is_some() {
            return None;
        }
        total.0 = total.0.checked_add(u128::from(actual))?;
        total.1 = total.1.checked_add(u128::from(queued))?;
    }
    if prior.len() != paid.len() || total != (cut.paid, cut.queued) {
        return None;
    }
    let mut seen = std::collections::BTreeSet::new();
    for row in &cut.visible {
        let p = prior.get(&row.source)?;
        if !seen.insert(row.source) || (row.paid, row.queued) != (p.paid, p.credited) {
            return None;
        }
    }
    Some(prior)
}

impl ExpectedBatch {
    pub(crate) fn new(
        c: &Contract,
        fixed: FailureRecord,
        book: &Book,
        deposits: &BTreeMap<Hash64, DepositHistory>,
    ) -> io::Result<Self> {
        let mut amounts = BTreeMap::new();
        for (&id, e) in &book.entries {
            let key = e.start.source;
            let Some(cut) = deposits.get(&key).ok_or_else(|| bad("missing Court deposit"))?.at_failure else {
                continue;
            };
            let created = book.service_created_on(id, fixed.fixed.block, cut)?;
            if amounts.insert(key, (cut, created)).is_some() {
                return Err(bad("duplicate Court deposit"));
            }
        }
        if amounts.is_empty() || amounts.len() > c.sources.len() {
            return Err(bad("invalid Court deposit count"));
        }
        Ok(Self { scope: c.scope, fixed, plan: c.failure.clone(), amounts })
    }

    fn project(&self, q: Query, b: &ServiceBatch, cut: &CourtServiceCutV3) -> Option<Value> {
        let at = self.fixed.fixed;
        if cut.block != at.block || b.block != at.block {
            return None;
        }
        let order = self.plan.variants[self.fixed.terminal as usize].iter().map(|s| s.id);
        let prior = priors(order, &self.amounts, &b.paid, cut)?;
        let position = Position { block: at.block, ms: at.ms, group: u32::MAX, order: u32::MAX };
        let rows = self
            .plan
            .close(self.scope, q.claim, Hash64::default(), 0, position, self.fixed.terminal, &prior, &Default::default())
            .ok()?;
        if ServiceBatch::from_receipts(&self.plan, &rows).ok()?.ne(b) {
            return None;
        }
        let visible = rows.iter().take(DISPLAY).map(|r| json!({"source":r.source.id,"id":r.id})).collect::<Vec<_>>();
        Some(json!({"block":b.block,"digest":b.digest,"receipts":visible}))
    }

    fn project_booked(&self, q: Query, b: &BookedServices, cut: &CourtServiceCutV3) -> Option<Value> {
        let at = self.fixed.fixed;
        let grants = &self.plan.variants[self.fixed.terminal as usize];
        if cut.block != at.block || b.block != at.block || b.signed != grants.len() as u64 {
            return None;
        }
        let order = grants.iter().map(|s| s.id).filter(|id| self.amounts.contains_key(id));
        let prior = priors(order, &self.amounts, &b.paid, cut)?;
        let booked = self.amounts.keys().copied().collect();
        let position = Position { block: at.block, ms: at.ms, group: u32::MAX, order: u32::MAX };
        let (checked, rows) =
            BookedServices::rebuild(&self.plan, self.scope, q.claim, position, self.fixed.terminal, &booked, &prior).ok()?;
        if &checked != b {
            return None;
        }
        // Slice the original schedule before filtering. Rows beyond the
        // funding display are covered by the digest, never renumbered.
        let visible = grants.iter().take(DISPLAY).filter(|s| booked.contains(&s.id)).count();
        let entries = rows.iter().take(visible).map(|(source, id)| json!({"source":source,"id":id})).collect::<Vec<_>>();
        Some(json!({"block":at.block,"digest":b.digest,"entries":entries,
            "signedCount":b.signed.to_string(),"sourceCount":cut.sources.to_string()}))
    }

    pub(super) async fn fetch(
        self,
        client: &(impl RpcApi + ?Sized),
        params: &Params,
        publication: &PositionPublication,
        view: &PalwStateCarriageVerifiedV1,
        q: Query,
    ) -> Option<Read> {
        if self.scope.genesis != params.genesis.hash || !publication.matches_params(params) || publication.selected_block() != q.tip {
            return None;
        }
        let mixed = self.amounts.len() != self.plan.variants[0].len();
        let name = if mixed { BOOKED_VIEW } else { BATCH_VIEW };
        let request = GetPalwFenceScheduleRequest { view: name.into(), key: q.key().ok()? };
        let reply = match client.get_palw_fence_schedule(request).await {
            Ok(r) => r,
            Err(RpcError::General(reason)) if reason.starts_with(&format!("unknown view '{name}' (")) => {
                return Some(Read::Legacy);
            }
            Err(_) => return None,
        };
        let first = |service: &InventoryObservation| -> Option<CourtServiceCutV3> {
            let s = &service.payments;
            if self.fixed.terminal == Failure::Inconclusive {
                if s.missed.is_some() {
                    return None;
                }
                s.locked.clone()
            } else {
                s.missed.clone()
            }
        };
        if mixed {
            let v = BookedObservation::decode(&reply, params.genesis.hash, q, view.committed_root).ok()?;
            let body = self.project_booked(q, &v.deposits, &first(&v.service)?)?;
            Some(Read::Verified("bookedServices", body, v.service, v.reporter))
        } else {
            let v = BatchObservation::decode(&reply, params.genesis.hash, q, view.committed_root).ok()?;
            let body = self.project(q, &v.batch, &first(&v.service)?)?;
            Some(Read::Verified("failureBatch", body, v.service, v.reporter))
        }
    }
}

/// Display checksum only. Callers compare the local counters before
/// discarding them from a copy for cross-node comparison. Never use this
/// as authentication of a payment or as a substitute for native replay.
pub fn court_failure_display_v3(h: &Value) -> Option<String> {
    let (b, mixed) = match (h.get("failureBatch"), h.get("bookedServices")) {
        (Some(v), None) => (v, false),
        (None, Some(v)) => (v, true),
        _ => return None,
    };
    let miss = h.get("atMiss").is_some();
    let (cut, first) = if miss { (&h["atMiss"], &h["inventory"]["missed"]) } else { (&h["atLock"], &h["inventory"]["locked"]) };
    let current = field::<u64>(&h["sourceCount"]).ok()?;
    let count = field::<u64>(&cut["sourceCount"]).ok()?;
    if count == 0 || count > current || b["block"] != cut["block"] {
        return None;
    }
    let mut sum = Sha512::new();
    let rows = if mixed {
        let signed = field::<u64>(&b["signedCount"]).ok()?;
        let rows = b["entries"].as_array()?;
        let shown = rows.len() as u64;
        if b["sourceCount"] != cut["sourceCount"]
            || signed <= count
            || signed < current
            || shown > count.min(DISPLAY as u64)
            || count.checked_sub(shown)? > signed.saturating_sub(DISPLAY as u64)
        {
            return None;
        }
        sum.update(b"GC2CRT03/visible-bookings/v1");
        for n in [signed, count, shown] {
            sum.update(n.to_le_bytes());
        }
        rows
    } else {
        let rows = b["receipts"].as_array()?;
        if count != current || rows.len() as u64 != count.min(DISPLAY as u64) {
            return None;
        }
        sum.update(b"GC2CRT03/visible-failure/v1");
        rows
    };
    let write = |sum: &mut Sha512, key: &Value| {
        let name = key.as_str()?;
        if name.len() != 128 || !name.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f')) || name.bytes().all(|b| b == b'0') {
            return None;
        }
        sum.update(name.as_bytes());
        Some(())
    };
    for key in [&h["genesis"], &h["tip"], &h["parent"], &h["claim"], &h["committedRoot"], &b["block"], &b["digest"], first] {
        write(&mut sum, key)?;
    }
    for key in ["parentDaa", "virtualGeneration", "importEpoch", "sourceCount"] {
        sum.update(field::<u64>(&h[key]).ok()?.to_le_bytes());
    }
    for key in ["paidSompi", "queuedSompi"] {
        sum.update(field::<u128>(&cut[key]).ok()?.to_le_bytes());
    }
    let mut sources = std::collections::BTreeSet::new();
    let mut identities = std::collections::BTreeSet::new();
    for row in rows {
        if !sources.insert(row["source"].as_str()?) || !identities.insert(row["id"].as_str()?) {
            return None;
        }
        write(&mut sum, &row["source"])?;
        write(&mut sum, &row["id"])?;
    }
    Some(format!("{:x}", sum.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::api::CourtSourcePaymentV3;
    #[test]
    fn failure_display_is_bound_to_the_local_epoch_and_the_original_receipt_order() {
        let h = |n: u8| format!("{n:02x}").repeat(64);
        let mut history = json!({"genesis":h(1),"tip":h(2),"parent":h(4),"claim":h(10),"committedRoot":h(3),
        "inventory":{"missed":h(91)},"importEpoch":"5","virtualGeneration":"9","parentDaa":"9007199254740995","sourceCount":"1",
        "atMiss":{"block":h(61),"sourceCount":"1","paidSompi":"0","queuedSompi":"9007199254740995"},
        "failureBatch":{"block":h(61),"digest":h(92),"receipts":[{"source":h(53),"id":h(93)}]}});
        let original = court_failure_display_v3(&history).unwrap();
        assert_eq!(
            original,
            "295d4c791d90155440f5273504ab3ccb9cd1157db6113231e983159db25d64cb9100877dded9dbbf52e9b965efe73977a3bda19f21e1ea76fad477cfc48629a9"
        );
        history["importEpoch"] = json!("6");
        assert_ne!(court_failure_display_v3(&history).unwrap(), original);
        history["failureBatch"]["receipts"] = json!([]);
        assert!(court_failure_display_v3(&history).is_none());
    }

    #[test]
    fn mixed_display_covers_the_first_cut_and_excludes_a_later_deposit() {
        let h = |n: u8| format!("{n:02x}").repeat(64);
        let mut history = json!({"genesis":h(1),"tip":h(2),"parent":h(4),"claim":h(10),"committedRoot":h(3),
        "inventory":{"missed":h(91)},"importEpoch":"5","virtualGeneration":"9","parentDaa":"9007199254740995","sourceCount":"1",
        "atMiss":{"block":h(61),"sourceCount":"1","paidSompi":"0","queuedSompi":"9007199254740995"},
        "bookedServices":{"signedCount":"2","sourceCount":"1","block":h(61),"digest":h(92),"entries":[{"source":h(53),"id":h(93)}]}});
        let original = court_failure_display_v3(&history).unwrap();
        assert_eq!(
            original,
            "01fe6a962084862d3c9dd999cdb531b8572247938e7e52d6ad017376179ce23516bd4b00f8b242b9854fbddaf4a7cf6ae15c3427a58d5e5bceea9c76207053ec"
        );
        history["sourceCount"] = json!("2");
        assert_ne!(court_failure_display_v3(&history).unwrap(), original);
        for (path, v) in [
            ("/sourceCount", json!("3")),
            ("/bookedServices/signedCount", json!("1")),
            ("/bookedServices/sourceCount", json!("2")),
            ("/bookedServices/entries", json!([])),
        ] {
            let mut wrong = history.clone();
            *wrong.pointer_mut(path).unwrap() = v;
            assert!(court_failure_display_v3(&wrong).is_none());
        }
        history["failureBatch"] = json!({});
        assert!(court_failure_display_v3(&history).is_none());
    }

    #[test]
    fn hidden_source_keeps_its_own_burn_reserve_and_new_credit() {
        let h = Hash64::from_u64_word;
        let d = DepositAtCut { opening: 10, burned: 2, parts: 1, due: 5, held: 3, released: true };
        let mut amounts: BTreeMap<_, _> = (1..=33).map(|i| (h(i), (d, if i == 33 { 4 } else { 0 }))).collect();
        let mut cut = CourtServiceCutV3 {
            block: h(99), sources: 33, paid: 65, queued: 100,
            visible: (1..=32).map(|i| CourtSourcePaymentV3 { source: h(i), paid: 2, queued: 3 }).collect(),
        };
        let mut paid = [2u64; 33];
        paid[0] = 1;
        let order = || (1..=33).rev().map(h);
        assert!(priors(order(), &amounts, &paid, &cut).is_some());
        assert!(priors((1..=33).map(h), &amounts, &paid, &cut).is_none());
        amounts.get_mut(&h(33)).unwrap().0.held = 2;
        assert!(priors(order(), &amounts, &paid, &cut).is_none());
        amounts.get_mut(&h(33)).unwrap().0.held = 3;
        cut.visible[1].source = h(1);
        assert!(priors(order(), &amounts, &paid, &cut).is_none());
    }

    #[test]
    fn failure_batch_uses_signed_order_and_rejects_an_overdrawn_hidden_deposit() {
        let h = Hash64::from_u64_word;
        let deposit = DepositAtCut { opening: 10, burned: 2, parts: 1, due: 5, held: 3, released: true };
        let amounts =
            BTreeMap::from([(h(1), (deposit, 0)), (h(2), (deposit, 1)), (h(3), (DepositAtCut { due: 2, held: 6, ..deposit }, 1))]);
        let cut = CourtServiceCutV3 {
            block: h(7),
            sources: 3,
            paid: 7,
            queued: 5,
            visible: vec![CourtSourcePaymentV3 { source: h(1), paid: 2, queued: 3 }],
        };
        let check = |ids: [u64; 3], paid: &[u64]| priors(ids.map(h).into_iter(), &amounts, paid, &cut);
        let good = check([2, 1, 3], &[4, 2, 1]).unwrap();
        assert_eq!(good[&h(2)].paid, 4);
        assert_eq!(good[&h(3)].other_obligations, 6);
        assert!(check([1, 2, 3], &[4, 2, 1]).is_none());
        assert!(check([2, 1, 3], &[2, 2, 3]).is_none());
        // Totals and visible payments still agree. The hidden credit was born on this cut.
        assert!(check([2, 1, 3], &[3, 2, 2]).is_none());
        assert!(check([2, 1, 2], &[4, 2, 1]).is_none());
        assert!(check([2, 1, 3], &[4, 2]).is_none());
    }
}
