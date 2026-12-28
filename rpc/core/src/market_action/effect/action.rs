//! Selected application of one signed POSITION action in a mixed batch.
//! The nonce says nothing about subsequent fills, refunds or spendability.
use super::*;
use kaspa_consensus_core::{
    palw_model_market_v1::{PalwModelSellWindowV1, palw_model_sell_window_v1},
    palw_state_v2::PalwChainStateV2,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
pub struct ActionRows {
    order: Order,
    signer: Hash64,
    pub(super) next: u64,
    movement: Option<MovementRows>,
}

pub(super) fn action(side: Side) -> Option<(&'static str, u64, Option<Hash64>)> {
    Some(match side {
        Side::Limit { nonce, .. } => ("limit", nonce, None),
        Side::Cancel { nonce, target, .. } => ("cancel", nonce, Some(target)),
        Side::Replace { nonce, target, .. } => ("replace", nonce, Some(target)),
        Side::Approve { nonce, .. } => ("approve", nonce, None),
        Side::Transfer { nonce, .. } => ("transfer", nonce, None),
        Side::TransferFrom { nonce, .. } => ("transferFrom", nonce, None),
        Side::Buy { .. } | Side::Sell { .. } | Side::ClaimLegacy => return None,
    })
}

impl ActionRows {
    #[cfg(test)]
    pub(super) fn fixture(order: Order, signer: Hash64, next: u64, movement: Option<MovementRows>) -> Self {
        Self { order, signer, next, movement }
    }

    pub fn read(state: &PalwChainStateV2, signer: Hash64, order: Order) -> std::io::Result<Self> {
        let (next, movement) = match order.side {
            Side::Limit { .. } | Side::Replace { .. } | Side::Cancel { .. } => {
                let row = state.moe3_position_view(order.model, signer, signer, None)?;
                (row.next_nonce, None)
            }
            _ => {
                let row = MovementRows::read(state, signer, order)?;
                (row.nonce, Some(row))
            }
        };
        Ok(Self { order, signer, next, movement })
    }

    /// Call only with the authenticated adjacent states and ALL same-model
    /// candidates from the accepted-ID commitment. Never discard a possible
    /// writer using an inferred payer, apparent expiry or RPC row order.
    pub fn compare(self, after: Self, daa: u64, target: Hash64, candidates: &BTreeMap<Hash64, Order>) -> Option<Value> {
        self.compare_writers(after, daa, target, candidates, false, false)
    }

    pub(super) fn compare_writers(
        self,
        after: Self,
        daa: u64,
        target: Hash64,
        candidates: &BTreeMap<Hash64, Order>,
        interference: bool,
        ordered_projection: bool,
    ) -> Option<Value> {
        if self.signer != after.signer
            || self.order != after.order
            || candidates.get(&target) != Some(&self.order)
            || candidates.len() > MAX_TRANSFERS
            || self.next > after.next
            || candidates.values().any(|o| (o.genesis, o.model) != (self.order.genesis, self.order.model))
        {
            return None;
        }
        match (self.movement, after.movement) {
            // Removing a provable no-op does not turn a mixed group into
            // an isolated transaction. Keep explicit nonce evidence.
            (Some(a), Some(b)) if !interference && !ordered_projection => {
                if candidates.len() == 1 {
                    return Some(a.compare_isolated(b, daa));
                }
                if let Some(group) = a.compare_transfer_group(b, daa, target, candidates) {
                    return Some(group);
                }
            }
            (None, None) | (Some(_), Some(_)) => {}
            _ => return None,
        }
        let (kind, signed, target_order) = action(self.order.side)?;
        let interval = self.next..after.next;
        let mut covered = BTreeSet::new();
        let mut contenders = 0;
        let mut writers = Vec::new();
        for (&id, other) in candidates {
            let Some((_, nonce, _)) = action(other.side) else { continue };
            writers.push(json!({"transaction":id,"nonce":nonce.to_string()}));
            if interval.contains(&nonce) {
                covered.insert(nonce);
            }
            if nonce == signed {
                contenders += 1;
            }
        }
        // Both fold_position and batch::accept_cached require exact equality
        // with the next nonce and increment once on success. No reset or
        // wrap is allowed. Check coverage without walking an untrusted range.
        if after.next - self.next != covered.len() as u64 {
            return None;
        }
        let consumed = if !interval.contains(&signed) {
            Some(false)
        } else if contenders != 1 {
            None
        } else {
            let valid = if self.movement.is_some() {
                palw_model_sell_window_v1(daa, self.order.deadline) == PalwModelSellWindowV1::Live
            } else {
                self.order.bond.is_none() && daa <= self.order.deadline
            };
            if !valid {
                return None;
            }
            Some(true)
        };
        // Keep the old balance confirmation independent. Aggregate balances
        // are never attributed to one action when other writes are possible.
        let mut result = json!({"status":"nonce-only","confirmed":null,
            "nonceUse":{"kind":kind,"model":self.order.model,"signer":self.signer,"targetOrder":target_order,
                "signedNonce":signed.to_string(),"deadline":self.order.deadline.to_string(),
                "before":self.next.to_string(),"after":after.next.to_string(),
                "consumed":consumed,"writers":writers}});
        if let (Some(a), Some(b)) = (self.movement, after.movement) {
            result["before"] = a.document();
            result["after"] = b.document();
            if interference {
                result["interferingWriter"] = json!(true);
            }
        }
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn order(side: Side) -> Order {
        Order { genesis: h(1), model: h(2), bond: None, deadline: 20, side }
    }

    fn rows(order: Order, next: u64) -> ActionRows {
        let movement = match order.side {
            Side::Transfer { .. } | Side::TransferFrom { .. } | Side::Approve { .. } => Some(MovementRows {
                order,
                signer: h(3),
                nonce: next,
                owner_nonce: next,
                source: 80,
                destination: Some(10),
                allowance: 0,
            }),
            _ => None,
        };
        ActionRows { order, signer: h(3), next, movement }
    }

    #[test]
    fn mixed_actions_bind_each_nonce_without_assigning_aggregate_balances() {
        let candidates = BTreeMap::from([
            (h(7), order(Side::Transfer { recipient: h(31), atoms: 4, nonce: 5 })),
            (h(6), order(Side::Cancel { target: h(32), period: 1, nonce: 6 })),
            (h(5), order(Side::Transfer { recipient: h(33), atoms: 7, nonce: 7 })),
            (h(4), order(Side::Approve { spender: h(11), atoms: 0, nonce: 8 })),
        ]);
        for (&id, &action) in &candidates {
            let out = rows(action, 5).compare(rows(action, 9), 20, id, &candidates).unwrap();
            assert_eq!(out["status"], "nonce-only");
            assert_eq!(out["nonceUse"]["consumed"], true);
            assert_eq!(out["nonceUse"]["writers"].as_array().unwrap().len(), 4);
            assert!(out["confirmed"].is_null());
            assert!(out.get("transferGroup").is_none());
        }
    }

    #[test]
    fn a_second_candidate_for_the_same_nonce_blocks_only_that_nonce() {
        let cancel = order(Side::Cancel { target: h(32), period: 1, nonce: 6 });
        let other = order(Side::TransferFrom { owner: h(11), recipient: h(12), atoms: 4, nonce: 6 });
        let prior = order(Side::Approve { spender: h(11), atoms: 100, nonce: 5 });
        let candidates = BTreeMap::from([(h(1), cancel), (h(2), other), (h(3), prior)]);
        let check = |action, id| rows(action, 5).compare(rows(action, 7), 20, id, &candidates).unwrap();
        assert!(check(cancel, h(1))["nonceUse"]["consumed"].is_null());
        assert!(check(other, h(2))["nonceUse"]["consumed"].is_null());
        assert_eq!(check(prior, h(3))["nonceUse"]["consumed"], true);
    }

    #[test]
    fn selected_order_without_a_nonce_advance_is_distinct_from_incomplete_history() {
        let cancel = order(Side::Cancel { target: h(32), period: 1, nonce: 6 });
        let candidates = BTreeMap::from([(h(1), cancel)]);
        let a = rows(cancel, 6);
        for next in [6, 7, u64::MAX] {
            let same = rows(cancel, next);
            assert_eq!(same.compare(same, 20, h(1), &candidates).unwrap()["nonceUse"]["consumed"], false);
        }
        for next in [5, 8, u64::MAX] {
            assert!(a.compare(rows(cancel, next), 20, h(1), &candidates).is_none());
        }
        let b = rows(cancel, 7);
        assert!(a.compare(b, 21, h(1), &candidates).is_none());
        assert!(a.compare(b, 20, h(2), &candidates).is_none());
        assert!(a.compare(ActionRows { signer: h(5), ..b }, 20, h(1), &candidates).is_none());
        let mixed = BTreeMap::from([(h(1), cancel), (h(2), Order { model: h(99), ..cancel })]);
        assert!(a.compare(b, 20, h(1), &mixed).is_none());
    }
}
