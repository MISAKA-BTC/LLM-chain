//! A selected transfer carrier may be a no-op under the original nonce or
//! funding conditions. Report its terms and the current accounts separately.
mod action;
mod group;
pub use action::ActionRows;
pub use group::MAX_TRANSFERS;
use super::*;
use kaspa_consensus_core::market_external_v1::PositionSettlement;
use kaspa_rpc_core::{GetMoe3PositionRequest, GetMoe3PositionResponse as Account, api::rpc::RpcApi};
use serde_json::{Value, json};

fn same_prefix(a: &Option<PositionSettlement>, b: &Option<PositionSettlement>) -> bool {
    use kaspa_consensus_core::market_external_v1::PositionStatus;
    let prefix = |s: &PositionSettlement| (s.profile, s.safe, s.settled, s.status == PositionStatus::SafetyStop);
    a.as_ref().map(prefix) == b.as_ref().map(prefix)
}

fn account(owner: Hash64, row: &Account) -> Value {
    json!({"owner":owner, "releasedAtoms":row.balance_atoms,
        "nextNonce":row.next_nonce,"settlement":row.settlement})
}

/// A compact projection of one authenticated state. A delegated transfer
/// consumes the signer's nonce even when the balance belongs to someone else.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MovementRows {
    order: Order,
    signer: Hash64,
    nonce: u64,
    owner_nonce: u64,
    source: u128,
    destination: Option<u128>,
    allowance: u128,
}

impl MovementRows {
    pub fn read(
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, signer: Hash64, order: Order,
    ) -> std::io::Result<Self> {
        let (owner, spender, recipient) = match order.side {
            Side::Transfer { recipient, .. } => (signer, signer, Some(recipient)),
            Side::Approve { spender, .. } => (signer, spender, None),
            Side::TransferFrom { owner, recipient, .. } => (owner, signer, Some(recipient)),
            _ => return Err(std::io::Error::other("not a POSITION transfer or allowance")),
        };
        // The checked view rejects absent markets, invalid bond ownership,
        // malformed rows and balances inconsistent with backing.
        let source = state.moe3_position_view(order.model, owner, spender, order.bond)?;
        let destination = recipient.map(|who| state.moe3_position_view(order.model, who, who, None))
            .transpose()?.map(|row| row.balance);
        let nonce = state.moe3_next_nonce(order.model, signer).map_err(|e| std::io::Error::other(e.to_string()))?;
        Ok(Self {
            order, signer, nonce, owner_nonce:source.next_nonce, source:source.balance,
            allowance:source.allowance, destination,
        })
    }

    fn document(self) -> Value {
        json!({"signerNonce":self.nonce.to_string(),"ownerNonce":self.owner_nonce.to_string(),
            "sourceAtoms":self.source.to_string(),"recipientAtoms":self.destination.map(|v|v.to_string()),
            "allowanceAtoms":self.allowance.to_string()})
    }

    /// Call only after independently binding the signed action to the complete
    /// accepted-ID set and excluding competing actions in the same market.
    /// A matching aggregate amount without that check cannot identify a packet.
    pub fn compare_isolated(self, after: Self, accepting_daa: u64) -> Value {
        let (status, confirmed) = self.classify(after, accepting_daa);
        json!({"status":status,"confirmed":confirmed,"before":self.document(),"after":after.document()})
    }

    fn classify(self, after: Self, daa: u64) -> (&'static str, Option<bool>) {
        use kaspa_consensus_core::palw_model_market_v1::{PalwModelSellWindowV1, palw_model_sell_window_v1};
        let (owner, nonce) = match self.order.side {
            Side::Transfer { nonce, .. } | Side::Approve { nonce, .. } => (self.signer, nonce),
            Side::TransferFrom { owner, nonce, .. } => (owner, nonce),
            _ => return ("not-a-movement", None),
        };
        if self.order != after.order || self.signer != after.signer {
            return ("different-operation", None);
        }
        if self == after {
            // A successful movement always consumes one nonce. This includes
            // zero transfers, self transfers and unchanged approvals.
            return ("selected-without-effect", Some(false));
        }
        if nonce != self.nonce || nonce.checked_add(1) != Some(after.nonce)
            || (owner != self.signer && self.owner_nonce != after.owner_nonce)
            || (owner == self.signer && (self.owner_nonce != self.nonce || after.owner_nonce != after.nonce))
            || palw_model_sell_window_v1(daa, self.order.deadline) != PalwModelSellWindowV1::Live
        {
            return ("nonce-or-window-ambiguous", None);
        }
        let consistent = match self.order.side {
            Side::Approve { atoms, .. } => self.source == after.source && after.allowance == atoms
                && self.destination.is_none() && after.destination.is_none(),
            Side::Transfer { recipient, atoms, .. } | Side::TransferFrom { recipient, atoms, .. } => {
                let Some(dest) = self.destination else { return ("recipient-unobserved", None) };
                let Some(left) = self.source.checked_sub(atoms) else { return ("source-ambiguous", None) };
                let allowance = if matches!(self.order.side, Side::TransferFrom { .. }) {
                    self.allowance.checked_sub(atoms)
                } else {
                    Some(self.allowance)
                };
                let aligned = if self.order.bond.is_none() && recipient == owner {
                    // Wallet-to-self is a single row. A bond-to-wallet release
                    // to its payout owner still has two distinct rows.
                    dest == self.source && self.source == after.source && after.destination == Some(dest)
                } else {
                    after.source == left && dest.checked_add(atoms).is_some_and(|credit| after.destination == Some(credit))
                };
                aligned && allowance == Some(after.allowance)
            }
            _ => false,
        };
        if consistent { ("applied", Some(true)) } else { ("balance-or-allowance-ambiguous", None) }
    }
}

