//! Attribution for a run of direct transfers within one selected transition.
use super::*;
use kaspa_consensus_core::palw_model_market_v1::{PalwModelSellWindowV1, palw_model_sell_window_v1};
use std::collections::BTreeMap;

/// Observation budget only. A larger group retains the ordinary acceptance.
pub const MAX_TRANSFERS: usize = 64;

impl MovementRows {
    /// The caller must supply every same-model candidate in the authenticated
    /// accepted set, including possible no-ops and other payers. Never filter
    /// by apparent signer. The key is (model, signer), and only fold_position
    /// and batch::apply can increment it, by exactly one on success. If this
    /// signer's increment exhausts ALL candidates, every one had to apply
    /// for this signer. A matching sum alone would not establish that.
    pub fn compare_transfer_group(
        self,
        after: Self,
        daa: u64,
        target: Hash64,
        candidates: &BTreeMap<Hash64, Order>,
    ) -> Option<Value> {
        let Side::Transfer { recipient, .. } = self.order.side else { return None };
        let count = candidates.len();
        if !(2..=MAX_TRANSFERS).contains(&count)
            || candidates.get(&target) != Some(&self.order)
            || self.order != after.order
            || self.signer != after.signer
            || self.order.bond.is_some()
            || recipient == self.signer
            || self.owner_nonce != self.nonce
            || after.owner_nonce != after.nonce
            || self.nonce.checked_add(count as u64)? != after.nonce
            || self.allowance != after.allowance
        {
            return None;
        }
        let mut rows = BTreeMap::new();
        let mut total = 0u128;
        for (&id, order) in candidates {
            let Side::Transfer { recipient: to, atoms, nonce } = order.side else { return None };
            if order.genesis != self.order.genesis
                || order.model != self.order.model
                || order.bond.is_some()
                || to != recipient
                || !(self.nonce..after.nonce).contains(&nonce)
                || palw_model_sell_window_v1(daa, order.deadline) != PalwModelSellWindowV1::Live
                || rows.insert(nonce, (id, atoms, order.deadline)).is_some()
            {
                return None;
            }
            total = total.checked_add(atoms)?;
        }
        if self.source.checked_sub(total)? != after.source || self.destination?.checked_add(total)? != after.destination? {
            return None;
        }
        // Unique nonces in an interval of exactly count slots cover it.
        // The accepted-ID commitment does not specify execution order.
        let transfers: Vec<_> = rows.into_iter().map(|(nonce, (id, amount, deadline))| {
            json!({"transaction":id,"nonce":nonce.to_string(),"atoms":amount.to_string(),"deadline":deadline.to_string()})
        }).collect();
        Some(json!({"status":"applied","confirmed":true,"before":self.document(),"after":after.document(),
            "transferGroup":{"model":self.order.model,"signer":self.signer,"recipient":recipient,
                "totalAtoms":total.to_string(),"transfers":transfers}}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn run() -> (MovementRows, MovementRows, BTreeMap<Hash64, Order>) {
        let order = Order {
            genesis: h(1),
            model: h(2),
            bond: None,
            deadline: 20,
            side: Side::Transfer { recipient: h(8), atoms: 11, nonce: 3 },
        };
        let before =
            MovementRows { order, signer: h(3), nonce: 2, owner_nonce: 2, source: 90, destination: Some(1), allowance: 7 };
        let after = MovementRows { nonce: 4, owner_nonce: 4, source: 75, destination: Some(16), ..before };
        let earlier = Order { side: Side::Transfer { recipient: h(8), atoms: 4, nonce: 2 }, ..order };
        (before, after, BTreeMap::from([(h(11), order), (h(41), earlier)]))
    }

    #[test]
    fn transfer_group_binds_target_by_id_and_sorts_by_nonce() {
        let (a, b, orders) = run();
        let effect = a.compare_transfer_group(b, 20, h(11), &orders).unwrap();
        assert_eq!(effect["confirmed"], true);
        let group = &effect["transferGroup"];
        assert_eq!(group["totalAtoms"], "15");
        assert_eq!(group["transfers"][0]["nonce"], "2");
        assert_eq!(group["transfers"][1]["transaction"], json!(h(11)));
        assert_eq!(group["transfers"][1]["atoms"], "11");
        for target in [h(41), h(50)] {
            assert!(a.compare_transfer_group(b, 20, target, &orders).is_none());
        }
        assert!(a.compare_transfer_group(b, 21, h(11), &orders).is_none());
    }

    #[test]
    fn matching_balance_delta_does_not_cover_another_signer_or_nonce_gap() {
        let (a, b, mut orders) = run();
        for bad in [
            MovementRows { nonce: 3, owner_nonce: 3, ..b },
            MovementRows { nonce: 5, owner_nonce: 5, ..b },
            MovementRows { signer: h(4), ..b },
            MovementRows { owner_nonce: 3, ..b },
            MovementRows { source: 76, ..b },
            MovementRows { destination: Some(15), ..b },
            MovementRows { allowance: 8, ..b },
        ] {
            assert!(a.compare_transfer_group(bad, 20, h(11), &orders).is_none());
        }
        let other = orders[&h(41)];
        for invalid in [
            Order { model: h(9), ..other },
            Order { deadline: 19, ..other },
            Order { side: Side::Approve { spender: h(8), atoms: 4, nonce: 2 }, ..other },
            Order { side: Side::Cancel { target: h(9), period: 1, nonce: 2 }, ..other },
            Order { side: Side::Transfer { recipient: h(7), atoms: 4, nonce: 2 }, ..other },
            Order { side: Side::Transfer { recipient: h(8), atoms: 4, nonce: 3 }, ..other },
            Order { side: Side::Transfer { recipient: h(8), atoms: 4, nonce: 4 }, ..other },
            Order { side: Side::Transfer { recipient: h(8), atoms: u128::MAX, nonce: 2 }, ..other },
        ] {
            orders.insert(h(41), invalid);
            assert!(a.compare_transfer_group(b, 20, h(11), &orders).is_none());
        }
    }

    #[test]
    fn bounded_group_keeps_zero_amount_nonces_and_refuses_overflow() {
        let (a, b, mut orders) = run();
        for count in 3..=MAX_TRANSFERS as u64 + 1 {
            let side = Side::Transfer { recipient: h(8), atoms: 0, nonce: a.nonce + count - 1 };
            orders.insert(h(100 + count), Order { side, ..a.order });
            let end = a.nonce + count;
            let after = MovementRows { nonce: end, owner_nonce: end, ..b };
            assert_eq!(a.compare_transfer_group(after, 20, h(11), &orders).is_some(), count <= MAX_TRANSFERS as u64);
        }
        let (a, b, orders) = run();
        let full = MovementRows { destination: Some(u128::MAX), ..a };
        assert!(full.compare_transfer_group(b, 20, h(11), &orders).is_none());
        let near_end = MovementRows { nonce: u64::MAX - 1, owner_nonce: u64::MAX - 1, ..a };
        assert!(near_end.compare_transfer_group(b, 20, h(11), &orders).is_none());
    }
}
