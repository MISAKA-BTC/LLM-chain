//! Quote and submit a native MOE3 order against the selected model market.
#[cfg(unix)]
mod journal;
#[cfg(unix)]
pub(crate) use journal::{reserved_inputs, service_acceptance};
mod funding;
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
        moe3_order::{Order, Side, batch::venue::{LISTING_VIEW, SelectedListing}},
    },
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use kaspa_pq_validator_core::{PALW_TX_FEE_FLOOR_SOMPI, ValidatorKey, relay_fee_for_compute_mass};
use kaspa_rpc_core::{GetPalwFenceScheduleRequest, api::rpc::RpcApi, error::{DiagnosticCode, RetryClass}};
use serde_json::Value;
use std::future::Future;

pub(crate) const WALLET_ALLOWANCE_SCOPE: &str =
    "A wallet POSITION allowance covers future released credits for that model up to the remaining allowance. Bond allowances stay separate.";

fn approval_scope(side: Side, bond: Option<PalwBondKeyV2>) -> &'static str {
    match side {
        Side::Approve { atoms: 0, .. } => "This clears the allowance for the selected account and spender.",
        Side::Approve { .. } if bond.is_some() => "This allowance applies only to the selected bond.",
        Side::Approve { .. } => WALLET_ALLOWANCE_SCOPE,
        _ => "",
    }
}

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
    if doc["market"].is_null() {
        return Err(CliError::generic("POSITION balance unknown. Check whether the MOE3 market exists and is active at this parent."));
    }
    if doc["tradingAuthorized"].as_bool() != Some(true) {
        return Err(CliError::generic("selected state has no authorized MOE3 market"));
    }
    let developer = doc["tradeDeveloperPermille"].as_u64();
    if !doc["tradeDeveloperPermille"].is_null() && !matches!(developer, Some(0 | 10))
        || developer != Some(10) && (!doc["developerRecipient"].is_null() || !doc["developerEvidence"].is_null())
    {
        return Err(CliError::generic("contradictory developer fee terms"));
    }
    let terms = (doc["creator"].as_str(), doc["tradeBurnPermille"].as_u64(), doc["tradeCreatorPermille"].as_u64());
    if developer == Some(10) {
        if terms == (Some("registered"), Some(40), Some(0)) && doc["tradeFeePayeesAdmitted"] == true
            && ["developerRecipient", "developerEvidence"].iter().all(|field|
                doc[*field].as_str().and_then(|s| s.parse::<Hash64>().ok()).is_some_and(|id| id != Hash64::default()))
        {
            return Ok(Creator::Developer);
        }
        return Err(CliError::generic("missing or conflicting approved developer terms"));
    }
    match terms {
        (Some("genesis"), Some(50), Some(0)) => Ok(Creator::Genesis),
        (Some("registered"), Some(50), Some(0)) => Ok(Creator::Registered),
        (Some("registered"), Some(50), Some(10)) => Ok(Creator::LegacyRegistered),
        _ => Err(CliError::generic("selected market has no authenticated creator terms")),
    }
}

fn market_snapshot(doc: &Value) -> Result<MarketAmounts, CliError> {
    let market = &doc["market"];
    let amounts = MarketAmounts {
        inventory: number(market, "inventory")?, holders: number(market, "holders")?,
        retired: number(market, "retired")?, issued: number(market, "issued")?,
        real_cash: number(market, "realCash")?, virtual_cash: number(market, "virtualCash")?,
        seed_floor: number(market, "seedFloor")?,
    };
    amounts.effective_reserve().map_err(|_| CliError::generic("invalid selected market supply or reserve"))?;
    Ok(amounts)
}

async fn selected_market(node: &NodeView, model: Hash64) -> Result<(Hash64, Creator, MarketAmounts), CliError> {
    let doc = view(node, "moe3-market", model.to_string()).await?;
    if doc["model"].as_str().and_then(|s| s.parse::<Hash64>().ok()) != Some(model) {
        return Err(CliError::generic("selected market differs from the requested model"));
    }
    let parent = doc["selectedBlock"].as_str().and_then(|s| s.parse().ok())
        .ok_or_else(|| CliError::generic("missing or invalid selected market parent"))?;
    let terms = read_creator(&doc)?;
    let daa = doc["nowDaa"].as_u64().ok_or_else(|| CliError::generic("missing market DAA"))?;
    check_trade_fee_schedule(&node.params, terms, daa)?;
    Ok((parent, terms, market_snapshot(&doc)?))
}

fn check_trade_fee_schedule(params: &kaspa_consensus_core::config::params::Params, terms: Creator, daa: u64) -> Result<(), CliError> {
    if terms == Creator::Developer {
        return if params.bondless_model_registration() { Ok(()) } else { Err(CliError::generic("unexpected HF fee contract")) };
    }
    if terms != Creator::Genesis && (terms == Creator::Registered) != params.moe3_burn_only_at(daa) {
        return Err(CliError::generic("selected market fee schedule differs from network parameters"));
    }
    Ok(())
}

// Legacy replies without the import extension carry no generation number.
// The network-specific verdict decides whether such a reply is usable.
pub(crate) async fn publication_epoch(node: &NodeView) -> Result<Option<u64>, CliError> {
    let status = node.client.get_palw_node_status().await.map_err(rpc_failure)?;
    crate::wallet::node_import_verdict(&node.params, &status)?;
    Ok(status.import_session_available.then_some(status.import_session_epoch))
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
        if next == parent { return Err(error); }
        parent = next;
    }
}

