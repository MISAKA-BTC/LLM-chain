//! A selected transfer carrier may be a no-op under the original nonce or
//! funding conditions. Report its terms and the current accounts separately.
/// Read source hints inside the same selected publication, authenticate each
/// body and pass its locations to ForeignWriters::bind_execution_order.
/// Discard the result if the outer publication or the connection changed.
pub use kaspa_rpc_core::market_action::sources;
pub use kaspa_rpc_core::market_action::effect::{ActionRows, AssetPoint, AssetRows, ForeignWriters, MovementRows, MAX_TRANSFERS};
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
