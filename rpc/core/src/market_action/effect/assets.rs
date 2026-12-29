//! Per-packet effects at the selected acceptance, independent of current
//! availability, the protected prefix and any external receipt.
use super::*;
use action::action;
use crate::market_action::refund;
use kaspa_consensus_core::{
    palw_model_market_v1::{PalwModelSellWindowV1, palw_model_sell_window_v1},
    palw_state_v2::{PalwChainStateV2, moe3_order::batch::Profile},
};
use std::collections::BTreeMap;
mod balances;
mod book;
mod cross;
mod sequence;
use balances::Balances;
use book::Book;
pub use cross::ForeignWriters;

/// Verified by the caller against the signed packet, its unique position in
/// the source body and two adjacent selected carriages, in one read session.
#[derive(Clone, Copy)]
pub struct AssetPoint {
    pub transaction: Hash64,
    pub signed_hash: Hash64,
    pub source: Hash64,
    pub source_index: u32,
    pub accepting: Hash64,
    pub committed_by: Hash64,
    pub before_root: Hash64,
    pub after_root: Hash64,
    pub daa: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WriterScope {
    Complete,
    Target,
    WithWindows,
    WithSteps,
}

#[derive(Default)]
struct WriterEvidence {
    ordered: Vec<Value>,
    foreign_ties: bool,
    // Exact order pairs can outlive ambiguity elsewhere in the batch.
    // These are not a filtered list of the payer's nonce candidates.
    listing_pairs: book::Pairs,
}

/// Project only the relevant indexed rows while each carriage is in memory.
pub struct AssetRows {
    scope: (Hash64, Order, BTreeMap<Hash64, Order>),
    root: Hash64,
    block: Hash64,
    daa: u64,
    profile: Option<Profile>,
    action: ActionRows,
    foreign: ForeignWriters,
    book: Book,
    refunds: BTreeMap<Hash64, refund::Rows>,
    balances: Option<Balances>,
    shared: Option<Balances>,
}

#[derive(Default, PartialEq, Eq)]
struct Amounts {
    effective: Option<u128>,
    allowance: Option<(u128, u128)>,
    reserved_atoms: Option<u128>,
    reserved_sompi: Option<u64>,
    held_atoms: Option<u128>,
    held_sompi: Option<u64>,
    filled: Option<u128>,
    improvement: Option<u64>,
    released: Option<u128>,
    refund: Option<u64>,
    prevention: Option<Prevention>,
    auction_close: Option<AuctionClose>,
}

impl Amounts {
    fn adjust_hold(&self, wallet: &mut u128) -> Option<()> {
        *wallet = wallet.checked_add(self.released.unwrap_or(0))?.checked_sub(self.reserved_atoms.unwrap_or(0))?;
        // The residual is credited after the full reservation
        // debit in this action, not before the funding check.
        if let Some(returned) = self.prevention.and_then(|r| r.returned_atoms) {
            *wallet = wallet.checked_add(returned)?;
        }
        Some(())
    }
}

#[derive(PartialEq, Eq)]
struct AuctionClose {
    transaction: Hash64,
    nonce: u64,
    period: u64,
    lot_atoms: u128,
    lots: u64,
    tick: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Prevention {
    lot_atoms: u128,
    lots: u64,
    tick: u32,
    unfilled: u64,
    returned_atoms: Option<u128>,
    returned_sompi: Option<u64>,
    buyer_cost: Option<u64>,
}

impl Prevention {
    fn document(self) -> Value {
        json!({"cause":"self-match-prevented","lotAtoms":self.lot_atoms.to_string(),
            "lots":self.lots.to_string(),"tick":self.tick.to_string(),"unfilledLots":self.unfilled.to_string(),
            "returnedAtoms":self.returned_atoms.map(|n|n.to_string()),
            "returnedSompi":self.returned_sompi.map(|n|n.to_string()),
            "buyerCostSompi":self.buyer_cost.map(|n|n.to_string())})
    }
}

impl AssetRows {
    /// Include every possible same-market writer from the authenticated
    /// accepted-ID set. Filtering by assumed signer or RPC order is unsafe.
    pub fn read(
        state: &PalwChainStateV2,
        profile: Option<Profile>,
        signer: Hash64,
        order: Order,
        candidates: &BTreeMap<Hash64, Order>,
    ) -> std::io::Result<Self> {
        Self::read_with_writers(state, profile, signer, order, candidates, &ForeignWriters::default())
    }

