//! Selected award and current POSITION ownership are different observations.
//! The retained contract picks the recipient. Only the released wallet row backs new
//! sell limits. This read never creates an order, transfer or redemption.
mod metadata;

use super::{market_amounts, read_position};
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    hashing::header::hash,
    header::Header,
    market_external_v1::PositionStatus,
    palw_state_v2::{
        PalwBondKeyV2, PalwChainStateV2,
        moe3_award::{AwardReceipt, DeferredCustodyPhase},
        moe3_order::{PositionView, batch::{mdc::Trial, reserved_wallet_atoms}},
    },
};
use kaspa_rpc_core::{GetMoe3PositionRequest, GetMoe3PositionResponse, api::rpc::RpcApi};
use kaspa_wrpc_client::KaspaRpcClient;
use kaspa_rpc_core::market_position::PositionPublication;
use serde_json::{Value, json};

fn reason(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn allocation(r: &AwardReceipt, issued: u64, unissued: u64) -> Result<Value, String> {
    r.check_conservation()?;
    if issued == 0 || issued.checked_add(unissued) != Some(r.coinbase) {
        return Err("actual issuance and unissued amount differ from the award".into());
    }
    Ok(json!({
        "model":r.model,"work":r.work,"reservation":r.reservation,"awardBlock":r.block,"sourceBlock":r.source,
        "minerBond":{"transactionId":r.miner.0.transaction_id,"index":r.miner.0.index},
        "nominalSompi":r.coinbase.to_string(),"actualIssuedSompi":issued.to_string(),"unissuedSompi":unissued.to_string(),
        "purchaseBudgetSompi":r.purchase.to_string(),"lpBudgetSompi":r.lp_cash.to_string(),
        "panelBudgetSompi":r.panel.to_string(),"bftBudgetSompi":r.bft.to_string(),
        "unusedMarketSompi":r.unallocated_cash.to_string(),
        "grossAtoms":r.gross_atoms.to_string(),"lpAtoms":r.lp_atoms.to_string(),"minerAtoms":r.miner_atoms.to_string()
    }))
}

/// Verify a single award against its retained contract. Actual issuance is the
/// MDC debit when that contract was active, not the whole funding output, which
/// may include fees, and not the ledger's cumulative issuance.
pub fn award_allocation(state: &PalwChainStateV2, claim: Hash64, model: Hash64, bond: PalwBondKeyV2) -> Result<Value, String> {
    checked_allocation(state, claim, model, Some(bond)).map(|(doc, _)| doc)
}

/// The receipt's miner is provenance even when multiple bonds share a payout.
/// Only a legacy award implies a request for the separate bond account.
fn describe_position(
    doc: &mut Value,
    receipt: &AwardReceipt,
    recipient: Option<Hash64>,
    phase: Option<DeferredCustodyPhase>,
    requested: Option<PalwBondKeyV2>,
) -> Option<PalwBondKeyV2> {
    doc["positionDestination"] = json!(if recipient.is_some() { "wallet" } else { "bond" });
    doc["positionRecipient"] = json!(recipient);
    doc["custodyPhase"] = json!(phase.map(DeferredCustodyPhase::as_str));
    doc["marketFilled"] = json!(receipt.gross_atoms != 0);
    requested.or_else(|| recipient.is_none().then_some(receipt.miner))
}

// The Minimal contract has no deferred custody row. Its checked issuance
// is the maturity event. Use the same display phases as deferred awards,
// without fabricating a lock, a debit or a balance for a pending purchase.
fn direct_issuance_phase(r: &AwardReceipt) -> Result<DeferredCustodyPhase, String> {
    match (r.market_terminal, r.gross_atoms) {
        (None, 0) => Ok(DeferredCustodyPhase::Matured),
        (Some(_), 0) => Ok(DeferredCustodyPhase::MarketExpiredV2),
        (Some(_), _) => Ok(DeferredCustodyPhase::MarketFilled),
        (None, _) => Err("direct POSITION purchase lacks its terminal block".into()),
    }
}

fn checked_allocation(
    state: &PalwChainStateV2,
    claim: Hash64,
    model: Hash64,
    bond: Option<PalwBondKeyV2>,
) -> Result<(Value, Option<PalwBondKeyV2>), String> {
    let r = state.moe3_award_receipt(claim).ok_or("no committed award for this Claim")?;
    if r.model != model || bond.is_some_and(|b| r.miner != b) {
        return Err("award is for a different model or miner bond".into());
    }
    let original = state.minimal_review_reward_quote(claim, r.coinbase).map_err(reason)?;
    let retained = state.moe3_minimal_review_award(claim).map_err(reason)?;
    if original != retained.as_ref().map(|receipt| receipt.quote) {
        return Err("retained issuance differs from the original Job and service fee settlement".into());
    }
    let (issued, unissued, refund) = if retained.is_some() {
        let actual = state.checked_minimal_award_issuance(claim)?;
        let q = actual.quote;
        q.validate().map_err(reason)?;
        if q.claim != claim
            || q.nominal_sompi != r.coinbase
            || actual.block != r.block
            || actual.work != r.work
            || actual.source != r.source
            || actual.reservation != r.reservation
        {
            return Err("Minimal issuance changed its award".into());
        }
        (q.issued_sompi, q.unissued_sompi, Some(q.reimbursement_sompi))
    } else {
        (r.coinbase, 0, None)
    };
    let mut doc = allocation(&r, issued, unissued)?;
    doc["claim"] = json!(claim);
    doc["payerReimbursementSompi"] = json!(refund.map(|x| x.to_string()));
    let recipient = state.moe3_award_position_destination(claim).map_err(reason)?;
    // Use the same opening for the phase and terminal. Worker forfeiture
    // leaves the legacy AwardReceipt.market_terminal unchanged.
    let (phase, terminal) = match state.moe3_deferred_custody_view(claim).map_err(reason)? {
        Some(c) => (Some(c.phase), c.market_terminal.map(|point| point.block)),
        None if recipient.is_some() && retained.is_some() => (Some(direct_issuance_phase(&r)?), r.market_terminal),
        None => (None, r.market_terminal),
    };
    doc["marketTerminalBlock"] = json!(terminal);
    let account = describe_position(&mut doc, &r, recipient, phase, bond);
    Ok((doc, account))
}

fn committed_terms(expected: Option<Trial>, observed: Option<Trial>) -> Result<(), String> {
    if expected != observed {
        return Err("committed monetary ledger and activated market profile differ".into());
    }
    Ok(())
}

fn monetary(state: &PalwChainStateV2, expected: Option<Trial>) -> Result<Value, String> {
    let pair = state.mdc_trial_with_terms().map_err(reason)?;
    committed_terms(expected, pair.map(|(trial, _)| trial))?;
    let Some((trial, v)) = pair else { return Ok(Value::Null) };
    let cap = trial.base_7_days.checked_mul(5).ok_or("invalid MDC window limit")?;
    let (reserved, issued) = v.balances();
    let (held, paid) = v.windows();
    let (generated, consumed, expired, remainder) = v.credit();
    Ok(json!({
        "reservedSompi":reserved.to_string(),"issuedSompi":issued.to_string(),
        "reserved7dSompi":held.to_string(),"issued7dSompi":paid.to_string(),
        "base7dSompi":trial.base_7_days.to_string(),"windowLimitSompi":cap.to_string(),
        "supplyLimitSompi":trial.supply_limit.to_string(),
        "baseSompi":v.base().to_string(),"extraSompi":v.extra().to_string(),"availableSompi":v.available().to_string(),
        "burnCreditGenerated":generated.to_string(),"burnCreditConsumed":consumed.to_string(),
        "burnCreditExpired":expired.to_string(),"burnCreditRemainder":remainder
    }))
}

fn check_account(live: &GetMoe3PositionResponse, committed: &PositionView, profile: Option<Hash64>) -> Result<(), String> {
    if live.settlement.as_ref().map(|s| s.profile) != profile
        || live.next_nonce != committed.next_nonce.to_string()
        || live.balance_atoms != committed.balance.to_string()
        || live.allowance_atoms != committed.allowance.to_string()
        || market_amounts(live)? != committed.market
    {
        return Err("POSITION contract changed or latest holdings await the next header commitment".into());
    }
    Ok(())
}

// A safe prefix may contain the Wallet but predate a legacy Bond. The
// balances and settlement phases can differ. A safety stop is never an
// ordinary pending response, even when both omit the safe prefix.
fn same_publication(wallet: &GetMoe3PositionResponse, bond: &GetMoe3PositionResponse) -> bool {
    let cut = |r: &GetMoe3PositionResponse| {
        r.settlement.as_ref().map(|s| (s.profile, s.safe, s.status == PositionStatus::SafetyStop))
    };
    wallet.root == bond.root && wallet.next_nonce == bond.next_nonce && cut(wallet) == cut(bond)
}

fn book_capacity(wallet: u128, lot_atoms: u128, max_lots: u64, next_nonce: u64, status: Option<PositionStatus>) -> Result<Value, String> {
    if lot_atoms == 0 || max_lots == 0 {
        return Err("invalid auction lot profile".into());
    }
    // The CLI withholds new orders in both cases. Keep the actual holdings
    // and reservations visible without advertising new sell capacity.
    if status == Some(PositionStatus::SafetyStop) || next_nonce == u64::MAX {
        return Ok(Value::Null);
    }
    let lots = (wallet / lot_atoms).min(u128::from(max_lots));
    Ok(json!({"lotAtoms":lot_atoms.to_string(),"maxLotsPerOrder":max_lots.to_string(),
        "walletBackedLotsPerNewSell":lots.to_string(),"walletBackedAtomsPerNewSell":(lots*lot_atoms).to_string(),
        "subLotAtoms":(wallet%lot_atoms).to_string()}))
}

async fn account(
    client: &KaspaRpcClient,
    parent: Hash64,
    model: Hash64,
    owner: Hash64,
    bond: Option<PalwBondKeyV2>,
) -> Result<GetMoe3PositionResponse, String> {
    read_position(
        client,
        GetMoe3PositionRequest {
            parent: parent.to_string(),
            model: model.to_string(),
            owner: owner.to_string(),
            spender: owner.to_string(),
            bond_txid: bond.map(|b| b.0.transaction_id.to_string()).unwrap_or_default(),
            bond_index: bond.map(|b| b.0.index).unwrap_or_default(),
        },
    )
    .await
    .map_err(reason)
}

/// The header at `tip` commits only its parent's state. Report those
/// coordinates separately. Require the wallet and optional miner projections
/// to be unchanged at the live tip before exposing current order capacity.
pub async fn read_holdings(
    client: &KaspaRpcClient,
    params: &Params,
    tip: Hash64,
    model: Hash64,
    owner: Hash64,
    bond: Option<PalwBondKeyV2>,
    claim: Option<Hash64>,
) -> Result<Value, String> {
    let session = client.begin_observation(&format!("wallet/position/{model}/{owner}")).ok_or("POSITION observation limit reached")?;
    let server = client.get_server_info().await.map_err(reason)?;
    if !server.is_synced || server.network_id != params.net {
        return Err("POSITION requires a synchronized node on the configured network".into());
    }
    let publication = PositionPublication::read(client, params.net, params.genesis.hash, tip).await.map_err(reason)?;
    if !publication.matches_params(params) {
        return Err("POSITION node parameters differ from the configured contract".into());
    }
    let view = crate::state_carriage_rpc::fetch_state_carriage_v1(client, params, tip).await?;
    let state = &view.state;
    let block = client.get_block(tip, false).await.map_err(reason)?;
    let header = Header::try_from(&block.header).map_err(reason)?;
    if hash(&header) != tip || header.daa_score < view.parent_daa || state.state_root() != view.state_root {
        return Err("different selected POSITION snapshot".into());
    }
    let display = metadata::read(client, state, params, model, tip, header.daa_score).await;
    let profile = params.palw_tx_profile_at(header.daa_score).map(|p| p.id());
    let (award, bond) = if let Some(c) = claim {
        checked_allocation(state, c, model, bond)?
    } else {
        (Value::Null, bond)
    };
    let released = state.moe3_position_view(model, owner, owner, None).map_err(reason)?;
    let live = account(client, tip, model, owner, None).await?;
    check_account(&live, &released, profile)?;
    let reserved = reserved_wallet_atoms(state, model, owner).map_err(reason)?;
    // A sell and its replacement can leave released atoms and total supply
    // unchanged. Attribute the open balance to its own selected state root.
    let selected_reserved = publication.wallet_open_sells(client, owner, &live).await.map_err(reason)?;
    let (board, opening) = publication.owner_book_with_opening(client, owner, &live, selected_reserved, Some(params))
        .await.map_err(reason)?;
    let held = if let Some(b) = bond {
        let held = state.moe3_position_view(model, owner, owner, Some(b)).map_err(reason)?;
        let current = account(client, tip, model, owner, Some(b)).await?;
        check_account(&current, &held, profile)?;
        if !same_publication(&live, &current) {
            return Err("wallet and bond POSITION roots, settlement or nonce disagree".into());
        }
        Some((b, held, current.settlement))
    } else {
        None
    };
    let bond_atoms = held.as_ref().map_or(0, |(_, view, _)| view.balance);
    let total = released
        .balance
        .checked_add(reserved)
        .and_then(|n| n.checked_add(bond_atoms))
        .filter(|&n| n <= released.market.holders)
        .ok_or("POSITION accounts exceed issued holdings")?;
    if let Some(current) = selected_reserved
        && released.balance.checked_add(current).and_then(|v| v.checked_add(bond_atoms)).is_none_or(|n| n > released.market.holders)
    {
        return Err("selected wallet and bond exceed issued holdings".into());
    }
    let committed_book = params.palw_market_book_at(view.parent_daa);
    let mdc = monetary(state, committed_book.and_then(|book| book.mdc))?;
    let listing = if committed_book.is_some_and(|book| book.listing.is_some()) {
        if let Some((period, elapsed, limits, cancels)) = state.market_phase(model).map_err(reason)? {
            // A round number can repeat after a replacement of the opening.
            // Keep only the committed identity and clock, never the parent's
            // indication as a substitute for the selected one.
            let source = state.listing_status(model).map_err(reason)?;
            let opened = source["openedMs"].as_u64().ok_or("missing committed listing clock")?;
            if source["model"] != json!(model) || source["signedPeriod"] != period.to_string()
                || source["elapsedMs"] != elapsed || !source["listingBlock"].is_string()
            {
                return Err("committed listing identity differs from its market clock".into());
            }
            Some(json!({
                "listingBlock":source["listingBlock"],"openedMs":opened.to_string(),
                "period":period.to_string(),"elapsedMs":elapsed.to_string(),
                "clockAllowsLimits":limits,"clockAllowsCancel":cancels
            }))
        } else { None }
    } else {
        None
    };
    let admitted = state.model_mining_authorized_at_cut(model, view.parent_daa, params.palw_current_protocol_cut());
    // Equal sink hashes alone do not rule out republication at a newer
    // protected prefix. Re-read both accounts after the committed-state work.
    let again = account(client, tip, model, owner, None).await?;
    check_account(&again, &released, profile)?;
    if again.root != live.root || again.settlement != live.settlement {
        return Err("wallet POSITION publication changed during review".into());
    }
    if let Some((b, committed, settlement)) = &held {
        let again = account(client, tip, model, owner, Some(*b)).await?;
        check_account(&again, committed, profile)?;
        if !same_publication(&live, &again) || &again.settlement != settlement {
            return Err("bond POSITION publication changed during review".into());
        }
    }
    // The optional display is not part of the account. Never carry a cached
    // icon forward after a missing, expired or different publication.
    let display = match display {
        Some(row) if metadata::read(client, state, params, model, tip, header.daa_score).await.as_ref() == Some(&row) => Some(row),
        _ => None,
    };
    let current = client.get_palw_acceptance_reads(Default::default()).await.map_err(reason)?;
    let after = PositionPublication::read(client, params.net, params.genesis.hash, tip).await.map_err(reason)?;
    publication.check_again(&after, header.daa_score, current.virtual_daa).map_err(reason)?;
    let server = client.get_server_info().await.map_err(reason)?;
    if !server.is_synced || server.network_id != params.net || server.virtual_daa_score != current.virtual_daa
        || client.get_sink().await.map_err(reason)?.sink != tip {
        return Err("POSITION synchronization changed during review".into());
    }
    if !client.same_read_session(&session) || !current.available || current.sink != tip.to_string() || current.virtual_daa < header.daa_score {
        return Err("POSITION tip changed during account review".into());
    }
    let book = params.palw_market_book_at(current.virtual_daa);
    if book != params.palw_batch_auction.filter(|p| current.virtual_daa >= p.activation_daa) {
        return Err("configured market book is not adopted".into());
    }
    let capacity = book
        .map(|p| book_capacity(released.balance, p.lot_atoms, p.max_lots, released.next_nonce, live.settlement.as_ref().map(|s| s.status)))
        .transpose()?;
    Ok(json!({
        "version":1,"readOnly":true,"orderAuthorized":false,"model":model,"owner":owner,"decimals":8,
        "network":params.net.to_string(),"genesis":params.genesis.hash,"committedBlock":view.parent,"committedDaa":view.parent_daa.to_string(),
        "committedRoot":view.state_root,"selectedBlock":tip,"selectedDaa":header.daa_score.to_string(),
        "selectedRoot":live.root,"virtualDaa":current.virtual_daa.to_string(),
        "importEpoch":publication.import_epoch().map(|n|n.to_string()),
        "virtualGeneration":publication.virtual_generation().map(|n|n.to_string()),
        "committedMdc24":mdc,"award":award,"nextNonce":live.next_nonce,
        "modelMetadata":display,"committedModelMiningAuthorized":admitted,"committedListing":listing,
        "walletReleasedAtoms":live.balance_atoms,"walletSettlement":live.settlement,
        "selectedBook":board,"selectedListingOrigin":opening,"openSellAtoms":selected_reserved.map(|n|n.to_string()),
        "committedOpenSellAtoms":reserved.to_string(),"committedTotalForShownAccountsAtoms":total.to_string(),
        "bond":held.map(|(b,view,s)|json!({"transactionId":b.0.transaction_id,"index":b.0.index,
            "releasedAtoms":view.balance.to_string(),"settlement":s})),
        "newSellWalletCapacity":capacity,"marketIssuedAtoms":live.issued_atoms,
        "marketHolderAtoms":live.holder_atoms,"marketInventoryAtoms":live.inventory_atoms,
        "marketRetiredAtoms":live.retired_atoms
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        market_external_v1::PositionSettlement,
        palw_model_market_v1::moe3::MarketAmounts,
        tx::TransactionOutpoint,
    };
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn award() -> AwardReceipt {
        AwardReceipt {
            source: h(1),
            block: h(2),
            work: h(3),
            model: h(4),
            reservation: h(5),
            miner: PalwBondKeyV2(TransactionOutpoint::new(h(6), 0)),
            coinbase: 100,
            purchase: 70,
            lp_cash: 20,
            panel: 5,
            bft: 5,
            bft_authority: h(7),
            bft_paid: true,
            deadline: 8,
            market_terminal: Some(h(8)),
            unallocated_cash: 0,
            gross_atoms: 70,
            lp_atoms: 20,
            miner_atoms: 50,
        }
    }

    #[test]
    fn direct_position_shows_the_original_recipient_without_selecting_a_legacy_balance() {
        let mut r = award();
        let recipient = h(71);
        for index in [0, 1] {
            r.miner = PalwBondKeyV2(TransactionOutpoint::new(h(6), index));
            let mut doc = allocation(&r, 97, 3).unwrap();
            let phase = Some(DeferredCustodyPhase::MarketFilled);
            assert_eq!(describe_position(&mut doc, &r, Some(recipient), phase, None), None);
            assert_eq!(doc["positionDestination"], "wallet");
            assert_eq!(doc["positionRecipient"], json!(recipient));
            assert_eq!(doc["minerBond"]["index"], index);
            assert_eq!(doc["custodyPhase"], "market-filled");
            assert_eq!(doc["minerAtoms"], "50");
            assert_eq!(describe_position(&mut doc, &r, Some(recipient), phase, Some(r.miner)), Some(r.miner));
            assert_eq!(describe_position(&mut doc, &r, None, None, None), Some(r.miner));
            assert_eq!(doc["positionDestination"], "bond");
            assert!(doc["positionRecipient"].is_null());
            assert!(doc["custodyPhase"].is_null());
        }
    }

    #[test]
    fn direct_issuance_reports_maturity_before_purchase_and_expiry_without_credit() {
        let mut r = award();
        let observe = |r: &AwardReceipt| {
            let mut doc = allocation(r, 97, 3).unwrap();
            describe_position(&mut doc, r, Some(h(70)), Some(direct_issuance_phase(r).unwrap()), None);
            doc
        };
        let filled = observe(&r);
        assert_eq!(filled["custodyPhase"], "market-filled");
        assert_eq!(filled["marketFilled"], true);
        r.market_terminal = None;
        assert!(direct_issuance_phase(&r).is_err());
        r.gross_atoms = 0;
        r.lp_atoms = 0;
        r.miner_atoms = 0;
        let waiting = observe(&r);
        assert_eq!(waiting["custodyPhase"], "matured");
        assert_eq!(waiting["marketFilled"], false);
        r.market_terminal = Some(h(9));
        r.unallocated_cash = 90;
        let expired = observe(&r);
        assert_eq!(expired["custodyPhase"], "market-expired-v2");
        assert_eq!(expired["marketFilled"], false);
        assert_eq!(waiting["positionRecipient"], expired["positionRecipient"]);
        assert_eq!(expired["minerAtoms"], "0");
    }

    #[test]
    fn a_destination_alone_does_not_mean_a_purchase() {
        let mut r = award();
        r.gross_atoms = 0;
        r.lp_atoms = 0;
        r.miner_atoms = 0;
        for phase in [
            DeferredCustodyPhase::Locked,
            DeferredCustodyPhase::Matured,
            DeferredCustodyPhase::MarketExpiredV2,
            DeferredCustodyPhase::WorkerForfeited,
        ] {
            let expired = phase == DeferredCustodyPhase::MarketExpiredV2;
            r.market_terminal = expired.then_some(h(8));
            r.unallocated_cash = if expired { 90 } else { 0 };
            let mut doc = allocation(&r, 97, 3).unwrap();
            assert_eq!(describe_position(&mut doc, &r, Some(h(70)), Some(phase), None), None);
            assert_eq!(doc["custodyPhase"], phase.as_str());
            assert_eq!(doc["marketFilled"], false);
            assert_eq!(doc["minerAtoms"], "0");
        }
    }

    #[test]
    fn nominal_split_never_counts_unissued_money_or_an_expired_purchase() {
        let mut r = award();
        let v = allocation(&r, 97, 3).unwrap();
        assert_eq!(v["nominalSompi"], "100");
        assert_eq!(v["actualIssuedSompi"], "97");
        assert_eq!(v["minerAtoms"], "50");
        assert!(allocation(&r, 100, 3).is_err());
        assert!(allocation(&r, 100, 0).is_ok());
        r.lp_atoms = 21;
        r.miner_atoms = 49;
        assert!(allocation(&r, 97, 3).is_err());
        r.lp_atoms = 0;
        r.miner_atoms = 0;
        r.gross_atoms = 0;
        r.unallocated_cash = 90;
        assert_eq!(allocation(&r, 97, 3).unwrap()["minerAtoms"], "0");
    }

    #[test]
    fn order_capacity_rounds_down_only_the_released_wallet_and_caps_a_single_sell() {
        let row = book_capacity(29, 10, 8, 0, None).unwrap();
        assert_eq!(row["walletBackedLotsPerNewSell"], "2");
        assert_eq!(row["walletBackedAtomsPerNewSell"], "20");
        assert_eq!(row["subLotAtoms"], "9");
        assert_eq!(book_capacity(u128::MAX, 10, 3, 0, None).unwrap()["walletBackedAtomsPerNewSell"], "30");
        assert_eq!(book_capacity(9, 10, 8, 0, None).unwrap()["walletBackedAtomsPerNewSell"], "0");
        assert!(book_capacity(20, 0, 8, 0, None).is_err());
    }

    #[test]
    fn safety_stop_and_exhausted_nonce_withhold_new_sell_capacity_without_zeroing_holdings() {
        let capacity = |nonce, status| book_capacity(29, 10, 8, nonce, status).unwrap();
        assert!(capacity(7, Some(PositionStatus::SafetyStop)).is_null());
        for status in [None, Some(PositionStatus::Pending), Some(PositionStatus::Provisional), Some(PositionStatus::Settled)] {
            assert!(capacity(u64::MAX, status).is_null());
            assert_eq!(capacity(u64::MAX - 1, status)["walletBackedAtomsPerNewSell"], "20");
        }
        assert!(book_capacity(29, 0, 8, u64::MAX, Some(PositionStatus::SafetyStop)).is_err());
    }

    #[test]
    fn selected_weekly_budget_and_maturity_must_match_the_committed_market() {
        let t = Trial::MAINNET_V4;
        committed_terms(None, None).unwrap();
        committed_terms(Some(t), Some(t)).unwrap();
        for stale in [
            None,
            Some(Trial { maturity_daa: t.maturity_daa + 1, ..t }),
            Some(Trial { base_7_days: t.base_7_days - 1, ..t }),
            Some(Trial { supply_limit: t.supply_limit - 1, ..t }),
            Some(Trial { max_events: 1, ..t }),
        ] {
            assert!(committed_terms(Some(t), stale).is_err());
            assert!(committed_terms(stale, Some(t)).is_err());
        }
    }

    #[test]
    fn wallet_and_legacy_bond_must_agree_on_a_publication_stop_even_without_a_safe_prefix() {
        let wallet = GetMoe3PositionResponse {
            root: h(1).to_string(),
            next_nonce: "7".into(),
            settlement: Some(PositionSettlement {
                profile: h(2), safe: None, settled: None, settled_atoms: None,
                external_atoms: "0".into(), status: PositionStatus::Pending,
            }),
            ..Default::default()
        };
        let mut bond = wallet.clone();
        bond.balance_atoms = "4".into();
        assert!(same_publication(&wallet, &bond));
        bond.settlement.as_mut().unwrap().status = PositionStatus::SafetyStop;
        assert!(!same_publication(&wallet, &bond));
        assert!(!same_publication(&bond, &wallet));
        assert!(same_publication(&bond, &bond));
    }

    #[test]
    fn latest_account_must_match_the_committed_owner_and_selected_settlement_contract() {
        let committed = PositionView {
            root: h(1),
            balance: 3,
            allowance: 0,
            next_nonce: 7,
            settlement: None,
            market: MarketAmounts { inventory: 1, holders: 4, retired: 0, issued: 5, virtual_cash: 1, real_cash: 9, seed_floor: 1 },
        };
        let mut live = GetMoe3PositionResponse {
            quantity_profile: "MOE3".into(),
            decimals: 8,
            balance_atoms: "3".into(),
            allowance_atoms: "0".into(),
            next_nonce: "7".into(),
            inventory_atoms: "1".into(),
            holder_atoms: "4".into(),
            retired_atoms: "0".into(),
            issued_atoms: "5".into(),
            virtual_sompi: "1".into(),
            real_sompi: "9".into(),
            seed_floor_sompi: "1".into(),
            ..Default::default()
        };
        assert!(check_account(&live, &committed, None).is_ok());
        assert!(check_account(&live, &committed, Some(h(2))).is_err());
        live.settlement = Some(PositionSettlement {
            profile: h(2),
            safe: None,
            settled: None,
            settled_atoms: None,
            external_atoms: "0".into(),
            status: PositionStatus::Pending,
        });
        assert!(check_account(&live, &committed, Some(h(2))).is_ok());
        assert!(check_account(&live, &committed, Some(h(3))).is_err());
        live.allowance_atoms = "1".into();
        assert!(check_account(&live, &committed, Some(h(2))).is_err());
        live.allowance_atoms = "0".into();
        live.balance_atoms = "4".into();
        assert!(check_account(&live, &committed, Some(h(2))).is_err());
        live.balance_atoms = "3".into();
        live.real_sompi = "8".into();
        assert!(check_account(&live, &committed, Some(h(2))).is_err());
        live.real_sompi = "9".into();
        live.next_nonce = "8".into();
        assert!(check_account(&live, &committed, Some(h(2))).is_err());
    }
}
