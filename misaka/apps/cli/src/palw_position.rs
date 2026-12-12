//! Quote and submit a native MOE3 order against the selected model market.
use crate::{CliError, CliResult, keys::KeySource, node::Ctx, wallet::NodeView};
use kaspa_consensus_core::{
    Hash64,
    mass::MassCalculator,
    palw_model_market_v1::{
        PalwModelSellWindowV1,
        moe3::trade::Creator,
        palw_model_sell_window_v1,
    },
    palw_state_v2::{
        PalwBondKeyV2,
        moe3_order::{Order, Side},
    },
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use kaspa_pq_validator_core::{PALW_TX_FEE_FLOOR_SOMPI, ValidatorKey, relay_fee_for_compute_mass};
use kaspa_rpc_core::{GetPalwFenceScheduleRequest, api::rpc::RpcApi};
use serde_json::Value;

fn rpc_failure(error: kaspa_rpc_core::RpcError) -> CliError {
    let fallback = if kaspa_wrpc_client::error::rpc_error_is_connection_loss(&error) {
        CliError::connection(error.to_string())
    } else {
        CliError::generic(error.to_string())
    };
    CliError::rpc(&error, fallback)
}

async fn view(node: &NodeView, name: &str, key: String) -> Result<Value, CliError> {
    let response = node
        .client
        .get_palw_fence_schedule(GetPalwFenceScheduleRequest { view: name.into(), key })
        .await
        .map_err(rpc_failure)?;
    if !response.available || !response.found {
        return Err(CliError::generic(format!("{name} is unavailable on this node")));
    }
    serde_json::from_str(&response.view_json).map_err(|e| CliError::generic(format!("invalid {name} JSON: {e}")))
}

fn number(row: &Value, field: &str) -> Result<u128, CliError> {
    row[field].as_str().and_then(|s| misaka_palw_sdk::moe3_position::atoms(s).ok()).ok_or_else(|| CliError::generic(format!("invalid MOE3 {field}")))
}

fn read_creator(doc: &Value) -> Result<Creator, CliError> {
    if doc["tradeFeePayeesAdmitted"].as_bool() == Some(false) {
        return Err(CliError::generic("selected market cannot resolve its registered fee recipients"));
    }
    if doc["tradingAuthorized"].as_bool() != Some(true) || doc["market"].is_null() {
        return Err(CliError::generic("selected state has no authorized MOE3 market"));
    }
    match doc["creator"].as_str() {
        Some("genesis") => Ok(Creator::Genesis),
        Some("registered") => Ok(Creator::Registered),
        _ => Err(CliError::generic("selected market has no authenticated creator terms")),
    }
}

fn settlement_note(account: &kaspa_rpc_core::GetMoe3PositionResponse) -> String {
    let Some(report) = &account.settlement else { return String::new() };
    format!(", {:?} at {}/{}, latest {} atoms, settled {} atoms at {}, external {} atoms. Provisional fills may change on reorg",
        report.status, account.parent, account.root, account.balance_atoms,
        report.settled_atoms.as_deref().unwrap_or("unavailable"),
        report.settled.map(|p| format!("{}/{}", p.block, p.root)).unwrap_or_else(|| "unavailable".into()),
        report.external_atoms)
}

fn fund_order(
    params: &kaspa_consensus_core::config::params::Params,
    key: &ValidatorKey,
    order: Order,
    mut candidates: Vec<(TransactionOutpoint, UtxoEntry)>,
) -> Result<(Transaction, u64), CliError> {
    let calc = MassCalculator::new(
        params.mass_per_tx_byte,
        params.mass_per_script_pub_key_byte,
        params.mass_per_sig_op,
        params.storage_mass_parameter,
    );
    let cash = match order.side {
        Side::Buy { gross, .. } => gross,
        _ => 0,
    };
    candidates.sort_by_key(|(_, e)| std::cmp::Reverse(e.amount));
    let mut total = 0u64;
    let mut funding = Vec::new();
    for (outpoint, entry) in candidates.into_iter().take(crate::palw_model::PALW_CARRIER_MAX_INPUTS) {
        total = total.checked_add(entry.amount).ok_or_else(|| CliError::generic("funding total overflow"))?;
        funding.push((outpoint, entry));
        let Some(room) = total.checked_sub(cash) else { continue };
        let mut fee = PALW_TX_FEE_FLOOR_SOMPI;
        loop {
            if fee > room || (cash == 0 && fee == room) {
                break;
            }
            let tx = key.build_moe3_order_tx(order, &funding, fee, params.storage_mass_parameter).map_err(CliError::generic)?;
            let masses = calc.calc_non_contextual_masses(&tx);
            let required = relay_fee_for_compute_mass(masses.compute_mass);
            if fee < required {
                // Removing change can lower the compute fee at an exact-spend boundary.
                if fee == room { break; }
                fee = required.min(room);
                continue;
            }
            if masses.max().max(tx.mass()) <= kaspa_consensus_core::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS {
                return Ok((tx, fee));
            }
            break;
        }
    }
    Err(CliError::generic("no spendable input set covers the order and fee within the relay mass limit"))
}

pub(crate) async fn trade(
    ctx: &Ctx,
    source: &KeySource,
    model: &str,
    bond: Option<&str>,
    side: Side,
    deadline: u64,
    yes: bool,
) -> CliResult {
    let model: Hash64 = model.parse().map_err(|_| CliError::generic("invalid model id"))?;
    let bond = bond.map(crate::bond::parse_outpoint).transpose()?.map(PalwBondKeyV2);
    let node = crate::wallet::connect(ctx).await?;
    if palw_model_sell_window_v1(node.virtual_daa, deadline) != PalwModelSellWindowV1::Live {
        return Err(CliError::generic("order deadline outside the live DAA window"));
    }
    let key = source.load_key()?;
    if side == Side::ClaimLegacy {
        let owner = kaspa_consensus_core::palw_model_market_v1::palw_model_holder_of_pubkey_v1(key.public_key());
        let balance = view(&node, "moe3-legacy-position", format!("{model}/{owner}")).await?;
        let whole = number(&balance, "whole")?;
        if balance["claimable"].as_bool() != Some(true) || whole == 0 {
            return Err(CliError::generic("no migrated whole POSITION available for this signer"));
        }
        let payer = Hash64::from_bytes(key.reward_spk_payload());
        let what = format!("Claim {whole} legacy POSITION for model {model} from {owner} into native wallet {payer}");
        let order = Order { genesis: node.params.genesis.hash, model, bond: None, deadline, side };
        return submit(ctx, &node, &key, order, what, yes).await;
    }
    if matches!(side, Side::Transfer { .. } | Side::Approve { .. } | Side::TransferFrom { .. }) {
        let payer = Hash64::from_bytes(key.reward_spk_payload());
        let order = Order { genesis: node.params.genesis.hash, model, bond, deadline, side };
        let (owner, spender, nonce) = match side {
            Side::Transfer { nonce, .. } => (payer, payer, nonce),
            Side::Approve { spender, nonce, .. } => (payer, spender, nonce),
            Side::TransferFrom { owner, nonce, .. } => (owner, payer, nonce),
            _ => unreachable!(),
        };
        let parent = node.client.get_sink().await.map_err(rpc_failure)?.sink;
        let request = kaspa_rpc_core::GetMoe3PositionRequest {
            parent: parent.to_string(), model: model.to_string(), owner: owner.to_string(), spender: spender.to_string(),
            bond_txid: bond.map(|b| b.0.transaction_id.to_string()).unwrap_or_default(),
            bond_index: bond.map(|b| b.0.index).unwrap_or_default(),
        };
        let account = misaka_palw_sdk::moe3_position::read_position(&node.client, request.clone()).await.map_err(rpc_failure)?;
        let signer_nonce = if owner == payer { account.next_nonce.clone() } else {
            let signer = misaka_palw_sdk::moe3_position::read_position(&node.client, kaspa_rpc_core::GetMoe3PositionRequest {
                owner: payer.to_string(), bond_txid: String::new(), bond_index: 0, ..request
            }).await.map_err(rpc_failure)?;
            signer.next_nonce
        };
        if signer_nonce != nonce.to_string() { return Err(CliError::generic(format!("expected signer nonce {signer_nonce}"))); }
        let quantity = |s: &str| misaka_palw_sdk::moe3_position::atoms(s).map_err(CliError::generic);
        if let Side::Transfer { atoms, .. } | Side::TransferFrom { atoms, .. } = side {
            if atoms > quantity(&account.balance_atoms)? { return Err(CliError::generic("insufficient released POSITION")); }
            if matches!(side, Side::TransferFrom { .. }) && atoms > quantity(&account.allowance_atoms)? {
                return Err(CliError::generic("insufficient POSITION allowance"));
            }
        }
        let what = format!("MOE3 {side:?}, signer {payer}, model {model}, bond {bond:?}, deadline {deadline}{}", settlement_note(&account));
        return submit(ctx, &node, &key, order, what, yes).await;
    }
    let market_doc = view(&node, "moe3-market", model.to_string()).await?;
    let creator = read_creator(&market_doc)?;
    let parent = market_doc["selectedBlock"].as_str().ok_or_else(|| CliError::generic("missing selected market parent"))?;
    let payer = Hash64::from_bytes(key.reward_spk_payload());
    let account = misaka_palw_sdk::moe3_position::read_position(&node.client, kaspa_rpc_core::GetMoe3PositionRequest {
        parent: parent.to_owned(), model: model.to_string(), owner: payer.to_string(), spender: payer.to_string(),
        bond_txid: bond.map(|b| b.0.transaction_id.to_string()).unwrap_or_default(),
        bond_index: bond.map(|b| b.0.index).unwrap_or_default(),
    }).await.map_err(rpc_failure)?;
    let market = misaka_palw_sdk::moe3_position::market_amounts(&account).map_err(CliError::generic)?;
    let trade = match side {
        Side::Buy { gross, .. } => market.buy_atoms(gross, creator),
        Side::Sell { atoms, .. } => market.sell_atoms(atoms, creator),
        _ => unreachable!("handled above"),
    }
    .map_err(|e| CliError::generic(format!("order refused: {e:?}")))?;
    match side {
        Side::Buy { min_atoms, .. } if trade.atoms < min_atoms => return Err(CliError::generic("quote below minimum POSITION")),
        Side::Sell { min_net, .. } if trade.cash.net < min_net => return Err(CliError::generic("quote below minimum proceeds")),
        _ => {}
    }
    let balance = misaka_palw_sdk::moe3_position::atoms(&account.balance_atoms).map_err(CliError::generic)?;
    if matches!(side, Side::Sell { atoms, .. } if balance < atoms) {
        return Err(CliError::generic("insufficient POSITION balance"));
    }
    let order = Order { genesis: node.params.genesis.hash, model, bond, deadline, side };
    let what = format!(
        "MOE3 {:?}, model {model}, owner {payer}, bond {bond:?}, deadline {deadline}, quote {} atoms, gross {} sompi, net {}, burn {}, creator {}",
        side, trade.atoms, trade.cash.gross, trade.cash.net, trade.cash.burn, trade.cash.registrant
    );
    submit(ctx, &node, &key, order, what + &settlement_note(&account), yes).await
}

async fn submit(ctx: &Ctx, node: &NodeView, key: &ValidatorKey, order: Order, what: String, yes: bool) -> CliResult {
    let addr = key.funding_address(node.params.prefix());
    let inputs = crate::palw_fp::spendable_candidates_v1(node, &addr).await?;
    let (tx, fee) = fund_order(&node.params, key, order, inputs)?;
    let result = crate::palw_model::submit_move(ctx, node, tx, fee, &what, yes).await;
    let _ = node.client.disconnect().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{config::params::Params, network::{NetworkId, NetworkType}, tx::PopulatedTransaction};

    #[test]
    fn exact_funding_builds_one_signed_buy_deposit_without_change() {
        let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        let key = ValidatorKey::from_seed([7; 32]);
        let model = Hash64::from_u64_word(22);
        let gross = 50_000_000;
        let order = Order { genesis: params.genesis.hash, model, bond: None, deadline: 101,
            side: Side::Buy { gross, min_atoms: 10, sink_index: 0 } };
        let op = TransactionOutpoint::new(Hash64::from_u64_word(8), 0);
        let spk = kaspa_txscript::pay_to_address_script(&key.funding_address(params.prefix()));
        let input = |fee| UtxoEntry::new(gross + fee, spk.clone(), 80, false);
        let sample = key.build_moe3_order_tx(order, &[(op, input(PALW_TX_FEE_FLOOR_SOMPI))],
            PALW_TX_FEE_FLOOR_SOMPI, params.storage_mass_parameter).unwrap();
        let calc = MassCalculator::new(params.mass_per_tx_byte, params.mass_per_script_pub_key_byte,
            params.mass_per_sig_op, params.storage_mass_parameter);
        let expected = relay_fee_for_compute_mass(calc.calc_non_contextual_masses(&sample).compute_mass);
        let (tx, fee) = fund_order(&params, &key, order, vec![(op, input(expected))]).unwrap();
        assert_eq!(fee, expected);
        assert_eq!(tx.outputs.len(), 1);
        assert_eq!(tx.outputs[0].value, gross);
        assert!(Order::accepted_at(&PopulatedTransaction::new(&tx, vec![input(expected)]), order.genesis, true).is_some());
        assert!(fund_order(&params, &key, order, vec![(op, input(expected - 1))]).is_err());
    }
}