fn checked_daa(
    read: &kaspa_rpc_core::GetPalwAcceptanceReadsResponse,
    parent: Hash64,
    deadline: u64,
    expected_daa: Option<u64>,
) -> Result<u64, CliError> {
    if !read.available || read.sink.parse::<Hash64>().ok() != Some(parent)
        || expected_daa.is_some_and(|daa| daa != read.virtual_daa)
    {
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

enum SigningQuote {
    Position(Option<Hash64>),
    Direct(Creator, Hash64),
    Listing { selected: Box<SelectedListing>, virtual_daa: u64 },
}

impl SigningQuote {
    fn root(&self) -> Option<Hash64> {
        match self {
            Self::Position(root) => *root,
            Self::Direct(_, root) => Some(*root),
            Self::Listing { selected, .. } => Some(selected.root),
        }
    }

    fn pinned_daa(&self) -> Option<u64> {
        match self {
            Self::Listing { virtual_daa, .. } => Some(*virtual_daa),
            _ => None,
        }
    }
}

// A configured but unadopted book must never silently downgrade a trade
// to the earlier direct pool path, including a cut crossed while funding.
fn active_book(
    params: &kaspa_consensus_core::config::params::Params, daa: u64,
) -> Result<Option<kaspa_consensus_core::palw_state_v2::moe3_order::batch::Profile>, CliError> {
    let active = params.palw_market_book_at(daa);
    if active != params.palw_batch_auction.filter(|p| daa >= p.activation_daa) {
        return Err(CliError::generic("configured market book differs from the adopted transaction contract"));
    }
    Ok(active)
}

// The public history reader can be available before the new-order cut.
// Check both clocks on each read, including the read after funding.
fn listing_version_matches(market: &serde_json::Value, selected: bool, candidate: bool) -> bool {
    use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::{internal_period, period_v7};
    let Some(period) = market["signedPeriod"].as_str().and_then(|s| s.parse::<u64>().ok().filter(|n| n.to_string() == s))
    else { return false };
    if period_v7(period) {
        selected && candidate && market["marketRules"] == "T13-MARKET-1"
            && market["waitingForDraw"] == false && market["auctionControl"]["waiting"] == false
    } else {
        internal_period(false, period).is_some() && market.get("marketRules").is_none()
            && market.get("waitingForDraw").is_none() && market.get("auctionControl").is_none()
    }
}

async fn selected_listing(node: &NodeView, parent: Hash64, model: Hash64) -> Result<SelectedListing, CliError> {
    let reply = node.client.get_palw_fence_schedule(GetPalwFenceScheduleRequest {
        view: LISTING_VIEW.into(), key: format!("{parent}/{model}"),
    }).await.map_err(rpc_failure)?;
    if !reply.available || !reply.found || reply.view_json.len() > 512 * 1024 {
        return Err(CliError::generic("selected listing unavailable"));
    }
    let quote: SelectedListing = serde_json::from_str(&reply.view_json).map_err(|e| CliError::generic(e.to_string()))?;
    let book = active_book(&node.params, quote.daa)?;
    if quote.selected != parent || quote.params_id != node.params.consensus_params_id()
        || quote.daa != reply.now_daa || quote.daa > node.virtual_daa
        || quote.market["model"] != serde_json::json!(model)
        || !listing_version_matches(&quote.market, node.params.t13_market_1_at(quote.daa), node.params.t13_market_1_at(node.virtual_daa))
        || book.and_then(|p| p.listing).is_none()
        || book != active_book(&node.params, node.virtual_daa)?
    {
        return Err(CliError::generic("selected listing changed; refresh before signing"));
    }
    Ok(quote)
}

fn recheck_listing(before: &SelectedListing, after: &SelectedListing) -> CliResult {
    if before != after {
        return Err(CliError::generic("listing changed during funding; refresh before signing"));
    }
    Ok(())
}

fn settlement_note(account: &kaspa_rpc_core::GetMoe3PositionResponse) -> String {
    let Some(report) = &account.settlement else {
        return format!(
            ", selected balance {} atoms at {}/{}. Settlement unconfirmed, external availability unknown",
            account.balance_atoms, account.parent, account.root
        );
    };
    format!(", {:?} at {}/{}, latest {} atoms, settled {} atoms at {}, external {} atoms. Provisional fills may change on reorg",
        report.status, account.parent, account.root, account.balance_atoms,
        report.settled_atoms.as_deref().unwrap_or("unavailable"),
        report.settled.map(|p| format!("{}/{}", p.block, p.root)).unwrap_or_else(|| "unavailable".into()),
        report.external_atoms)
}

#[cfg(test)]
fn fund_order(
    params: &kaspa_consensus_core::config::params::Params, key: &ValidatorKey,
    order: Order, candidates: Vec<(TransactionOutpoint, UtxoEntry)>,
) -> Result<(Transaction, u64), CliError> {
    let plan = funding::plan(params, Hash64::from_bytes(key.reward_spk_payload()), order, candidates)?;
    Ok((plan.sign(params, key, order)?, plan.fee))
}

pub(crate) async fn account(ctx: &Ctx, model: Hash64, owner: Hash64, bond: Option<&str>) -> CliResult {
    let bond = bond.map(crate::bond::parse_outpoint).transpose()?.map(PalwBondKeyV2);
    let node = crate::wallet::connect(ctx).await?;
    for _ in 0..2 {
        let tip = sink(&node).await?;
        // The activation boundary belongs to this header, even if the
        // wallet's last virtual DAA sample is already one block newer.
        let rpc = node.client.get_block(tip, false).await.map_err(rpc_failure)?.header;
        let declared = rpc.hash;
        let header = kaspa_consensus_core::header::Header::try_from(rpc).map_err(rpc_failure)?;
        if tip == Hash64::default() || declared != tip || header.hash != tip {
            return Err(CliError::generic("POSITION account header differs from the selected tip"));
        }
        // Use the same checked state carriage, wallet, sell reservations and
        // protected settlement as position-holdings. A changed tip invalidates
        // the complete read even if the new branch reports the same balance.
        misaka_palw_sdk::moe3_settlement::OrderContract::from_params(&node.params, header.daa_score)
            .map_err(CliError::generic)?;
        let read = misaka_palw_sdk::moe3_position::holdings::read_holdings(
            &node.client, &node.params, tip, model, owner, bond, None,
        ).await;
        if sink(&node).await? != tip { continue; }
        let doc = read.map_err(CliError::generic)?;
        println!("{doc}");
        return Ok(());
    }
    Err(CliError::generic("POSITION account view changed, repeat the read"))
}

pub(crate) async fn holdings(
    ctx: &Ctx, model: Hash64, owner: Hash64, bond: Option<&str>, claim: Option<Hash64>,
) -> CliResult {
    let bond = bond.map(crate::bond::parse_outpoint).transpose()?.map(PalwBondKeyV2);
    let node = crate::wallet::connect(ctx).await?;
    let doc = misaka_palw_sdk::moe3_position::holdings::read_holdings(
        &node.client, &node.params, sink(&node).await?, model, owner, bond, claim,
    ).await.map_err(CliError::generic)?;
    println!("{doc}");
    Ok(())
}

pub(crate) async fn auction_status(
    ctx: &Ctx, model: Option<Hash64>, orders: Vec<Hash64>, round: bool, commitment_block: Option<Hash64>,
) -> CliResult {
    if !round && orders.len() > 1 {
        return Err(CliError::generic("use --round for multiple orders"));
    }
    let node = crate::wallet::connect(ctx).await?;
    let session = node.client.read_session();
    let start = publication_epoch(&node).await?;
    // Op 243 verifies the selected parent's post-state, never the post-state
    // of the committing header itself. Keep the two hashes separate.
    let pin = match commitment_block {
        Some(block) => block,
        None => sink(&node).await?,
    };
    let view = misaka_palw_sdk::state_carriage_rpc::fetch_state_carriage_v1(&node.client, &node.params, pin)
        .await.map_err(CliError::generic)?;
    active_book(&node.params, view.parent_daa)?.ok_or_else(|| CliError::generic("no adopted auction at the committed parent"))?;
    let mut snapshot = if let Some(m)=model {
        view.state.selected_listing(&node.params, m).map(|quote| quote.market)
    } else if round {
        view.state.auction_orders(&orders)
    } else {
        view.state.auction_status(orders.first().copied())
    }.map_err(|e| CliError::generic(format!("{e:?}")))?;
    if round {
        // Preserve the native queue order. Only the first scheduled rows
        // render outputs in the child whose header committed this state.
        use kaspa_consensus_core::palw_state_v2::{PALW_V2_MAX_PENDING_PAYOUTS, PALW_V2_MAX_PAYOUTS_PER_BLOCK};
        let rows: Vec<_> = view.state.pending_payouts_iter().take(PALW_V2_MAX_PENDING_PAYOUTS + 1)
            .enumerate().map(|(index, (key, row))| serde_json::json!({
                "key":key,"owner":row.payload,"sompi":row.amount,"scheduled":index < PALW_V2_MAX_PAYOUTS_PER_BLOCK
            })).collect();
        if rows.len() > PALW_V2_MAX_PENDING_PAYOUTS {
            return Err(CliError::generic("oversized native payout queue"));
        }
        snapshot["payouts"] = Value::Array(rows);
    }
    let published = publication_epoch(&node).await?;
    if (commitment_block.is_none() && sink(&node).await? != pin)
        || start != published
        || !node.client.same_read_session(&session)
    {
        return Err(CliError::generic("selected tip, import generation or session changed during auction query"));
    }
    println!("{}", serde_json::json!({"selected":view.parent,"committedBy":pin,
        "root":view.state_root,"daa":view.parent_daa,"explicitHeader":commitment_block.is_some(),
        "paramsId":node.params.consensus_params_id(),"auction":snapshot}));
    Ok(())
}

fn check_position_safety(account: &kaspa_rpc_core::GetMoe3PositionResponse) -> CliResult {
    if account.settlement.as_ref().is_some_and(|p|
        p.status == kaspa_consensus_core::market_external_v1::PositionStatus::SafetyStop
    ) {
        return Err(CliError::generic("POSITION settlement safety stop. Preserve existing orders and reservations."));
    }
    Ok(())
}

// Shared by the original review and first dispatch after a restart.
// A legacy claim or a pool trade must never fall through to the nonce path.
async fn review_nonce_order(
    node: &NodeView, payer: Hash64, order: Order,
) -> Result<(String, Hash64, SigningQuote), CliError> {
    let Order { model, bond, deadline, side, .. } = order;
    let profile = active_book(&node.params, node.virtual_daa)?;
    if let Side::Limit{period,nonce,..}|Side::Replace{period,nonce,..}|Side::Cancel{period,nonce,..}=side {
        use kaspa_consensus_core::palw_model_market_v1::moe3::auction::PERIOD_MS;
        let profile=profile.ok_or_else(||CliError::generic("no active batch auction"))?;
        let parent=sink(node).await?;
        let view=misaka_palw_sdk::state_carriage_rpc::fetch_state_carriage_v1(&node.client,&node.params,parent)
            .await.map_err(|e|CliError::generic(e.to_string()))?;
        let state=&view.state;
        // The authenticated state lags the live sink by one block. Withhold
        // a new signature if that block changed the signer or market.
        let live = misaka_palw_sdk::moe3_position::read_position(&node.client, kaspa_rpc_core::GetMoe3PositionRequest {
            parent: parent.to_string(), model: model.to_string(), owner: payer.to_string(), spender: payer.to_string(),
            bond_txid: String::new(), bond_index: 0,
        }).await.map_err(rpc_failure)?;
        check_position_safety(&live)?;
        let committed = state.moe3_position_view(model, payer, payer, None).map_err(|e| CliError::generic(e.to_string()))?;
        if live.parent != parent.to_string() || live.model != model.to_string()
            || live.next_nonce != nonce.to_string()
            || (matches!(side, Side::Limit { .. }|Side::Replace{..}) && (live.balance_atoms != committed.balance.to_string()
                || misaka_palw_sdk::moe3_position::market_amounts(&live).map_err(CliError::generic)? != committed.market)) {
            return Err(CliError::generic("await the header committing the updated auction balance, nonce or market"));
        }
        refreshed_daa(node, parent, deadline, Some(node.virtual_daa)).await?;
        let now=state.batch_elapsed_ms().map_err(|e|CliError::generic(format!("{e:?}")))?
            .ok_or_else(||CliError::generic("missing selected batch clock"))?;
        let admissible=if profile.listing.is_some(){
            state.market_phase(model).map_err(|e|CliError::generic(format!("{e:?}")))?
                .is_some_and(|(signed,_,limits,cancels)|signed==period && limits && (cancels || !matches!(side,Side::Cancel{..}|Side::Replace{..})))
        }else{period==now/PERIOD_MS};
        if !admissible || nonce == u64::MAX || state.moe3_next_nonce(model,payer).ok()!=Some(nonce) || bond.is_some(){
            return Err(CliError::generic("check the auction period, signer nonce and wallet POSITION source"))
        }
        let signing_quote = if profile.listing.is_some() {
            let quote = selected_listing(node, parent, model).await?;
            if quote.root.to_string() != live.root || quote.daa < view.parent_daa
                || !state.listing_clock_allows(profile, order, node.virtual_daa, &quote.market).map_err(|e| CliError::generic(format!("{e:?}")))?
            {
                return Err(CliError::generic("selected listing or order window changed; refresh before signing"));
            }
            SigningQuote::Listing { selected: Box::new(quote), virtual_daa: node.virtual_daa }
        } else {
            SigningQuote::Position(Some(live.root.parse().map_err(|_|CliError::generic("invalid POSITION root"))?))
        };
        let what=match side {
            Side::Limit{tick,..}|Side::Replace{tick,..}=>{
                let (assets,creator)=state.preview_batch_limit(profile,order,payer,node.virtual_daa,node.params.palw_current_protocol_cut())
                    .map_err(|e|CliError::generic(format!("auction state: {e:?}")))?
                    .ok_or_else(||CliError::generic("limit unavailable on selected branch; check reservations, market authority, amount, fees, expiry and capacity"))?;
                format!("Market {model}, {side:?}, reserve {assets:?}, {}", limit_price_summary(tick, creator))
            }
            Side::Cancel{target,..}=>{
                if !state.batch_order_owned_by(model,target,payer,period){return Err(CliError::generic("missing owned limit order"))}
                format!("Cancel auction order {target} on {model} in period {period}")
            }
            _=>unreachable!(),
        };
        return Ok((what + &settlement_note(&live), parent, signing_quote));
    }
    if matches!(side, Side::Transfer { .. } | Side::Approve { .. } | Side::TransferFrom { .. }) {
        let (owner, spender, nonce) = match side {
            Side::Transfer { nonce, .. } => (payer, payer, nonce),
            Side::Approve { spender, nonce, .. } => (payer, spender, nonce),
            Side::TransferFrom { owner, nonce, .. } => (owner, payer, nonce),
            _ => unreachable!(),
        };
        let client = &node.client;
        let ((account, signer_nonce), parent) = read_selected(sink(node).await?, |parent| async move {
            let request = kaspa_rpc_core::GetMoe3PositionRequest {
                parent: parent.to_string(), model: model.to_string(), owner: owner.to_string(), spender: spender.to_string(),
                bond_txid: bond.map(|b| b.0.transaction_id.to_string()).unwrap_or_default(),
                bond_index: bond.map(|b| b.0.index).unwrap_or_default(),
            };
            let account = misaka_palw_sdk::moe3_position::read_position(client, request.clone()).await.map_err(rpc_failure)?;
            check_position_safety(&account)?;
            let signer_nonce = if owner == payer { account.next_nonce.clone() } else {
                let signer = misaka_palw_sdk::moe3_position::read_position(client, kaspa_rpc_core::GetMoe3PositionRequest {
                    owner: payer.to_string(), bond_txid: String::new(), bond_index: 0, ..request
                }).await.map_err(rpc_failure)?;
                check_position_safety(&signer)?;
                if account.root != signer.root || account.settlement.as_ref().map(|s| (s.profile, s.safe, s.settled))
                    != signer.settlement.as_ref().map(|s| (s.profile, s.safe, s.settled)) { return Err(CliError::generic("POSITION owner and signer state roots differ")); }
                signer.next_nonce
            };
            Ok((account, signer_nonce))
        }, || sink(node)).await?;
        if nonce == u64::MAX { return Err(CliError::generic("POSITION signer nonce exhausted")); }
        if signer_nonce != nonce.to_string() { return Err(CliError::generic(format!("expected signer nonce {signer_nonce}"))); }
        let quantity = |s: &str| misaka_palw_sdk::moe3_position::atoms(s).map_err(CliError::generic);
        if let Side::Transfer { atoms, .. } | Side::TransferFrom { atoms, .. } = side {
            if atoms > quantity(&account.balance_atoms)? { return Err(CliError::generic("insufficient released POSITION")); }
            if matches!(side, Side::TransferFrom { .. }) && atoms > quantity(&account.allowance_atoms)? {
                return Err(CliError::generic("insufficient POSITION allowance"));
            }
        }
        let mut what = format!("MOE3 {side:?}, signer {payer}, model {model}, bond {bond:?}, deadline {deadline}{}", settlement_note(&account));
        let scope = approval_scope(side, bond);
        if !scope.is_empty() {
            what.push(' ');
            what.push_str(scope);
        }
        return Ok((what, parent, SigningQuote::Position(Some(account.root.parse().map_err(|_|CliError::generic("invalid POSITION root"))?))));
    }
    Err(CliError::generic("this POSITION operation cannot resume by nonce"))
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
    if !matches!(side, Side::Buy { .. } | Side::Sell { .. } | Side::ClaimLegacy) {
        let session = node.client.read_session();
        let start = publication_epoch(&node).await?;
        let order = Order { genesis: node.params.genesis.hash, model, bond, deadline, side };
        let payer = Hash64::from_bytes(key.reward_spk_payload());
        let (what, parent, quote) = review_nonce_order(&node, payer, order).await?;
        let published = publication_epoch(&node).await?;
        if start != published
            || !node.client.same_read_session(&session)
        {
            return Err(CliError::generic("POSITION session changed before funding"));
        }
        return submit(ctx, &mut node, &key, order, what, yes, parent, quote).await;
    }
    let profile = active_book(&node.params, node.virtual_daa)?;
    if profile.is_some() && matches!(side,Side::Buy{..}|Side::Sell{..}){
        return Err(CliError::generic("this market now accepts position-limit orders only"))
    }
    if side == Side::ClaimLegacy {
        let owner = kaspa_consensus_core::palw_model_market_v1::palw_model_holder_of_pubkey_v1(key.public_key());
        let balance = view(&node, "moe3-legacy-position", format!("{model}/{owner}")).await?;
        if balance["model"].as_str().and_then(|s| s.parse::<Hash64>().ok()) != Some(model)
            || balance["legacyOwner"].as_str().and_then(|s| s.parse::<Hash64>().ok()) != Some(owner)
        {
            return Err(CliError::generic("selected legacy balance differs from the requested model or owner"));
        }
        let parent = balance["selectedBlock"].as_str().and_then(|s| s.parse().ok())
            .ok_or_else(|| CliError::generic("missing or invalid selected legacy POSITION parent"))?;
        let whole = number(&balance, "whole")?;
        if balance["claimable"].as_bool() != Some(true) || whole == 0 {
            return Err(CliError::generic("no migrated whole POSITION available for this signer"));
        }
        let payer = Hash64::from_bytes(key.reward_spk_payload());
        let what = format!("Claim {whole} legacy POSITION for model {model} from {owner} into native wallet {payer}");
        let order = Order { genesis: node.params.genesis.hash, model, bond: None, deadline, side };
        return submit(ctx, &mut node, &key, order, what, yes, parent, SigningQuote::Position(None)).await;
    }
    let selected = &node;
    let (initial_parent, initial_creator, initial_market) = selected_market(selected, model).await?;
    let payer = Hash64::from_bytes(key.reward_spk_payload());
    let ((creator, account), parent) = read_selected(initial_parent, |parent| async move {
        let (creator, amounts) = if parent == initial_parent { (initial_creator, initial_market) } else {
            let (point, creator, amounts) = selected_market(selected, model).await?;
            if point != parent { return Err(CliError::generic("selected MOE3 market changed again during refresh")); }
            (creator, amounts)
        };
        let account = misaka_palw_sdk::moe3_position::read_position(&selected.client, kaspa_rpc_core::GetMoe3PositionRequest {
            parent: parent.to_string(), model: model.to_string(), owner: payer.to_string(), spender: payer.to_string(),
            bond_txid: bond.map(|b| b.0.transaction_id.to_string()).unwrap_or_default(),
            bond_index: bond.map(|b| b.0.index).unwrap_or_default(),
        }).await.map_err(rpc_failure)?;
        check_position_safety(&account)?;
        if misaka_palw_sdk::moe3_position::market_amounts(&account).map_err(CliError::generic)? != amounts {
            return Err(CliError::generic("selected market and POSITION account disagree on supply or reserve"));
        }
        Ok((creator, account))
    }, || sink(selected)).await?;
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
    submit(ctx, &mut node, &key, order, what + &settlement_note(&account), yes, parent, SigningQuote::Direct(creator, account.root.parse().map_err(|_| CliError::generic("invalid POSITION root"))?)).await
}

async fn submit(
    ctx: &Ctx, node: &mut NodeView, key: &ValidatorKey, order: Order, what: String, yes: bool,
    parent: Hash64, quote: SigningQuote,
) -> CliResult {
    let session = node.client.read_session();
    let epoch = publication_epoch(node).await?;
    node.virtual_daa = refreshed_daa(node, parent, order.deadline, quote.pinned_daa()).await?;
    if let SigningQuote::Direct(terms, _) = &quote {
        check_trade_fee_schedule(&node.params, *terms, node.virtual_daa)?;
        if active_book(&node.params, node.virtual_daa)?.is_some() {
            return Err(CliError::generic("this market now accepts position-limit orders only"));
        }
    }
    let addr = key.funding_address(node.params.prefix());
    let inputs = crate::palw_fp::position_candidates(node, &addr).await?;
    // Funding may have crossed a cancellation lock or a clearing boundary.
    // Compare the entire bounded quote, including the selected state root.
    if let SigningQuote::Listing { selected, .. } = &quote {
        recheck_listing(&selected, &selected_listing(node, parent, order.model).await?)?;
    }
    refreshed_daa(node, parent, order.deadline, Some(node.virtual_daa)).await?;
    if epoch != publication_epoch(node).await? || !node.client.same_read_session(&session) {
        return Err(CliError::generic("POSITION session or import generation changed during funding"));
    }
    let payer = Hash64::from_bytes(key.reward_spk_payload());
    let result = if yes {
        #[cfg(unix)]
        {
            journal::submit(ctx, node, key, order, inputs, parent, quote.root(), &what, &session, epoch).await
        }
        #[cfg(not(unix))]
        { Err(CliError::generic("POSITION submission requires protected native signing storage")) }
    } else {
        #[cfg(unix)]
        let inputs = journal::preview_inputs(order.genesis, inputs)?;
        let plan = funding::plan(&node.params, payer, order, inputs)?;
        // A preview carries no valid signatures. Never pass its shape to a transport.
        crate::palw_model::submit_move(ctx, node, plan.template, plan.fee, &what, false).await
    };
    let _ = node.client.disconnect().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{config::params::Params, network::{NetworkId, NetworkType}, tx::PopulatedTransaction};

    #[test]
    fn approval_preview_distinguishes_future_wallet_credits_bond_only_and_revocation() {
        let spender = Hash64::from_u64_word(4);
        let bond = PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_u64_word(5), 0));
        let approval = Side::Approve { spender, atoms: 9, nonce: 3 };
        assert_eq!(approval_scope(approval, None), WALLET_ALLOWANCE_SCOPE);
        assert!(approval_scope(approval, Some(bond)).contains("only to the selected bond"));
        assert!(approval_scope(Side::Approve { spender, atoms: 0, nonce: 4 }, None).contains("clears"));
    }

    #[test]
    fn selected_market_contract_preserves_atom_precision_and_conserves_supply() {
        let mut doc = serde_json::json!({"market": {
            "realCash":"100","virtualCash":"1","seedFloor":"99","inventory":"2",
            "holders":"9007199254740993","retired":"3","issued":"9007199254740998"
        }});
        assert_eq!(market_snapshot(&doc).unwrap().holders, 9_007_199_254_740_993);
        doc["market"]["holders"] = serde_json::json!("9007199254740992");
        assert!(market_snapshot(&doc).is_err());
        doc["market"]["holders"] = serde_json::json!("9007199254740993");
        doc["market"]["seedFloor"] = serde_json::json!("101");
        assert!(market_snapshot(&doc).is_err());
    }

    #[test]
    fn an_unadopted_listing_cannot_enable_limits_or_fall_back_to_pool_trades() {
        use kaspa_consensus_core::{
            config::params::{DEVNET_PARAMS, MAINNET_PARAMS, TESTNET_PARAMS},
            palw_state_v2::moe3_order::batch::{Profile, venue::Policy},
        };
        for mut p in [MAINNET_PARAMS, TESTNET_PARAMS, DEVNET_PARAMS] {
            p.palw_batch_auction = Some(Profile {
                activation_daa: 10, max_step_ms: 100, lot_atoms: 1, max_tick: 150, max_orders: 8, max_lots: 100,
                mdc: None, listing: Some(Policy { low: 95, reference: 100, high: 105, max_matches: 4 }),
            });
            assert!(active_book(&p, 9).unwrap().is_none());
            assert!(active_book(&p, 10).is_err());
            assert!(active_book(&p, 11).is_err());
        }
    }

    #[test]
    fn signing_preserves_legacy_periods_and_requires_the_selected_and_candidate_v7_cut() {
        use kaspa_consensus_core::palw_state_v2::moe3_order::batch::venue::{ROUND_BASE, MARKET_1_ROUND_BASE, MARKET_1_CONTINUOUS};
        let mut m = serde_json::json!({"signedPeriod":ROUND_BASE.to_string()});
        assert!(listing_version_matches(&m, false, false));
        m["marketRules"] = serde_json::json!("T13-MARKET-1");
        m["waitingForDraw"] = serde_json::json!(false);
        m["auctionControl"] = serde_json::json!({"waiting":false});
        assert!(!listing_version_matches(&m, true, true));
        for period in [MARKET_1_ROUND_BASE, MARKET_1_ROUND_BASE + 39, MARKET_1_CONTINUOUS] {
            m["signedPeriod"] = serde_json::json!(period.to_string());
            assert!(listing_version_matches(&m, true, true));
            assert!(!listing_version_matches(&m, false, true));
            assert!(!listing_version_matches(&m, true, false));
        }
        m["auctionControl"]["waiting"] = serde_json::json!(true);
        assert!(!listing_version_matches(&m, true, true));
    }

    #[test]
    fn signing_listing_rechecks_virtual_daa_root_and_market_clock() {
        let parent = Hash64::from_u64_word(1);
        let selected = SelectedListing {
            selected: parent,
            daa: 99,
            root: Hash64::from_u64_word(2),
            params_id: Default::default(),
            market: serde_json::json!({"elapsedMs":599999,"clockAllowsCancel":true}),
        };
        let quote = SigningQuote::Listing { selected: Box::new(selected.clone()), virtual_daa: 100 };
        let mut read = kaspa_rpc_core::GetPalwAcceptanceReadsResponse {
            available: true, sink: parent.to_string(), virtual_daa: 100, ..Default::default()
        };
        assert_eq!(checked_daa(&read, parent, 101, quote.pinned_daa()).unwrap(), 100);
        read.virtual_daa = 101;
        assert!(checked_daa(&read, parent, 101, quote.pinned_daa()).is_err());
        assert_eq!(SigningQuote::Position(None).pinned_daa(), None);
        assert_eq!(SigningQuote::Direct(Creator::Genesis, Hash64::default()).pinned_daa(), None);
        assert!(recheck_listing(&selected, &selected).is_ok());
        let changed = SelectedListing { root: Hash64::from_u64_word(3), ..selected.clone() };
        assert!(recheck_listing(&selected, &changed).is_err());
        let locked = SelectedListing {
            market: serde_json::json!({"elapsedMs":600000,"clockAllowsCancel":false}),
            ..selected.clone()
        };
        assert!(recheck_listing(&selected, &locked).is_err());
    }

    #[test]
    fn missing_settlement_is_distinct_from_zero_settled_or_external_balance() {
        let account = kaspa_rpc_core::GetMoe3PositionResponse {
            parent: "tip".into(), root: "root".into(), balance_atoms: "123".into(), ..Default::default()
        };
        let note = settlement_note(&account);
        assert!(note.contains("selected balance 123 atoms at tip/root"));
        assert!(note.contains("Settlement unconfirmed"));
        assert!(note.contains("external availability unknown"));
        assert!(!note.contains("external 0 atoms"));
    }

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
    fn developer_share_requires_a_selected_recipient_and_no_legacy_surcharge() {
        let mut view = serde_json::json!({"market":{}, "tradingAuthorized":true, "tradeFeePayeesAdmitted":true,
            "creator":"registered", "tradeBurnPermille":40, "tradeCreatorPermille":0, "tradeDeveloperPermille":10,
            "developerRecipient":Hash64::from_u64_word(1), "developerEvidence":Hash64::from_u64_word(2)});
        assert_eq!(read_creator(&view).unwrap(), Creator::Developer);
        for (k, v) in [("creator", serde_json::json!("genesis")), ("developerEvidence", Value::Null),
            ("developerRecipient", Value::Null), ("tradeCreatorPermille", 10.into()), ("tradeBurnPermille", 50.into())] {
            let prev = view[k].clone();
            view[k] = v;
            assert!(read_creator(&view).is_err());
            view[k] = prev;
        }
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
            let result = read_selected(old, |parent| {
                reads.push(parent);
                std::future::ready(if parent == old || fail_again {
                    Err(diagnostic(parent, DiagnosticCode::NativeUnavailable, RetryClass::AfterStateChange))
                } else {
                    Ok(parent)
                })
            }, || async { Ok(new) }).await;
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
        let result = read_selected(parent, |_| std::future::ready(Ok(42)), || async {
            panic!("a successful initial read has no retry");
        }).await.unwrap();
        assert_eq!(result, (42, parent));
    }

    #[test]
    fn refreshed_position_rechecks_expiry_rollback_and_funding_clock() {
        use kaspa_consensus_core::palw_model_market_v1::PALW_MODEL_SELL_MAX_WINDOW_DAA_V1;
        let parent = Hash64::from_u64_word(1);
        let deadline = 100 + PALW_MODEL_SELL_MAX_WINDOW_DAA_V1;
        let mut read = kaspa_rpc_core::GetPalwAcceptanceReadsResponse {
            available: true, sink: parent.to_string(), virtual_daa: 100, ..Default::default()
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
            let error = read_selected(parent, |_| std::future::ready(Err::<(), _>(diagnostic(point, code, retry))), || {
                refreshes += 1;
                std::future::ready(Ok(parent))
            }).await.unwrap_err();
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
        let entry=UtxoEntry::new(100_000_000,spk,80,false);
        let view=UtxoCollection::from([(op,entry.clone())]);
        let limit=|buy| Side::Limit {buy,period:1,tick:100,lots:5000,max_fee:5_000_000,expires_ms:720000,nonce:3};
        use kaspa_consensus_core::palw_state_v2::moe3_order::MarketMode;
        let replace=|buy|Side::Replace{buy,target:model,period:1,tick:100,lots:5000,max_fee:5_000_000,expires_ms:720000,nonce:3};
        for side in [limit(true),limit(false),Side::Cancel{period:1,target:model,nonce:4},replace(true),replace(false)] {
            let order=Order{genesis:params.genesis.hash,model,bond:None,deadline:101,side};
            let (mut tx,fee)=fund_order(&params,&key,order,vec![(op,entry.clone())]).unwrap();
            let pop=PopulatedTransaction::new(&tx,vec![entry.clone()]);
            assert!(Order::accepted_at(&pop,order.genesis,true).is_none());
            assert_eq!(Order::accepted_for_market(&pop,order.genesis,true,true).is_some(), !matches!(side,Side::Replace{..}));
            assert!(Order::accepted_for_market(&pop,order.genesis,true,MarketMode::Listing).is_some());
            assert_eq!(entry.amount-tx.outputs.iter().map(|o|o.value).sum::<u64>(),fee);
            assert_eq!(funded_buy_in_view_for_market(&tx,order.genesis,&view,true),side==limit(true));
            let paid = side==limit(true) || side==replace(true);
            assert_eq!(funded_buy_in_view_for_market(&tx,order.genesis,&view,MarketMode::Listing),paid);
            if paid {
                assert_eq!(tx.outputs[0].value,50_000_000);
                assert!(!funded_buy_in_view_for_market(&tx,order.genesis,&view,false));
                tx.outputs[0].value-=1;
                assert!(!funded_buy_in_view_for_market(&tx,order.genesis,&view,MarketMode::Listing));
                assert!(!funded_buy_in_view_for_market(&tx,order.genesis,&view,true));
            }
        }
    }

    // The common native signer needs only the payee's ordinary input. This
    // exercises the market codec, not activation of a particular network.
    #[test]
    fn wallet_sell_cancel_and_transfer_require_the_matching_native_fee_input() {
        use kaspa_consensus_core::palw_state_v2::moe3_order::MarketMode;
        let params = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        let h = Hash64::from_u64_word;
        let recipient = ValidatorKey::from_seed([31; 32]);
        let entry = |key: &ValidatorKey, amount| {
            let script = kaspa_txscript::pay_to_address_script(&key.funding_address(params.prefix()));
            UtxoEntry::new(amount, script, 80, false)
        };
        let owner = entry(&recipient, 100_000_000);
        let foreign = entry(&ValidatorKey::from_seed([32; 32]), owner.amount);
        let op = TransactionOutpoint::new(h(12), 0);
        for side in [
            Side::Limit { buy: false, period: 1, tick: 100, lots: 3, max_fee: 5_000_000, expires_ms: 720000, nonce: 3 },
            Side::Cancel { period: 1, target: h(44), nonce: 4 },
            Side::Transfer { recipient: h(45), atoms: 2, nonce: 5 },
        ] {
            let order = Order { genesis: params.genesis.hash, model: h(22), bond: None, deadline: 101, side };
            assert!(fund_order(&params, &recipient, order, Vec::new()).is_err());
            assert!(fund_order(&params, &recipient, order, vec![(op, entry(&recipient, 1))]).is_err());
            let (mut tx, fee) = fund_order(&params, &recipient, order, vec![(op, owner.clone())]).unwrap();
            assert!(fee > 0);
            let accepts = |tx: &Transaction, input: UtxoEntry| {
                let pop = PopulatedTransaction::new(tx, vec![input]);
                Order::accepted_for_market(&pop, order.genesis, true, MarketMode::Listing).is_some()
            };
            assert!(accepts(&tx, owner.clone()));
            assert!(!accepts(&tx, foreign.clone()));
            tx.inputs[0].signature_script.clear();
            assert!(!accepts(&tx, owner.clone()));
        }
    }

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

pub(crate) async fn service_income_contract(ctx: &Ctx) -> CliResult {
    let node = crate::wallet::connect(ctx).await?;
    // The node supplies the current DAA. Only local Params supply the rules
    // that the browser will pin for subsequent service-income observations.
    let contract = kaspa_rpc_core::service_income::IncomeContract::from_params(&node.params, node.virtual_daa)
        .and_then(|c| c.encode())
        .map_err(|e| CliError::generic(e.to_string()))?;
    println!("{contract}");
    Ok(())
}

pub(crate) async fn order_read_contract(ctx: &Ctx) -> CliResult {
    let node = crate::wallet::connect(ctx).await?;
    // The node supplies the current DAA. Network, rules, fee mode and identity
    // are derived exclusively from the CLI's locally configured parameters.
    let contract = misaka_palw_sdk::moe3_settlement::OrderContract::from_params(&node.params, node.virtual_daa)
        .and_then(|contract| contract.encode()).map_err(CliError::generic)?;
    println!("{contract}");
    Ok(())
}

pub(crate) async fn order_settlement(ctx: &Ctx, order: Hash64, previous: Option<(Hash64, Hash64)>, include_refund:bool) -> CliResult {
    let node = crate::wallet::connect(ctx).await?;
    // No signing or sending occurs here. An implicit tip can move during
    // the publication read even when the supplied comparison is unchanged.
    let mut tip = sink(&node).await?;
    let mut refreshed = false;
    loop {
        let session=node.client.read_session();
        let result=if include_refund {
            misaka_palw_sdk::moe3_settlement::read_order_payment_review(&node.client, &node.params, tip, order, previous).await
        } else {
            misaka_palw_sdk::moe3_settlement::read_order_settlement(&node.client,&node.params,tip,order,previous).await
        };
        if !node.client.same_read_session(&session) {return Err(CliError::generic("order endpoint changed during review"))}
        match result {
            Ok(doc) => { println!("{doc}"); return Ok(()); }
            Err(e) if !refreshed && e.diagnostic().is_some_and(|d|
                d.parent == Some(tip) && d.code == DiagnosticCode::Conflict && d.retry == RetryClass::Replan) => {
                refreshed = true;
                tip = sink(&node).await?;
            }
            Err(e) => return Err(rpc_failure(e)),
        }
    }
}

pub(crate) async fn market_capacity_contract(ctx: &Ctx) -> CliResult {
    let node = crate::wallet::connect(ctx).await?;
    let contract = misaka_palw_sdk::market_capacity::CapacityContract::from_params(&node.params, node.virtual_daa)
        .and_then(|c| c.encode()).map_err(|e| CliError::generic(e.to_string()))?;
    println!("{contract}");
    Ok(())
}

pub(crate) async fn market_capacity(ctx: &Ctx, claim: Option<Hash64>, round: Option<u64>) -> CliResult {
    let node = crate::wallet::connect(ctx).await?;
    let contract = misaka_palw_sdk::market_capacity::CapacityContract::from_params(&node.params, node.virtual_daa)
        .map_err(|e| CliError::generic(e.to_string()))?;
    let doc = node.client.read_market_capacity(&contract, claim, round).await.map_err(rpc_failure)?;
    println!("{doc}");
    Ok(())
}

pub(crate) async fn service_income(ctx: &Ctx, claim: Hash64, recipient: Hash64, successor: Option<Hash64>) -> CliResult {
    let node = crate::wallet::connect(ctx).await?;
    let (income, mut review) = review_service(&node, sink(&node).await?, claim, recipient, successor).await?;
    let mut doc = income.document().clone();
    // The signing route checks its own grant on restore. A standalone
    // observation has no authority to reuse another operation's grant.
    #[cfg(unix)]
    for (output, wallet, selectable) in [
        (Some(income.source()), "sourceWallet", "sourceSelectable"),
        (income.change(), "changeWallet", "changeSelectable"),
    ] {
        if let Some(out) = output && out.live
            && crate::paid_submission::grant_inventory::held(node.params.genesis.hash, out.point)?
        {
            review[wallet]["reserved"] = Value::Bool(true);
            review[selectable] = Value::Bool(false);
        }
    }
    let mut progress = income.progress().clone();
    kaspa_rpc_core::service_income::progress::wallet(&mut progress, &review);
    doc["serviceProgress"] = progress;
    doc["walletReview"] = review;
    println!("{doc}");
    Ok(())
}

pub(crate) async fn review_service(
    node: &NodeView, tip: Hash64, claim: Hash64, recipient: Hash64, successor: Option<Hash64>,
) -> Result<(misaka_palw_sdk::service_income::Income, Value), CliError> {
    use misaka_palw_sdk::service_income::{Query, WalletEntry, read_service_income};
    let session = node.client.read_session();
    let import = publication_epoch(node).await?;
    let q = Query { tip, claim, recipient, successor };
    let error = |e: std::io::Error| CliError::generic(e.to_string());
    let income = read_service_income(&node.client, &node.params, q).await.map_err(error)?;
    let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&recipient.as_bytes());
    let address = kaspa_txscript::extract_script_pub_key_address(&script, node.params.prefix())
        .map_err(|e| CliError::generic(e.to_string()))?;
    let outputs = crate::wallet::page_all(node, &address).await?;
    let pending = node.client.get_mempool_entries_by_addresses(vec![address.clone()], true, false).await.map_err(rpc_failure)?;
    if pending.iter().any(|group| group.address != address) {
        return Err(CliError::generic("service payment pool reply belongs to another address"));
    }
    let lookup = |point: TransactionOutpoint| {
        outputs.iter().find(|u| u.outpoint == point).map(|u| {
            let rpc_point = kaspa_rpc_core::RpcTransactionOutpoint::from(point);
            let pending_spend = pending.iter().flat_map(|g| g.sending.iter().chain(&g.receiving))
                .any(|e| e.transaction.inputs.iter().any(|i| i.previous_outpoint == rpc_point));
            WalletEntry {
                point, entry: &u.entry, mature: u.mature, bonded: u.bonded, reserved: u.reserved, pending_spend,
            }
        })
    };
    let mut review = income.check_wallet(lookup(income.source().point), income.change().and_then(|c| lookup(c.point)))
        .map_err(error)?;
    let server = node.client.get_server_info().await.map_err(rpc_failure)?;
    if server.network_id != node.params.net || !server.is_synced || !server.has_utxo_index || server.virtual_daa_score != node.virtual_daa {
        return Err(CliError::generic("service income needs a stable synchronized wallet view"));
    }
    income.recheck(&node.client, &node.params).await.map_err(error)?;
    if publication_epoch(node).await? != import || !node.client.same_read_session(&session)
        || import.is_some_and(|n| income.document()["importEpoch"] != n.to_string())
    {
        return Err(CliError::generic("service income connection or import changed; repeat the selected review"));
    }
    review["virtualDaa"] = Value::String(node.virtual_daa.to_string());
    Ok((income, review))
}

pub(crate) async fn position_receipt(
    ctx: &Ctx, operation: Option<Hash64>, after: Option<Hash64>, remember: bool, forget: bool,
) -> CliResult {
    #[cfg(unix)]
    {
        match operation {
            Some(id) if forget => journal::forget(ctx, id),
            Some(id) => journal::receipt(ctx, id, remember).await,
            None => journal::list(ctx, after),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (ctx, operation, after, remember, forget);
        Err(CliError::generic("POSITION receipt requires protected native signing storage"))
    }
}


pub(crate) async fn position_resume(ctx: &Ctx, operation: Hash64, yes: bool) -> CliResult {
    if !yes {
        return Err(CliError::generic("explicit --yes required for the first dispatch of this exact POSITION packet"));
    }
    #[cfg(unix)]
    {
        let node = crate::wallet::connect(ctx).await?;
        let result = journal::resume(&node, operation).await;
        let _ = node.client.disconnect().await;
        result
    }
    #[cfg(not(unix))]
    {
        let _ = (ctx, operation);
        Err(CliError::generic("POSITION dispatch requires protected native signing storage"))
    }
}

/// Carry the prefix through CLI parsing until the selected network is known.
/// Legacy SDK callers may also supply the existing exact 64-byte payload.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WalletOwner {
    prefix: Option<kaspa_addresses::Prefix>,
    payload: Hash64,
}

impl std::str::FromStr for WalletOwner {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.len() == 128 && value.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(Self { prefix: None, payload: value.parse().map_err(|_| "invalid native payload")? });
        }
        let a = kaspa_addresses::Address::try_from(value).map_err(|_| "expected a native UTXO address")?;
        if a.version != kaspa_addresses::Version::PubKeyHashMlDsa87 {
            return Err("expected an ML-DSA-87 payout address");
        }
        let bytes = a.payload.as_slice().try_into().map_err(|_| "invalid native address length")?;
        Ok(Self { prefix: Some(a.prefix), payload: Hash64::from_bytes(bytes) })
    }
}

