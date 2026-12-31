//! Quote and submit a native MOE3 order against the selected model market.
use crate::{CliError, CliResult, keys::KeySource, node::Ctx, wallet::NodeView};
use kaspa_consensus_core::{
    Hash64,
    mass::MassCalculator,
    palw_model_market_v1::{PalwModelSellWindowV1, moe3::trade::Creator, palw_model_sell_window_v1},
    palw_state_v2::{
        PalwBondKeyV2,
        moe3_order::{Order, Side},
    },
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use kaspa_pq_validator_core::{PALW_TX_FEE_FLOOR_SOMPI, ValidatorKey, relay_fee_for_compute_mass};
use kaspa_rpc_core::{
    GetPalwFenceScheduleRequest,
    api::rpc::RpcApi,
    error::{DiagnosticCode, RetryClass},
};
use serde_json::Value;
use std::future::Future;

// The ask pays fees on cumulative fills. A per-lot net would misstate
// proceeds when a seller's accrued fees round across partial fills.
fn limit_price_summary(tick: u32, creator: Creator) -> String {
    let paid = 100 * u64::from(tick);
    let gross = creator.fees(paid).net;
    format!("At the limit per lot, buyer pays {paid} sompi, seller receives {gross} sompi before seller fees")
}

fn rpc_failure(error: kaspa_rpc_core::RpcError) -> CliError {
    let fallback = if kaspa_wrpc_client::error::rpc_error_is_connection_loss(&error) {
        CliError::connection(error.to_string())
    } else {
        CliError::generic(error.to_string())
    };
    CliError::rpc(&error, fallback)
}

async fn view(node: &NodeView, name: &str, key: String) -> Result<Value, CliError> {
    let response =
        node.client.get_palw_fence_schedule(GetPalwFenceScheduleRequest { view: name.into(), key }).await.map_err(rpc_failure)?;
    if !response.available || !response.found {
        return Err(CliError::generic(format!("{name} is unavailable on this node")));
    }
    serde_json::from_str(&response.view_json).map_err(|e| CliError::generic(format!("invalid {name} JSON: {e}")))
}

fn number(row: &Value, field: &str) -> Result<u128, CliError> {
    row[field]
        .as_str()
        .and_then(|s| misaka_palw_sdk::moe3_position::atoms(s).ok())
        .ok_or_else(|| CliError::generic(format!("invalid MOE3 {field}")))
}

fn read_creator(doc: &Value) -> Result<Creator, CliError> {
    if doc["tradeFeePayeesAdmitted"].as_bool() == Some(false) {
        return Err(CliError::generic("selected market cannot resolve its registered fee recipients"));
    }
    if doc["market"].is_null() {
        return Err(CliError::generic("POSITION balance unknown. Check whether the MOE3 market exists and is active at this parent."));
    }
    if doc["tradingAuthorized"].as_bool() != Some(true) {
        return Err(CliError::generic("selected state has no authorized MOE3 market"));
    }
    match (doc["creator"].as_str(), doc["tradeBurnPermille"].as_u64(), doc["tradeCreatorPermille"].as_u64()) {
        (Some("genesis"), Some(50), Some(0)) => Ok(Creator::Genesis),
        (Some("registered"), Some(50), Some(0)) => Ok(Creator::Registered),
        (Some("registered"), Some(50), Some(10)) => Ok(Creator::LegacyRegistered),
        _ => Err(CliError::generic("selected market has no authenticated creator terms")),
    }
}

async fn selected_market(node: &NodeView, model: Hash64) -> Result<(Hash64, Creator), CliError> {
    let doc = view(node, "moe3-market", model.to_string()).await?;
    if doc["model"].as_str().and_then(|s| s.parse::<Hash64>().ok()) != Some(model) {
        return Err(CliError::generic("selected market differs from the requested model"));
    }
    let parent = doc["selectedBlock"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::generic("missing or invalid selected market parent"))?;
    let terms = read_creator(&doc)?;
    let daa = doc["nowDaa"].as_u64().ok_or_else(|| CliError::generic("missing market DAA"))?;
    check_trade_fee_schedule(&node.params, terms, daa)?;
    Ok((parent, terms))
}

fn check_trade_fee_schedule(params: &kaspa_consensus_core::config::params::Params, terms: Creator, daa: u64) -> Result<(), CliError> {
    if terms != Creator::Genesis && (terms == Creator::Registered) != params.moe3_burn_only_at(daa) {
        return Err(CliError::generic("selected market fee schedule differs from network parameters"));
    }
    Ok(())
}

async fn sink(node: &NodeView) -> Result<Hash64, CliError> {
    Ok(node.client.get_sink().await.map_err(rpc_failure)?.sink)
}

// Only implicit-tip reads can reselect. Each attempt returns the entire set or
// discards it. The caller checks the quote and nonce and submits outside this loop.
async fn read_selected<T, R, S>(
    mut parent: Hash64,
    mut read: impl FnMut(Hash64) -> R,
    refresh: impl FnOnce() -> S,
) -> Result<(T, Hash64), CliError>
where
    R: Future<Output = Result<T, CliError>>,
    S: Future<Output = Result<Hash64, CliError>>,
{
    let mut refresh = Some(refresh);
    loop {
        let mut error = match read(parent).await {
            Ok(value) => return Ok((value, parent)),
            Err(error) => error,
        };
        let Some(detail) = error.diagnostic.as_ref().filter(|d| d.parent == Some(parent)) else { return Err(error) };
        if detail.code == DiagnosticCode::NotFinalized {
            error.msg.push_str(". POSITION balance unknown. Check whether the MOE3 market exists and is active at this parent.");
            return Err(error);
        }
        if detail.code != DiagnosticCode::NativeUnavailable || detail.retry != RetryClass::AfterStateChange {
            return Err(error);
        }
        let Some(get_sink) = refresh.take() else { return Err(error) };
        let next = get_sink().await?;
        if next == parent {
            return Err(error);
        }
        parent = next;
    }
}

fn checked_daa(
    read: &kaspa_rpc_core::GetPalwAcceptanceReadsResponse,
    parent: Hash64,
    deadline: u64,
    expected_daa: Option<u64>,
) -> Result<u64, CliError> {
    if !read.available || read.sink.parse::<Hash64>().ok() != Some(parent) || expected_daa.is_some_and(|daa| daa != read.virtual_daa) {
        return Err(CliError::generic("cannot confirm the refreshed POSITION parent and DAA before signing"));
    }
    if palw_model_sell_window_v1(read.virtual_daa, deadline) != PalwModelSellWindowV1::Live {
        return Err(CliError::generic("order deadline outside the refreshed DAA window"));
    }
    Ok(read.virtual_daa)
}

async fn refreshed_daa(node: &NodeView, parent: Hash64, deadline: u64, expected: Option<u64>) -> Result<u64, CliError> {
    // An empty acceptance read samples the sink and DAA under one virtual-state lock.
    let read = node.client.get_palw_acceptance_reads(Default::default()).await.map_err(rpc_failure)?;
    checked_daa(&read, parent, deadline, expected)
}

fn settlement_note(account: &kaspa_rpc_core::GetMoe3PositionResponse) -> String {
    let Some(report) = &account.settlement else { return String::new() };
    format!(
        ", {:?} at {}/{}, latest {} atoms, settled {} atoms at {}, external {} atoms. Provisional fills may change on reorg",
        report.status,
        account.parent,
        account.root,
        account.balance_atoms,
        report.settled_atoms.as_deref().unwrap_or("unavailable"),
        report.settled.map(|p| format!("{}/{}", p.block, p.root)).unwrap_or_else(|| "unavailable".into()),
        report.external_atoms
    )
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
    let cash = order.side.deposit().map_or(0, |p| p.0);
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
                if fee == room {
                    break;
                }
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

pub(crate) async fn auction_status(
    ctx: &Ctx,
    model: Option<Hash64>,
    orders: Vec<Hash64>,
    round: bool,
    commitment_block: Option<Hash64>,
) -> CliResult {
    if !round && orders.len() > 1 {
        return Err(CliError::generic("use --round for multiple orders"));
    }
    let node = crate::wallet::connect(ctx).await?;
    // Op 243 verifies the selected parent's post-state, never the post-state
    // of the committing header itself. Keep the two hashes separate.
    let pin = match commitment_block {
        Some(block) => block,
        None => sink(&node).await?,
    };
    let view = misaka_palw_sdk::state_carriage_rpc::fetch_state_carriage_v1(&node.client, &node.params, pin)
        .await
        .map_err(CliError::generic)?;
    let mut snapshot = if let Some(m) = model {
        view.state.listing_status(m)
    } else if round {
        view.state.auction_orders(&orders)
    } else {
        view.state.auction_status(orders.first().copied())
    }
    .map_err(|e| CliError::generic(format!("{e:?}")))?;
    if round {
        // Preserve the native queue order. Only the first scheduled rows
        // render outputs in the child whose header committed this state.
        use kaspa_consensus_core::palw_state_v2::{PALW_V2_MAX_PAYOUTS_PER_BLOCK, PALW_V2_MAX_PENDING_PAYOUTS};
        let rows: Vec<_> = view
            .state
            .pending_payouts_iter()
            .take(PALW_V2_MAX_PENDING_PAYOUTS + 1)
            .enumerate()
            .map(|(index, (key, row))| {
                serde_json::json!({
                    "key":key,"owner":row.payload,"sompi":row.amount,"scheduled":index < PALW_V2_MAX_PAYOUTS_PER_BLOCK
                })
            })
            .collect();
        if rows.len() > PALW_V2_MAX_PENDING_PAYOUTS {
            return Err(CliError::generic("oversized native payout queue"));
        }
        snapshot["payouts"] = Value::Array(rows);
    }
    if commitment_block.is_none() && sink(&node).await? != pin {
        return Err(CliError::generic("selected tip changed during auction query"));
    }
    println!(
        "{}",
        serde_json::json!({"selected":view.parent,"committedBy":pin,
        "root":view.state_root,"daa":view.parent_daa,"explicitHeader":commitment_block.is_some(),
        "paramsId":node.params.consensus_params_id(),"auction":snapshot})
    );
    Ok(())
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
    let mut node = crate::wallet::connect(ctx).await?;
    if palw_model_sell_window_v1(node.virtual_daa, deadline) != PalwModelSellWindowV1::Live {
        return Err(CliError::generic("order deadline outside the live DAA window"));
    }
    let key = source.load_key()?;
    let profile = node.params.palw_batch_auction.filter(|p| node.virtual_daa >= p.activation_daa);
    if let Side::Limit { period, nonce, .. } | Side::Replace { period, nonce, .. } | Side::Cancel { period, nonce, .. } = side {
        use kaspa_consensus_core::palw_model_market_v1::moe3::auction::PERIOD_MS;
        let profile = profile.ok_or_else(|| CliError::generic("no active batch auction"))?;
        let payer = Hash64::from_bytes(key.reward_spk_payload());
        let parent = sink(&node).await?;
        let view = misaka_palw_sdk::state_carriage_rpc::fetch_state_carriage_v1(&node.client, &node.params, parent)
            .await
            .map_err(|e| CliError::generic(e.to_string()))?;
        let state = &view.state;
        // The authenticated state lags the live sink by one block. Withhold
        // a new signature if that block changed the signer or market.
        let live = misaka_palw_sdk::moe3_position::read_position(
            &node.client,
            kaspa_rpc_core::GetMoe3PositionRequest {
                parent: parent.to_string(),
                model: model.to_string(),
                owner: payer.to_string(),
                spender: payer.to_string(),
                bond_txid: String::new(),
                bond_index: 0,
            },
        )
        .await
        .map_err(rpc_failure)?;
        let committed = state.moe3_position_view(model, payer, payer, None).map_err(|e| CliError::generic(e.to_string()))?;
        if live.parent != parent.to_string()
            || live.model != model.to_string()
            || live.next_nonce != nonce.to_string()
            || (matches!(side, Side::Limit { .. } | Side::Replace { .. })
                && (live.balance_atoms != committed.balance.to_string()
                    || misaka_palw_sdk::moe3_position::market_amounts(&live).map_err(CliError::generic)? != committed.market))
        {
            return Err(CliError::generic("await the header committing the updated auction balance, nonce or market"));
        }
        node.virtual_daa = refreshed_daa(&node, parent, deadline, Some(node.virtual_daa)).await?;
        let now = state
            .batch_elapsed_ms()
            .map_err(|e| CliError::generic(format!("{e:?}")))?
            .ok_or_else(|| CliError::generic("missing selected batch clock"))?;
        let admissible = if profile.listing.is_some() {
            state.market_phase(model).map_err(|e| CliError::generic(format!("{e:?}")))?.is_some_and(|(signed, _, limits, cancels)| {
                signed == period && limits && (cancels || !matches!(side, Side::Cancel { .. } | Side::Replace { .. }))
            })
        } else {
            period == now / PERIOD_MS
        };
        if !admissible || nonce == u64::MAX || state.moe3_next_nonce(model, payer).ok() != Some(nonce) || bond.is_some() {
            return Err(CliError::generic("check the auction period, signer nonce and wallet POSITION source"));
        }
        let order = Order { genesis: node.params.genesis.hash, model, bond: None, deadline, side };
        if profile.listing.is_some() {
            use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::{LISTING_VIEW, SelectedListing};
            let reply = node
                .client
                .get_palw_fence_schedule(GetPalwFenceScheduleRequest { view: LISTING_VIEW.into(), key: format!("{parent}/{model}") })
                .await
                .map_err(rpc_failure)?;
            if !reply.available || !reply.found || reply.view_json.len() > 512 * 1024 {
                return Err(CliError::generic("selected listing unavailable"));
            }
            let quote: SelectedListing = serde_json::from_str(&reply.view_json).map_err(|e| CliError::generic(e.to_string()))?;
            if quote.selected != parent
                || quote.root.to_string() != live.root
                || quote.params_id != node.params.consensus_params_id()
                || quote.daa != reply.now_daa
                || quote.daa < view.parent_daa
                || quote.daa > node.virtual_daa
                || !state
                    .listing_clock_allows(profile, order, node.virtual_daa, &quote.market)
                    .map_err(|e| CliError::generic(format!("{e:?}")))?
            {
                return Err(CliError::generic("selected listing or order window changed; refresh before signing"));
            }
        }
        let what = match side {
            Side::Limit { tick, .. } | Side::Replace { tick, .. } => {
                let (assets,creator)=state.preview_batch_limit(profile,order,payer,node.virtual_daa,node.params.palw_current_protocol_cut())
                    .map_err(|e|CliError::generic(format!("auction state: {e:?}")))?
                    .ok_or_else(||CliError::generic("limit unavailable on selected branch; check reservations, market authority, amount, fees, expiry and capacity"))?;
                format!("Market {model}, {side:?}, reserve {assets:?}, {}", limit_price_summary(tick, creator))
            }
            Side::Cancel { target, .. } => {
                if !state.batch_order_owned_by(model, target, payer, period) {
                    return Err(CliError::generic("missing owned limit order"));
                }
                format!("Cancel auction order {target} on {model} in period {period}")
            }
            _ => unreachable!(),
        };
        return submit(ctx, &mut node, &key, order, what, yes, parent, None).await;
    }
    if profile.is_some() && matches!(side, Side::Buy { .. } | Side::Sell { .. }) {
        return Err(CliError::generic("this market now accepts position-limit orders only"));
    }
    if side == Side::ClaimLegacy {
        let owner = kaspa_consensus_core::palw_model_market_v1::palw_model_holder_of_pubkey_v1(key.public_key());
        let balance = view(&node, "moe3-legacy-position", format!("{model}/{owner}")).await?;
        if balance["model"].as_str().and_then(|s| s.parse::<Hash64>().ok()) != Some(model)
            || balance["legacyOwner"].as_str().and_then(|s| s.parse::<Hash64>().ok()) != Some(owner)
        {
            return Err(CliError::generic("selected legacy balance differs from the requested model or owner"));
        }
        let parent = balance["selectedBlock"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| CliError::generic("missing or invalid selected legacy POSITION parent"))?;
        let whole = number(&balance, "whole")?;
        if balance["claimable"].as_bool() != Some(true) || whole == 0 {
            return Err(CliError::generic("no migrated whole POSITION available for this signer"));
        }
        let payer = Hash64::from_bytes(key.reward_spk_payload());
        let what = format!("Claim {whole} legacy POSITION for model {model} from {owner} into native wallet {payer}");
        let order = Order { genesis: node.params.genesis.hash, model, bond: None, deadline, side };
        return submit(ctx, &mut node, &key, order, what, yes, parent, None).await;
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
        let client = &node.client;
        let ((account, signer_nonce), parent) = read_selected(
            sink(&node).await?,
            |parent| async move {
                let request = kaspa_rpc_core::GetMoe3PositionRequest {
                    parent: parent.to_string(),
                    model: model.to_string(),
                    owner: owner.to_string(),
                    spender: spender.to_string(),
                    bond_txid: bond.map(|b| b.0.transaction_id.to_string()).unwrap_or_default(),
                    bond_index: bond.map(|b| b.0.index).unwrap_or_default(),
                };
                let account = misaka_palw_sdk::moe3_position::read_position(client, request.clone()).await.map_err(rpc_failure)?;
                let signer_nonce = if owner == payer {
                    account.next_nonce.clone()
                } else {
                    let signer = misaka_palw_sdk::moe3_position::read_position(
                        client,
                        kaspa_rpc_core::GetMoe3PositionRequest {
                            owner: payer.to_string(),
                            bond_txid: String::new(),
                            bond_index: 0,
                            ..request
                        },
                    )
                    .await
                    .map_err(rpc_failure)?;
                    if account.root != signer.root {
                        return Err(CliError::generic("POSITION owner and signer state roots differ"));
                    }
                    signer.next_nonce
                };
                Ok((account, signer_nonce))
            },
            || sink(&node),
        )
        .await?;
        if signer_nonce != nonce.to_string() {
            return Err(CliError::generic(format!("expected signer nonce {signer_nonce}")));
        }
        let quantity = |s: &str| misaka_palw_sdk::moe3_position::atoms(s).map_err(CliError::generic);
        if let Side::Transfer { atoms, .. } | Side::TransferFrom { atoms, .. } = side {
            if atoms > quantity(&account.balance_atoms)? {
                return Err(CliError::generic("insufficient released POSITION"));
            }
            if matches!(side, Side::TransferFrom { .. }) && atoms > quantity(&account.allowance_atoms)? {
                return Err(CliError::generic("insufficient POSITION allowance"));
            }
        }
        let what =
            format!("MOE3 {side:?}, signer {payer}, model {model}, bond {bond:?}, deadline {deadline}{}", settlement_note(&account));
        return submit(ctx, &mut node, &key, order, what, yes, parent, None).await;
    }
    let selected = &node;
    let (initial_parent, initial_creator) = selected_market(selected, model).await?;
    let payer = Hash64::from_bytes(key.reward_spk_payload());
    let ((creator, account), parent) = read_selected(
        initial_parent,
        |parent| async move {
            let creator = if parent == initial_parent {
                initial_creator
            } else {
                let (point, creator) = selected_market(selected, model).await?;
                if point != parent {
                    return Err(CliError::generic("selected MOE3 market changed again during refresh"));
                }
                creator
            };
            let account = misaka_palw_sdk::moe3_position::read_position(
                &selected.client,
                kaspa_rpc_core::GetMoe3PositionRequest {
                    parent: parent.to_string(),
                    model: model.to_string(),
                    owner: payer.to_string(),
                    spender: payer.to_string(),
                    bond_txid: bond.map(|b| b.0.transaction_id.to_string()).unwrap_or_default(),
                    bond_index: bond.map(|b| b.0.index).unwrap_or_default(),
                },
            )
            .await
            .map_err(rpc_failure)?;
            Ok((creator, account))
        },
        || sink(selected),
    )
    .await?;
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
    submit(ctx, &mut node, &key, order, what + &settlement_note(&account), yes, parent, Some(creator)).await
}

async fn submit(
    ctx: &Ctx,
    node: &mut NodeView,
    key: &ValidatorKey,
    order: Order,
    what: String,
    yes: bool,
    parent: Hash64,
    direct_trade_terms: Option<Creator>,
) -> CliResult {
    node.virtual_daa = refreshed_daa(node, parent, order.deadline, None).await?;
    if let Some(terms) = direct_trade_terms {
        check_trade_fee_schedule(&node.params, terms, node.virtual_daa)?;
        if node.params.palw_batch_auction.is_some_and(|p| node.virtual_daa >= p.activation_daa) {
            return Err(CliError::generic("this market now accepts position-limit orders only"));
        }
    }
    let addr = key.funding_address(node.params.prefix());
    let inputs = crate::palw_fp::spendable_candidates_v1(node, &addr).await?;
    refreshed_daa(node, parent, order.deadline, Some(node.virtual_daa)).await?;
    let (tx, fee) = fund_order(&node.params, key, order, inputs)?;
    let result = crate::palw_model::submit_move(ctx, node, tx, fee, &what, yes).await;
    let _ = node.client.disconnect().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        config::params::Params,
        network::{NetworkId, NetworkType},
        tx::PopulatedTransaction,
    };

    #[test]
    fn limit_price_distinguishes_seller_gross_from_proceeds() {
        for (terms, gross) in [(Creator::Registered, 9500), (Creator::LegacyRegistered, 9400), (Creator::Genesis, 9500)] {
            let text = limit_price_summary(100, terms);
            assert!(text.contains("buyer pays 10000 sompi"));
            assert!(text.contains(&format!("seller receives {gross} sompi before seller fees")));
        }
        assert_eq!(Creator::Registered.fees(9500).net, 9025);
    }

    #[test]
    fn selected_trade_fees_distinguish_legacy_from_burn_only() {
        let mut view = serde_json::json!({"market":{}, "tradingAuthorized":true,
            "tradeFeePayeesAdmitted":true, "creator":"registered", "tradeBurnPermille":50});
        assert!(read_creator(&view).is_err());
        view["tradeCreatorPermille"] = 0.into();
        assert_eq!(read_creator(&view).unwrap().fees(100).net, 95);
        view["tradeCreatorPermille"] = 10.into();
        assert_eq!(read_creator(&view).unwrap().fees(100).net, 94);
        view["creator"] = "genesis".into();
        assert!(read_creator(&view).is_err());
        view["tradeCreatorPermille"] = 0.into();
        view["tradeBurnPermille"] = 60.into();
        assert!(read_creator(&view).is_err());
    }

    #[test]
    fn direct_position_quote_must_still_match_the_fee_fence_at_signing() {
        use kaspa_consensus_core::config::params::{DEVNET_PARAMS, ForkActivation};

        let mut params = DEVNET_PARAMS;
        params.palw_moe3_burn_only = Some(ForkActivation::new(200));
        assert!(check_trade_fee_schedule(&params, Creator::LegacyRegistered, 199).is_ok());
        assert!(check_trade_fee_schedule(&params, Creator::LegacyRegistered, 200).is_err());
        assert!(check_trade_fee_schedule(&params, Creator::Registered, 200).is_ok());
        assert!(check_trade_fee_schedule(&params, Creator::Registered, 199).is_err());
        for daa in [199, 200] {
            assert!(check_trade_fee_schedule(&params, Creator::Genesis, daa).is_ok());
        }
    }

    fn diagnostic(parent: Hash64, code: DiagnosticCode, retry: RetryClass) -> CliError {
        let mut detail = kaspa_rpc_core::error::RpcDiagnostic::new(code, retry, "selected state".into());
        detail.parent = Some(parent);
        rpc_failure(kaspa_rpc_core::RpcError::Diagnostic(Box::new(detail)))
    }

    #[tokio::test]
    async fn position_refresh_discards_the_first_read_and_stops_after_one_change() {
        let old = Hash64::from_u64_word(1);
        let new = Hash64::from_u64_word(2);
        for fail_again in [false, true] {
            let mut reads = Vec::new();
            let result = read_selected(
                old,
                |parent| {
                    reads.push(parent);
                    std::future::ready(if parent == old || fail_again {
                        Err(diagnostic(parent, DiagnosticCode::NativeUnavailable, RetryClass::AfterStateChange))
                    } else {
                        Ok(parent)
                    })
                },
                || async { Ok(new) },
            )
            .await;
            assert_eq!(reads, [old, new]);
            if fail_again {
                assert_eq!(result.unwrap_err().diagnostic.unwrap().parent, Some(new));
            } else {
                assert_eq!(result.unwrap(), (new, new));
            }
        }
    }

    #[tokio::test]
    async fn initial_position_read_returns_its_parent_for_signing() {
        let parent = Hash64::from_u64_word(1);
        let result = read_selected(
            parent,
            |_| std::future::ready(Ok(42)),
            || async {
                panic!("a successful initial read has no retry");
            },
        )
        .await
        .unwrap();
        assert_eq!(result, (42, parent));
    }

    #[test]
    fn refreshed_position_rechecks_expiry_rollback_and_funding_clock() {
        use kaspa_consensus_core::palw_model_market_v1::PALW_MODEL_SELL_MAX_WINDOW_DAA_V1;
        let parent = Hash64::from_u64_word(1);
        let deadline = 100 + PALW_MODEL_SELL_MAX_WINDOW_DAA_V1;
        let mut read = kaspa_rpc_core::GetPalwAcceptanceReadsResponse {
            available: true,
            sink: parent.to_string(),
            virtual_daa: 100,
            ..Default::default()
        };
        assert_eq!(checked_daa(&read, parent, deadline, None).unwrap(), 100);
        assert!(checked_daa(&read, Hash64::from_u64_word(2), deadline, None).is_err());
        read.virtual_daa = 99;
        assert!(checked_daa(&read, parent, deadline, None).is_err());
        read.virtual_daa = deadline + 1;
        assert!(checked_daa(&read, parent, deadline, None).is_err());
        read.virtual_daa = deadline;
        assert_eq!(checked_daa(&read, parent, deadline, Some(deadline)).unwrap(), deadline);
        assert!(checked_daa(&read, parent, deadline, Some(100)).is_err());
        read.available = false;
        assert!(checked_daa(&read, parent, deadline, None).is_err());
    }

    #[tokio::test]
    async fn position_refusals_keep_the_diagnostic_without_reusing_the_same_parent() {
        use DiagnosticCode::{NativeUnavailable, NotFinalized};
        use RetryClass::{AfterStateChange, Never};
        let parent = Hash64::from_u64_word(1);
        for (point, code, retry, expected) in [
            (parent, NativeUnavailable, AfterStateChange, 1),
            (Hash64::from_u64_word(2), NativeUnavailable, AfterStateChange, 0),
            (parent, NativeUnavailable, Never, 0),
            (parent, NotFinalized, AfterStateChange, 0),
        ] {
            let mut refreshes = 0;
            let error = read_selected(
                parent,
                |_| std::future::ready(Err::<(), _>(diagnostic(point, code, retry))),
                || {
                    refreshes += 1;
                    std::future::ready(Ok(parent))
                },
            )
            .await
            .unwrap_err();
            assert_eq!(refreshes, expected);
            assert_eq!(error.msg.contains("balance unknown"), code == NotFinalized);
            let detail = error.diagnostic.unwrap();
            assert_eq!((detail.code, detail.retry, detail.parent), (code, retry, Some(point)));
        }
    }

    #[test]
    fn batch_signed_orders_require_activation_and_buy_deposit() {
        use kaspa_consensus_core::palw_state_v2::moe3_order::funded_buy_in_view_for_market;
        use kaspa_consensus_core::utxo::utxo_collection::UtxoCollection;
        let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        let key = ValidatorKey::from_seed([7; 32]);
        let model = Hash64::from_u64_word(22);
        let op = TransactionOutpoint::new(Hash64::from_u64_word(8), 0);
        let spk = kaspa_txscript::pay_to_address_script(&key.funding_address(params.prefix()));
        let entry = UtxoEntry::new(100_000_000, spk, 80, false);
        let view = UtxoCollection::from([(op, entry.clone())]);
        let limit = |buy| Side::Limit { buy, period: 1, tick: 100, lots: 5000, max_fee: 5_000_000, expires_ms: 720000, nonce: 3 };
        use kaspa_consensus_core::palw_state_v2::moe3_order::MarketMode;
        let replace = |buy| Side::Replace {
            buy,
            target: model,
            period: 1,
            tick: 100,
            lots: 5000,
            max_fee: 5_000_000,
            expires_ms: 720000,
            nonce: 3,
        };
        for side in [limit(true), limit(false), Side::Cancel { period: 1, target: model, nonce: 4 }, replace(true), replace(false)] {
            let order = Order { genesis: params.genesis.hash, model, bond: None, deadline: 101, side };
            let (mut tx, fee) = fund_order(&params, &key, order, vec![(op, entry.clone())]).unwrap();
            let pop = PopulatedTransaction::new(&tx, vec![entry.clone()]);
            assert!(Order::accepted_at(&pop, order.genesis, true).is_none());
            assert_eq!(Order::accepted_for_market(&pop, order.genesis, true, true).is_some(), !matches!(side, Side::Replace { .. }));
            assert!(Order::accepted_for_market(&pop, order.genesis, true, MarketMode::Listing).is_some());
            assert_eq!(entry.amount - tx.outputs.iter().map(|o| o.value).sum::<u64>(), fee);
            assert_eq!(funded_buy_in_view_for_market(&tx, order.genesis, &view, true), side == limit(true));
            let paid = side == limit(true) || side == replace(true);
            assert_eq!(funded_buy_in_view_for_market(&tx, order.genesis, &view, MarketMode::Listing), paid);
            if paid {
                assert_eq!(tx.outputs[0].value, 50_000_000);
                assert!(!funded_buy_in_view_for_market(&tx, order.genesis, &view, false));
                tx.outputs[0].value -= 1;
                assert!(!funded_buy_in_view_for_market(&tx, order.genesis, &view, MarketMode::Listing));
                assert!(!funded_buy_in_view_for_market(&tx, order.genesis, &view, true));
            }
        }
    }

    #[test]
    fn exact_funding_builds_one_signed_buy_deposit_without_change() {
        let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        let key = ValidatorKey::from_seed([7; 32]);
        let model = Hash64::from_u64_word(22);
        let gross = 50_000_000;
        let order = Order {
            genesis: params.genesis.hash,
            model,
            bond: None,
            deadline: 101,
            side: Side::Buy { gross, min_atoms: 10, sink_index: 0 },
        };
        let op = TransactionOutpoint::new(Hash64::from_u64_word(8), 0);
        let spk = kaspa_txscript::pay_to_address_script(&key.funding_address(params.prefix()));
        let input = |fee| UtxoEntry::new(gross + fee, spk.clone(), 80, false);
        let sample = key
            .build_moe3_order_tx(
                order,
                &[(op, input(PALW_TX_FEE_FLOOR_SOMPI))],
                PALW_TX_FEE_FLOOR_SOMPI,
                params.storage_mass_parameter,
            )
            .unwrap();
        let calc = MassCalculator::new(
            params.mass_per_tx_byte,
            params.mass_per_script_pub_key_byte,
            params.mass_per_sig_op,
            params.storage_mass_parameter,
        );
        let expected = relay_fee_for_compute_mass(calc.calc_non_contextual_masses(&sample).compute_mass);
        let (tx, fee) = fund_order(&params, &key, order, vec![(op, input(expected))]).unwrap();
        assert_eq!(fee, expected);
        assert_eq!(tx.outputs.len(), 1);
        assert_eq!(tx.outputs[0].value, gross);
        assert!(Order::accepted_at(&PopulatedTransaction::new(&tx, vec![input(expected)]), order.genesis, true).is_some());
        assert!(fund_order(&params, &key, order, vec![(op, input(expected - 1))]).is_err());
    }
}