    /// Retain potentially overlapping foreign sells for a checked join
    /// against the new resting orders. Never use a foreign signer's nonce
    /// to complete this signer's action interval.
    pub fn read_with_writers(
        state: &PalwChainStateV2,
        profile: Option<Profile>,
        signer: Hash64,
        order: Order,
        candidates: &BTreeMap<Hash64, Order>,
        foreign: &ForeignWriters,
    ) -> std::io::Result<Self> {
        if candidates.len() > MAX_TRANSFERS {
            return Err(std::io::Error::other("POSITION observation budget exceeded"));
        }
        let action = ActionRows::read(state, signer, order)?;
        let mut foreign = foreign.clone();
        let movement = matches!(order.side, Side::Transfer { .. } | Side::TransferFrom { .. } | Side::Approve { .. });
        // Snapshot all payers when independently sourced packets can
        // interleave with local alternatives. A failed joint read must
        // not silently downgrade a transfer to a local wallet delta.
        foreign.conflict |= movement
            && (foreign.positions.overlaps(signer, candidates, foreign.has_sells())
                || foreign.positions.mixed_candidates(signer, candidates));
        let shared = (movement && foreign.conflict)
            .then(|| foreign.positions.read(state, signer, order, candidates))
            .flatten();
        let balances = (movement && !foreign.conflict).then(|| Balances::read(state, signer, candidates)).flatten();
        let all = if shared.is_some() {
            Some(foreign.positions.orders())
        } else {
            balances.as_ref().and_then(|_| foreign.orders(candidates))
        };
        let keep_links = all.is_some() || (movement && foreign.positions.verified.is_some());
        let book = Book::read(state, profile, all.as_ref().unwrap_or(candidates), keep_links, order);
        let point = state.last_point().ok_or_else(|| std::io::Error::other("missing POSITION checkpoint"))?;
        Ok(Self {
            scope: (signer, order, candidates.clone()),
            root: state.state_root(),
            block: point.block,
            daa: point.daa_score,
            profile,
            action,
            foreign,
            book,
            refunds: BTreeMap::new(),
            balances,
            shared,
        })
    }

    /// Read the predecessor after the accepting projection. Index only
    /// makers named by verified sells. The ordinary compare checks both
    /// state roots and never substitutes a current-tip order for a missing bid.
    pub fn read_predecessor(&self, state: &PalwChainStateV2) -> std::io::Result<Self> {
        let (signer, order, candidates) = &self.scope;
        let mut prior = Self::read_with_writers(state, self.profile, *signer, *order, candidates, &self.foreign)?;
        let orders = if self.shared.is_some() {
            Some(self.foreign.positions.orders())
        } else {
            self.balances.as_ref().and_then(|_| self.foreign.orders(candidates))
        };
        if let (Some(profile), Some(orders)) = (self.profile, orders)
            && let Some(keys) = cross::maker_keys(&orders, &self.book, self.block)
        {
            for id in keys {
                // The buyer may be the recipient or a third payer. Resolve
                // ownership at both roots before allowing a single credit.
                let Some(post) = self.book.0.get(&id) else { continue };
                let Ok(owner) = serde_json::from_value::<Hash64>(post["owner"].clone()) else { continue };
                // An unsuccessful cancellation can name this same maker.
                // Its compact history does not supply the parent's last rank.
                if owner == Hash64::default() {
                    continue;
                }
                let Ok(Some(bid)) = state.checked_resting_bid(profile, order.model, owner, id) else { continue };
                prior.book.0.insert(id, bid);
            }
        }
        Ok(prior)
    }

    // Foreign bids affect shared-wallet replay only. Keep them off the
    // target's public writer list and out of the target refund receipt.
    fn competing_bids(&self) -> BTreeMap<Hash64, Order> {
        if self.shared.is_none() {
            return BTreeMap::new();
        }
        self.foreign.positions.competing_bids(self.scope.0)
    }