impl WalletOwner {
    pub(crate) fn resolve(self, network: &str) -> Result<Hash64, CliError> {
        let net: kaspa_consensus_core::network::NetworkId = network.parse().map_err(|_| CliError::generic("invalid market network"))?;
        if self.prefix.is_some_and(|p| p != kaspa_addresses::Prefix::from(net)) {
            return Err(CliError::generic("native wallet address belongs to another network"));
        }
        Ok(self.payload)
    }
}

#[test]
fn native_market_owner_preserves_the_utxo_payload_and_rejects_other_networks() {
    use kaspa_addresses::{Address, Prefix, Version};
    let payload = Hash64::from_u64_word(23);
    let address = Address::new(Prefix::Testnet, Version::PubKeyHashMlDsa87, &payload.as_bytes()).to_string();
    let owner: WalletOwner = address.parse().unwrap();
    assert_eq!(owner.resolve("testnet-13").unwrap(), payload);
    assert!(owner.resolve("mainnet").is_err());
    assert!(format!("0x{}", "11".repeat(20)).parse::<WalletOwner>().is_err());
    assert!("11".repeat(20).parse::<WalletOwner>().is_err());
    assert!(Address::new(Prefix::Testnet, Version::PubKey, &[2; 32]).to_string().parse::<WalletOwner>().is_err());
}
