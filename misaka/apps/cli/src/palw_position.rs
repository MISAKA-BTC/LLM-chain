//! Quote and submit a native MOE3 order against the selected model market.
use crate::{CliError, CliResult, keys::KeySource, node::Ctx, wallet::NodeView};
use kaspa_consensus_core::{
    Hash64,
    mass::MassCalculator,
    palw_model_market_v1::{
        PalwModelSellWindowV1,
        moe3::{MarketAmounts, trade::Creator},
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

fn read_market(doc: &Value) -> Result<(MarketAmounts, Creator), CliError> {
    if doc["tradeFeePayeesAdmitted"].as_bool() == Some(false) {
        return Err(CliError::generic("selected market cannot resolve its registered fee recipients"));
    }
    if doc["tradingAuthorized"].as_bool() != Some(true) || doc["market"].is_null() {
        return Err(CliError::generic("selected state has no authorized MOE3 market"));
    }
    let creator = match doc["creator"].as_str() {
        Some("genesis") => Creator::Genesis,
        Some("registered") => Creator::Registered,
        _ => return Err(CliError::generic("selected market has no authenticated creator terms")),
    };
    let m = &doc["market"];
    let market = MarketAmounts {
        virtual_cash: number(m, "virtualCash")?,
        real_cash: number(m, "realCash")?,
        seed_floor: number(m, "seedFloor")?,
        inventory: number(m, "inventory")?,
        holders: number(m, "holders")?,
        retired: number(m, "retired")?,
        issued: number(m, "issued")?,
    };
    market.effective_reserve().map_err(|e| CliError::generic(format!("invalid market: {e:?}")))?;
    Ok((market, creator))
}

fn fund_order(
    node: &NodeView,
    key: &ValidatorKey,
    order: Order,
    mut candidates: Vec<(TransactionOutpoint, UtxoEntry)>,
) -> Result<(Transaction, u64), CliError> {
    let calc = MassCalculator::new(
        node.params.mass_per_tx_byte,
        node.params.mass_per_script_pub_key_byte,
        node.params.mass_per_sig_op,
        node.params.storage_mass_parameter,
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
        // A fee changes the change output and therefore its storage mass. Limit repricing
        // at a dust boundary and try another spendable input if no fixed fee fits.
        for _ in 0..4 {
            if fee >= room {
                break;
            }
            let tx = key.build_moe3_order_tx(order, &funding, fee, node.params.storage_mass_parameter).map_err(CliError::generic)?;
            let mass = calc.calc_non_contextual_masses(&tx).max().max(tx.mass());
            let required = relay_fee_for_compute_mass(mass).max(PALW_TX_FEE_FLOOR_SOMPI);
            if fee >= required {
                return Ok((tx, fee));
            }
            fee = required;
        }
    }
    Err(CliError::generic("insufficient spendable native funds for the order and its fee"))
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
        let what = format!("MOE3 {side:?}, signer {payer}, model {model}, bond {bond:?}, deadline {deadline}");
        return submit(ctx, &node, &key, order, what, yes).await;
    }
    let market_doc = view(&node, "moe3-market", model.to_string()).await?;
    let (market, creator) = read_market(&market_doc)?;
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
    let payer = Hash64::from_bytes(key.reward_spk_payload());
    let (kind, owner) = match bond {
        Some(b) => ("moe3-bond", kaspa_consensus_core::palw_user_views_v1::palw_bond_key_text_v1(&b)),
        None => ("moe3-wallet", payer.to_string()),
    };
    let account = view(&node, kind, format!("{model}/{owner}")).await?;
    if market_doc["selectedBlock"].as_str().is_none() || market_doc["selectedBlock"] != account["selectedBlock"] {
        return Err(CliError::generic("selected parent changed while quoting the order"));
    }
    if matches!(side, Side::Sell { atoms, .. } if number(&account, "atoms")? < atoms) {
        return Err(CliError::generic("insufficient POSITION balance"));
    }
    if bond.is_some() && account["payoutPayload"].as_str() != Some(payer.to_string().as_str()) {
        return Err(CliError::generic("bond payout address differs from the order signer"));
    }
    let order = Order { genesis: node.params.genesis.hash, model, bond, deadline, side };
    let what = format!(
        "MOE3 {:?}, model {model}, owner {owner}, deadline {deadline}, quote {} atoms, gross {} sompi, net {}, burn {}, creator {}",
        side, trade.atoms, trade.cash.gross, trade.cash.net, trade.cash.burn, trade.cash.registrant
    );
    submit(ctx, &node, &key, order, what, yes).await
}

async fn submit(ctx: &Ctx, node: &NodeView, key: &ValidatorKey, order: Order, what: String, yes: bool) -> CliResult {
    let addr = key.funding_address(node.params.prefix());
    let inputs = crate::palw_fp::spendable_candidates_v1(node, &addr).await?;
    let (tx, fee) = fund_order(node, key, order, inputs)?;
    let result = crate::palw_model::submit_move(ctx, node, tx, fee, &what, yes).await;
    let _ = node.client.disconnect().await;
    result
}