    /// Legacy views can recheck a movement without projecting local
    /// exclusion markers. Use the same selected foreign rows as the CLI.
    pub fn read_shared_refunds(&mut self, state: &PalwChainStateV2) -> std::io::Result<()> {
        let tied = self.competing_bids();
        if tied.is_empty() {
            return Ok(());
        }
        if state.last_point().is_none_or(|p| p.block != self.block) || state.state_root() != self.root {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        self.refunds.extend(refund::Rows::group(state, &tied)?);
        Ok(())
    }

    /// Opt in only on a local read or a v4 query. Return the target row
    /// for the existing refund reader without rescanning the journal.
    pub fn read_refunds(&mut self, state: &PalwChainStateV2, id: Hash64) -> std::io::Result<Option<refund::Rows>> {
        let (_, order, local) = &self.scope;
        if local.get(&id) != Some(order) || state.last_point().is_none_or(|p| p.block != self.block)
            || state.state_root() != self.root
        {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        if self.foreign.positions.verified.is_none() {
            return refund::Rows::read(state, id, *order);
        }
        // A refund can eliminate a candidate only for a repeated nonce.
        // Avoid a deferred-journal scan for unrelated transfers or bids.
        let mut counts = BTreeMap::new();
        for (_, nonce, _) in local.values().filter_map(|o| action(o.side)) {
            *counts.entry(nonce).or_insert(0usize) += 1;
        }
        let mut tied: BTreeMap<_, _> = local.iter().filter_map(|(&tx, &candidate)| {
            let (_, n, _) = action(candidate.side)?;
            (counts[&n] > 1 && candidate.bond.is_none()
                && matches!(candidate.side, Side::Limit { buy: true, .. } | Side::Replace { buy: true, .. }))
                .then_some((tx, candidate))
        }).collect();
        if order.bond.is_some() {
            tied.clear();
        }
        // Resolve both sets in one bounded pass over the deferred journal.
        tied.extend(self.competing_bids());
        if tied.is_empty() {
            return refund::Rows::read(state, id, *order);
        }
        tied.insert(id, *order);
        self.refunds = refund::Rows::group(state, &tied)?;
        Ok(self.refunds.get(&id).copied())
    }

    /// The caller may exclude only a canonical, distinct first payer. If
    /// that payer can also touch an observed account, retain its source
    /// and signer for a separate checked replay. Never add their nonce
    /// to the local payer's interval.
    pub fn possible_writer(order: Order, payer: Hash64, other: Order, other_payer: Option<Hash64>) -> bool {
        let Some(foreign) = other_payer else { return true };
        if foreign == payer {
            return true;
        }
        let (owner, recipient) = match order.side {
            Side::Transfer { recipient, .. } => (payer, Some(recipient)),
            Side::TransferFrom { owner, recipient, .. } => (owner, Some(recipient)),
            Side::Approve { .. } => (payer, None),
            Side::Limit { .. } | Side::Replace { .. } | Side::Cancel { .. } => return false,
            _ => return true,
        };
        let observed = |id| id == payer || id == owner || Some(id) == recipient;
        match other.side {
            Side::Transfer { recipient, .. } => observed(foreign) || observed(recipient),
            Side::TransferFrom { owner, recipient, .. } => observed(foreign) || observed(owner) || observed(recipient),
            Side::Approve { .. } | Side::Cancel { .. } | Side::Replace { .. } => observed(foreign),
            // A foreign sell can credit an observed resting buyer.
            Side::Limit { buy, period, .. } => {
                observed(foreign) || (!buy && matches!(period, kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::CONTINUOUS | kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::MARKET_1_CONTINUOUS))
            }
            _ => true,
        }
    }

    pub fn compare(self, after: Self, p: AssetPoint) -> Option<Value> {
        self.compare_writers(after, p, false)
    }

    /// A local receipt or an explicit v3 request may identify one writer
    /// without resolving every other tie. Older wire readers keep v1/v2.
    pub fn compare_target(self, after: Self, p: AssetPoint) -> Option<Value> {
        self.compare_scope(after, p, false, WriterScope::Target)
    }

    /// Local receipts and the v5 query may use the original execution
    /// window to rule out a competing writer. Never use today's tip DAA.
    pub fn compare_with_windows(self, after: Self, p: AssetPoint) -> Option<Value> {
        self.compare_scope(after, p, false, WriterScope::WithWindows)
    }

    /// Additional order-only evidence from the same two authenticated
    /// states. An absent trace confers no additional payment authority.
    pub fn compare_with_order_steps(self, after: Self, p: AssetPoint) -> Option<Value> {
        self.compare_scope(after, p, false, WriterScope::WithSteps)
    }

    pub fn compare_writers(self, after: Self, p: AssetPoint, interference: bool) -> Option<Value> {
        self.compare_scope(after, p, interference, WriterScope::Complete)
    }

    fn compare_scope(mut self, mut after: Self, p: AssetPoint, interference: bool, scope: WriterScope) -> Option<Value> {
        if self.scope != after.scope
            || self.profile != after.profile
            || self.root != p.before_root
            || after.root != p.after_root
            || p.accepting != after.block
            || p.accepting == self.block
            || p.daa != after.daa
            || self.daa > p.daa
            || [p.accepting, p.committed_by].contains(&p.source)
            || p.accepting == p.committed_by
            || p.source_index == 0
            || [p.source, p.signed_hash, p.transaction, p.accepting, p.committed_by, p.before_root, p.after_root]
                .contains(&Hash64::default())
        {
            return None;
        }
        let WriterEvidence { ordered, foreign_ties, listing_pairs } = if interference {
            WriterEvidence::default()
        } else {
            self.resolve_writers(&mut after, p, scope)?
        };
        let (signer, order, candidates) = &self.scope;
        let credits = if self.shared.is_some() || after.shared.is_some() {
            None
        } else {
            self.foreign.credits(&self, &after, p)
        };
        let overlap = credits.is_none();
        // Neither a shared payer interval nor a resting bid credit can be
        // attributed by comparing the target wallet in isolation.
        let mixed = credits.as_ref().is_some_and(cross::Credits::has_maker_credits);
        let mut report = self.action.compare_writers(
            after.action, p.daa, p.transaction, candidates, interference || overlap || mixed, !ordered.is_empty(),
        )?;
        let partial = ordered.iter().any(|row| row["applied"].is_null());
        if !ordered.is_empty() {
            report["nonceUse"]["orderedWriters"] = Value::Array(ordered);
        }
        // Positive nonce evidence is necessary, never sufficient. In particular
        // a duplicate candidate cannot inherit another packet's effect.
        report["assetEffect"] = Value::Null;
        if interference || (report["confirmed"] != true && report["nonceUse"]["consumed"] != true) {
            return Some(report);
        }
        let (kind, nonce, cancelled) = action(order.side)?;
        let placement = matches!(order.side, Side::Limit { .. } | Side::Replace { .. });
        let mut pairs = book::auction_pairs(&self, &after, p);
        pairs.extend(listing_pairs);
        let amounts = if (partial || (foreign_ties && overlap)) && !placement && cancelled.is_none() {
            self.replay_alternatives(&after, p, &pairs)
        } else if overlap {
            self.replay_shared(&after, p, &pairs)
        } else if placement || cancelled.is_some() {
            self.book.change(&after.book, self.profile, *signer, *order, p.transaction, p, &pairs)
        } else {
            self.replay(&after, p, &pairs, credits?)
        };
        if let Some(a) = amounts {
            if scope == WriterScope::WithSteps && (placement || cancelled.is_some()) {
                report["orderSteps"] = self.order_steps(&after, p, &a).unwrap_or(Value::Null);
            }
            // All relevant writers have now been reconciled. Clients
            // reject receipts that claim both an effect and an unknown writer.
            if overlap || mixed {
                report.as_object_mut()?.remove("interferingWriter");
            }
            report["assetEffect"] = json!({
                "version":1, "kind":kind, "transaction":p.transaction, "signedHash":p.signed_hash,
                "model":order.model, "signer":signer, "nonce":nonce.to_string(), "source":p.source,
                "sourceIndex":p.source_index, "accepting":p.accepting, "committedBy":p.committed_by,
                "beforeRoot":p.before_root, "afterRoot":p.after_root,
                "orderId":placement.then_some(p.transaction), "cancelledOrderId":cancelled,
                "effectiveAtoms":a.effective.map(|x| x.to_string()),
                "allowanceBeforeAtoms":a.allowance.map(|x| x.0.to_string()),
                "allowanceAfterAtoms":a.allowance.map(|x| x.1.to_string()),
                "reservedAtoms":a.reserved_atoms.map(|x| x.to_string()),
                "reservedSompi":a.reserved_sompi.map(|x| x.to_string()),
                "heldAtoms":a.held_atoms.map(|x| x.to_string()), "heldSompi":a.held_sompi.map(|x| x.to_string()),
                "filledAtoms":a.filled.map(|x| x.to_string()), "priceImprovementSompi":a.improvement.map(|x| x.to_string()),
                "releasedAtoms":a.released.map(|x| x.to_string()), "refundSompi":a.refund.map(|x| x.to_string())
            });
            // Old readers must not interpret a terminal remainder as a
            // regular fill or the cancellation leg of a replacement.
            if let Some(release) = a.prevention {
                report["assetEffect"]["version"] = json!(2);
                report["assetEffect"]["placementRelease"] = release.document();
            }
            if let Some(close) = a.auction_close {
                report["assetEffect"]["version"] = json!(3);
                report["assetEffect"]["auctionClose"] = json!({"transaction":close.transaction,"nonce":close.nonce.to_string(),
                    "period":close.period.to_string(),"lotAtoms":close.lot_atoms.to_string(),
                    "tick":close.tick.to_string(),"lots":close.lots.to_string()});
            }
        }
        Some(report)
    }

    fn apply_book(
        &self,
        after: &Self,
        p: AssetPoint,
        pairs: &book::Pairs,
        balances: &mut Balances,
        credits: &mut cross::Credits,
        id: Hash64,
        order: Order,
    ) -> Option<()> {
        let a = self.book.change(&after.book, self.profile, self.scope.0, order, id, p, pairs)?;
        // A maker may fill later in this very group. Never invent
        // an intra-group credit at placement time.
        let wallet = balances.wallet(self.scope.0)?;
        if let Side::Limit { period: kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::CONTINUOUS | kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::MARKET_1_CONTINUOUS, .. } = order.side
        {
            let priority = after.book.0.get(&id)?["priority"].as_u64()?;
            *wallet = wallet.checked_add(credits.before_limit(priority)?)?;
        }
        a.adjust_hold(wallet)?;
        if a.reserved_sompi.is_some() && a.filled.is_some_and(|n| n != 0) {
            let available = credits.at_placement(id, a.filled?, after.book.taker_only(id, p.accepting))?;
            *wallet = wallet.checked_add(available)?;
        }
        Some(())
    }

    // The applied candidates must exhaust this signer's unique nonce
    // interval. Reconstruct debits, credits and allowances separately.
    // A conflicting candidate or an unexplained write leaves the effect unknown.
    fn replay(&self, after: &Self, p: AssetPoint, pairs: &book::Pairs, mut credits: cross::Credits) -> Option<Amounts> {
        let signer = &self.scope.0;
        let mut balances = self.balances.clone()?;
        let end = after.balances.as_ref()?;
        let steps = self.local_steps(p, &balances, end)?;
        let mut target = None;
        for (nonce, (id, order)) in steps {
            if balances.next != nonce {
                return None;
            }
            balances.next = nonce.checked_add(1)?;
            match order.side {
                Side::Transfer { .. } | Side::Approve { .. } | Side::TransferFrom { .. } => {
                    if palw_model_sell_window_v1(p.daa, order.deadline) != PalwModelSellWindowV1::Live {
                        return None;
                    }
                    let ready = credits.before_debit(&self.foreign, id)?;
                    if ready != 0 {
                        let wallet = balances.wallet(*signer)?;
                        *wallet = wallet.checked_add(ready)?;
                    }
                    let effect = balances.apply(*signer, order)?;
                    if id == p.transaction {
                        target = Some(effect);
                    }
                }
                _ => {
                    self.apply_book(after, p, pairs, &mut balances, &mut credits, id, order)?;
                }
            }
        }
        // Reconcile remaining credits at the final root only. If an earlier
        // step needed any such credit, the checked debit above already failed.
        let later = credits.deferred()?;
        if later != 0 {
            let wallet = balances.wallet(*signer)?;
            *wallet = wallet.checked_add(later)?;
        }
        if &balances != end {
            return None;
        }
        target
    }
}

#[cfg(test)]
mod tests;
