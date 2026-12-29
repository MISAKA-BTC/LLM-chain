//! Resolve surplus nonce candidates only in the authenticated processing
//! order. Never choose between candidates based on the final wallet delta.
use super::*;

use crate::market_action::effect::order_trace::{Trace, consumed, excluding};

impl AssetRows {
    /// None means the verified order and serial transitions contradict
    /// each other. The ordered list covers the local signer only. A joint
    /// replay must account separately for competing foreign writers.
    /// The caller has checked scope and both adjacent roots. Keep the original
    /// account projection even when a packet didn't consume its nonce. A debit
    /// or grant on any of these accounts must still reconcile. Failed deposits
    /// may have a separate refund, never reported as a POSITION movement here.
    pub(in super::super) fn resolve_writers(&mut self, after: &mut Self, point: AssetPoint, scope: WriterScope) -> Option<WriterEvidence> {
        let allow_partial = scope != WriterScope::Complete;
        let (signer, target, local) = &self.scope;
        let positions = &self.foreign.positions;
        let Some(plan) = &positions.verified else { return Some(WriterEvidence::default()) };
        if positions.unavailable
            || self.foreign != after.foreign
            || plan.accepting != point.accepting
            || plan.parent != self.block
            || positions.packets.len() > MAX_TRANSFERS
            || positions
                .packets
                .get(&point.transaction)
                .is_none_or(|p| (p.payer, p.order, p.source, p.index) != (*signer, *target, point.source, point.source_index))
            || !local.iter().all(|(id, o)| positions.packets.get(id).is_some_and(|p| p.order == *o && p.payer == *signer))
            || positions.packets.iter().any(|(id, p)| {
                (p.payer == *signer) != local.contains_key(id)
                    || !plan.ranks.contains_key(&p.source)
                    || (p.order.model, p.order.genesis) != (target.model, target.genesis)
                    || action(p.order.side).is_none()
            })
        {
            return Some(WriterEvidence::default());
        }

        // Check the original body map before projecting out any slots.
        // For movement reads the foreign ask list must also be complete.
        // A placement query does not collect other sellers' fills.
        let movement = matches!(target.side, Side::Transfer { .. } | Side::TransferFrom { .. } | Side::Approve { .. });
        if !(if movement { self.foreign.matches_positions(*signer) } else { self.foreign.matches_slots() }) {
            return None;
        }
        let listing = self.profile.is_some_and(|p| p.listing.is_some());
        let ordered = positions.schedule(self.block, listing, &cross::Execution::default())?;
        let mut groups = BTreeMap::<Hash64, Vec<(Hash64, u64)>>::new();
        for (id, p) in &ordered {
            groups.entry(p.payer).or_default().push((*id, action(p.order.side)?.1));
        }
        let mut inactive = BTreeSet::new();
        let mut evidence = WriterEvidence::default();
        let mut foreign_ties = false;
        let mut unresolved_local = false;
        for (payer, rows) in groups {
            let (first, end) = if payer == *signer {
                (self.action.next, after.action.next)
            } else if let (Some(a), Some(b)) = (&self.shared, &after.shared) {
                (a.nonce(*signer, payer)?, b.nonce(*signer, payer)?)
            } else {
                // No matching before/after pair for this external signer.
                // Preserve every possible writer in the ordinary checks.
                continue;
            };
            let mut required = BTreeMap::new();
            let unpinned = consumed(&rows, first, end, &required)?;
            let mut markers = BTreeMap::new();
            let mut closers = BTreeMap::new();
            if rows.len() as u64 > end.checked_sub(first)? && rows.len() > 1 {
                let candidates = rows.iter().map(|&(id, _)| (id, positions.packets[&id].order)).collect();
                let pairs = book::indexed_pairs(self, after, point, payer, &candidates, first..end);
                for &(id, nonce) in &rows {
                    let order = positions.packets[&id].order;
                    let (kind, _, old) = action(order.side)?;
                    if !matches!(order.side, Side::Limit { .. } | Side::Cancel { .. } | Side::Replace { .. })
                        || self.book.change(&after.book, self.profile, payer, order, id, point, &pairs).is_none()
                    {
                        continue;
                    }
                    // The checked transition names this exact order or
                    // cancellation. Two successful IDs cannot share a nonce.
                    if required.insert(nonce, id).is_some()
                        || old.is_some_and(|key| closers.insert(key, id).is_some())
                    {
                        return None;
                    }
                    markers.insert(id, json!({"kind":kind,"orderId":old.unwrap_or(id)}));
                }
            }
            let resolved = match unpinned {
                Trace::Unique(ids) => {
                    if required.values().any(|id| !ids.contains(id)) {
                        return None;
                    }
                    markers.clear();
                    Trace::Unique(ids)
                }
                Trace::Ambiguous(_) => consumed(&rows, first, end, &required)?,
            };
            let mut refunds = BTreeMap::new();
            let shared_payer = payer != *signer && self.foreign.conflict;
            if (shared_payer || (allow_partial && payer == *signer)) && let Trace::Ambiguous(states) = &resolved {
                for (&id, applied) in states {
                    // Explicitly distinguish an authenticated empty index
                    // from an unavailable row, a close or a self-match.
                    if applied.is_some() || ![&self.book, &after.book].iter().all(|b|
                        b.0.get(&id).is_some_and(|r| r["status"] == "not-found"))
                    {
                        continue;
                    }
                    // A replacement cannot be ruled out if its original
                    // order was removed by this very transaction.
                    if let Side::Replace { target, .. } = positions.packets[&id].order.side
                        && after.book.0.get(&target).is_none_or(|r| r["cancelTransaction"] == json!(id))
                    {
                        continue;
                    }
                    if let (Some(a), Some(b)) = (self.refunds.get(&id), after.refunds.get(&id))
                        && let Some(marker) = a.exclusion(b, payer, positions.packets[&id].order, id, point)
                    {
                        refunds.insert(id, marker);
                    }
                }
            }
            // Keep earlier refund evidence when both checks rule out the
            // same bid. A window alone never establishes a funded refund.
            let mut windows = BTreeMap::new();
            if matches!(scope, WriterScope::WithWindows | WriterScope::WithSteps) && payer == *signer && let Trace::Ambiguous(states) = &resolved {
                for (&id, applied) in states {
                    if applied.is_some() || refunds.contains_key(&id) { continue; }
                    let order = positions.packets[&id].order;
                    let (kind, _, target) = action(order.side)?;
                    let Some(reason) = crate::market_action::skipped_window(kind, point.daa, order.deadline) else { continue };
                    // Do not explain away a contradictory indexed transition.
                    if matches!(order.side, Side::Limit { .. } | Side::Replace { .. })
                        && [&self.book, &after.book].iter().any(|book| book.0.get(&id).is_some_and(|r| r["status"] != "not-found"))
                        || target.is_some_and(|key| after.book.0.get(&key).is_some_and(|r| r["cancelTransaction"] == json!(id)))
                    {
                        return None;
                    }
                    windows.insert(id, json!({"kind":kind,"deadline":order.deadline.to_string(),"reason":reason}));
                }
            }
            let mut excluded: BTreeSet<_> = refunds.keys().chain(windows.keys()).copied().collect();
            // This signer has its own interval and never contributes
            // markers to the target wire format. An expired placement
            // must agree with both book indexes. A calendar check alone
            // cannot establish a refund, release, or a new reservation.
            if shared_payer && let Trace::Ambiguous(states) = &resolved {
                for (&id, applied) in states {
                    if applied.is_some() || excluded.contains(&id) { continue; }
                    let order = positions.packets[&id].order;
                    // A different mandatory close or a surviving reservation
                    // rules out this attempt. This is negative evidence only:
                    // replay the full foreign nonce interval and every wallet.
                    if self.book.excludes_close(&after.book, self.profile, payer, (id, order), point, &closers) {
                        excluded.insert(id);
                        continue;
                    }
                    let (kind, _, target) = action(order.side)?;
                    if crate::market_action::skipped_window(kind, point.daa, order.deadline).is_none() {
                        continue;
                    }
                    if matches!(order.side, Side::Limit { .. } | Side::Replace { .. })
                        && [&self.book, &after.book].iter().any(|book|
                            book.0.get(&id).is_none_or(|r| r["status"] != "not-found"))
                    {
                        continue;
                    }
                    if target.is_some_and(|key| !self.book.0.contains_key(&key)
                        || after.book.0.get(&key).is_none_or(|r| r["cancelTransaction"] == json!(id)))
                    {
                        continue;
                    }
                    excluded.insert(id);
                }
            }
            let resolved = if excluded.is_empty() {
                resolved
            } else {
                excluding(&rows, first, end, &required, &excluded)?
            };
            let statuses: BTreeMap<Hash64, Option<bool>> = match resolved {
                Trace::Unique(ids) if ids.len() == rows.len() => continue,
                Trace::Unique(ids) => rows.iter().map(|&(id, _)| (id, Some(ids.contains(&id)))).collect(),
                Trace::Ambiguous(states) => {
                    // Never mix a foreign payer into the target's public
                    // writer list. Its own counter constrains the shared
                    // balance replay, even for an isolated local transfer.
                    if payer != *signer {
                        foreign_ties = true;
                    } else {
                        let nonce = action(target.side)?.1;
                        let movement = matches!(target.side, Side::Transfer { .. } | Side::TransferFrom { .. } | Side::Approve { .. });
                        // A unique placement, replacement or cancel needs
                        // no partial nonce trace of its own. A neighboring
                        // opening or close can nevertheless have competitors.
                        // Keep a pair only if BOTH exact IDs have positive
                        // book evidence and are mandatory in every trace.
                        // Never prune the public candidates or pick a writer
                        // for an unrelated ambiguous nonce.
                        let unique_order = !movement && rows.iter().filter(|(_, n)| *n == nonce).count() == 1;
                        if listing && unique_order && markers.contains_key(&point.transaction)
                            && states.get(&point.transaction) == Some(&Some(true))
                        {
                            let mandatory = required.values().filter_map(|&id| {
                                (states.get(&id) == Some(&Some(true))).then_some((id, positions.packets[&id].order))
                            }).collect();
                            evidence.listing_pairs = book::pairs_for(self, after, point, payer, &mandatory, first..end);
                        }
                        if !allow_partial || states.get(&point.transaction)?.is_none() || !(first..end).contains(&nonce)
                            || unique_order
                        {
                            unresolved_local = true;
                            continue;
                        }
                    }
                    states
                }
            };
            if payer == *signer {
                if rows.len() == 1 {
                    continue;
                }
                let mut all = Vec::with_capacity(rows.len());
                for (id, p) in ordered.iter().filter(|(_, p)| p.payer == payer) {
                    let priority = p.priority_cancel(listing);
                    let mut row = json!({"transaction":id,"nonce":action(p.order.side)?.1.to_string(),
                        "source":p.source,"sourceIndex":p.index,"rank":plan.ranks.get(&p.source)?,
                        "priorityCancel":priority,"applied":statuses[id]});
                    if let Some(record) = markers.get(id) {
                        row["orderRecord"] = record.clone();
                    }
                    if let Some(record) = refunds.get(id) {
                        row["refundRecord"] = record.clone();
                    }
                    if let Some(record) = windows.get(id) {
                        row["windowRecord"] = record.clone();
                    }
                    all.push(row);
                }
                evidence.ordered = all;
                // Keep the original complete writer list for an unsuccessful
                // target. Legacy readers must not assign it the winning nonce.
                if statuses[&point.transaction] != Some(true) {
                    continue;
                }
            }
            inactive.extend(rows.iter().filter_map(|(id, _)| (statuses[id] == Some(false)).then_some(*id)));
        }
        for row in [self, after] {
            for id in &inactive {
                row.scope.2.remove(id);
                row.foreign.positions.packets.remove(id);
                row.foreign.discard_inactive(id);
            }
        }
        evidence.foreign_ties = foreign_ties && !unresolved_local;
        Some(evidence)
    }
}