/// Call inside a single observer session. The caller independently checks the
/// history of the signed packet. This read never grants withdrawal authority.
pub async fn read_movement(
    client: &impl RpcApi, tip: Hash64, payer: Hash64, order: Order,
) -> Result<Option<(Hash64, Value)>, kaspa_rpc_core::error::RpcError> {
    use kaspa_rpc_core::error::RpcError;
    let (kind, owner, spender, recipient, atoms, nonce) = match order.side {
        Side::Transfer { recipient, atoms, nonce } => ("transfer", payer, payer, Some(recipient), atoms, nonce),
        Side::Approve { spender, atoms, nonce } => ("approve", payer, spender, None, atoms, nonce),
        Side::TransferFrom { owner, recipient, atoms, nonce } => ("transferFrom", owner, payer, Some(recipient), atoms, nonce),
        _ => return Ok(None),
    };
    let source = GetMoe3PositionRequest {
        parent: tip.to_string(), model: order.model.to_string(), owner: owner.to_string(), spender: spender.to_string(),
        bond_txid: order.bond.map(|b| b.0.transaction_id.to_string()).unwrap_or_default(),
        bond_index: order.bond.map(|b| b.0.index).unwrap_or_default(),
    };
    let wallet = |id: Hash64| GetMoe3PositionRequest {
        owner: id.to_string(), spender: id.to_string(), bond_txid: String::new(), bond_index: 0, ..source.clone()
    };
    let first = read_position(client, source.clone()).await?;
    let root = first.root.parse::<Hash64>().map_err(|_| RpcError::General("invalid POSITION root".into()))?;
    let checked = |id: Hash64, row: &Account| {
        if first.root != row.root || !same_prefix(&first.settlement, &row.settlement)
            || market_amounts(&first) != market_amounts(row)
            || (id == owner && order.bond.is_none() && (first.balance_atoms != row.balance_atoms
                || first.next_nonce != row.next_nonce || first.settlement != row.settlement))
        {
            return Err(RpcError::General("different POSITION movement publications".into()));
        }
        Ok(account(id, row))
    };
    let destination = if let Some(id) = recipient {
        Some(checked(id, &read_position(client, wallet(id)).await?)?)
    } else {
        None
    };
    let signer = if payer != owner {
        Some(checked(payer, &read_position(client, wallet(payer)).await?)?)
    } else {
        None
    };
    let last = read_position(client, source).await?;
    if last.root != first.root || last.next_nonce != first.next_nonce || last.balance_atoms != first.balance_atoms
        || last.allowance_atoms != first.allowance_atoms || last.settlement != first.settlement
        || market_amounts(&last) != market_amounts(&first)
    {
        return Err(RpcError::General("POSITION movement changed during review".into()));
    }
    Ok(Some((root, json!({
        "kind":kind,"model":order.model,"signer":payer,"spender":spender,"requestedAtoms":atoms.to_string(),
        "signedNonce":nonce.to_string(),"decimals":8,"block":tip,"root":root,
        "sourceBond":order.bond.map(|b|json!({"transactionId":b.0.transaction_id,"index":b.0.index})),
        "source":account(owner, &first),"allowanceAtoms":first.allowance_atoms,
        "recipient":destination,"delegatedSigner":signer,"effectConfirmed":null,"externalWithdrawalAuthorized":false
    }))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::market_external_v1::{PositionStatus, PrefixView};

    #[test]
    fn movement_preserves_large_atom_counts_and_unknown_settlement() {
        let h = Hash64::from_u64_word;
        let row = Account { balance_atoms: "9007199254740993".into(), ..Default::default() };
        let doc = account(h(1), &row);
        assert_eq!(doc["releasedAtoms"], "9007199254740993");
        assert!(doc["settlement"].is_null());
        let pending = PositionSettlement {
            profile: h(2), safe: None, settled: None, settled_atoms: None,
            external_atoms: "0".into(), status: PositionStatus::Pending,
        };
        let revised = PositionSettlement { safe: Some(PrefixView { block: h(3), root: h(4) }), ..pending.clone() };
        assert!(!same_prefix(&None, &Some(pending.clone())));
        assert!(!same_prefix(&Some(revised), &Some(pending)));
    }
}

#[cfg(test)]
mod effect_tests {
    use super::*;
    use kaspa_consensus_core::tx::TransactionOutpoint;

    fn h(n: u64) -> Hash64 { Hash64::from_u64_word(n) }

    fn prior(side: Side) -> MovementRows {
        MovementRows {
            signer:h(3), nonce:7, owner_nonce:7, source:90, destination:Some(10), allowance:80,
            order:Order { genesis:h(1), model:h(2), deadline:20, bond:None, side },
        }
    }

    #[test]
    fn transfer_needs_the_exact_nonce_debit_credit_and_window() {
        let amount = 9_007_199_254_740_993;
        let a = MovementRows { source:amount, destination:Some(0),
            ..prior(Side::Transfer { recipient:h(5), atoms:amount, nonce:7 }) };
        let b = MovementRows { owner_nonce:8, nonce:8, source:0, destination:Some(amount), ..a };
        assert_eq!(a.classify(b, 20), ("applied", Some(true)));
        assert_eq!(a.compare_isolated(b, 20)["after"]["recipientAtoms"], "9007199254740993");
        assert_eq!(a.classify(a, 20), ("selected-without-effect", Some(false)));
        assert_eq!(a.classify(b, 21).1, None);
        for wrong in [
            MovementRows { nonce:9, owner_nonce:9, ..b },
            MovementRows { nonce:7, owner_nonce:7, ..b },
            MovementRows { destination:Some(amount - 1), ..b },
            MovementRows { source:1, ..b },
            MovementRows { destination:None, ..b },
            MovementRows { signer:h(8), ..b },
        ] {
            assert_eq!(a.classify(wrong, 20).1, None);
        }
    }

    #[test]
    fn delegated_transfer_debits_allowance_and_consumes_only_the_spender_nonce() {
        let a = MovementRows { owner_nonce:2,
            ..prior(Side::TransferFrom { owner:h(4), recipient:h(8), atoms:30, nonce:7 }) };
        let b = MovementRows { nonce:8, source:60, destination:Some(40), allowance:50, ..a };
        assert_eq!(a.classify(b, 20).1, Some(true));
        assert_eq!(a.classify(MovementRows { owner_nonce:3, ..b }, 20).1, None);
        assert_eq!(a.classify(MovementRows { allowance:80, ..b }, 20).1, None);
        assert_eq!(MovementRows { allowance:29, ..a }.classify(b, 20).1, None);
        assert_eq!(MovementRows { destination:Some(u128::MAX), ..a }.classify(b, 20).1, None);
    }

    #[test]
    fn approval_overwrites_and_zero_or_self_moves_still_consume_a_nonce() {
        for amount in [0, 80, u128::MAX] {
            let a = MovementRows { destination:None, ..prior(Side::Approve { spender:h(8), atoms:amount, nonce:7 }) };
            let b = MovementRows { owner_nonce:8, nonce:8, allowance:amount, ..a };
            assert_eq!(a.classify(b, 20).1, Some(true));
            assert_eq!(a.classify(MovementRows { allowance:1, ..b }, 20).1, None);
        }
        let zero = prior(Side::Transfer { recipient:h(6), atoms:0, nonce:7 });
        assert_eq!(zero.classify(MovementRows { owner_nonce:8, nonce:8, ..zero }, 20).1, Some(true));
        let same = MovementRows { destination:Some(90), ..prior(Side::Transfer { recipient:h(3), atoms:40, nonce:7 }) };
        assert_eq!(same.classify(MovementRows { owner_nonce:8, nonce:8, ..same }, 20).1, Some(true));
        let bond = PalwBondKeyV2(TransactionOutpoint::new(h(11), 1));
        let from_bond = MovementRows { order:Order { bond:Some(bond), ..same.order }, ..same };
        let b = MovementRows { owner_nonce:8, nonce:8, ..from_bond };
        assert_eq!(from_bond.classify(b, 20).1, None);
        assert_eq!(from_bond.classify(MovementRows { source:50, destination:Some(130), ..b }, 20).1, Some(true));
    }
}
