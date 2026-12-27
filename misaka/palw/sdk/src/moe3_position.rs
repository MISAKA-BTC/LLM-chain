//! Signed transaction payload preparation for the native eight-decimal POSITION ledger.
use kaspa_consensus_core::{Hash64, palw_state_v2::{PalwBondKeyV2, moe3_order::{Order, Side}}};
use serde::Deserialize;

#[cfg(feature = "native-rpc")]
pub mod holdings;

pub use kaspa_consensus_core::palw_market_observation_v1::atoms;

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
pub enum PositionAction {
    Transfer { recipient: Hash64, atoms: String },
    Approve { spender: Hash64, atoms: String },
    TransferFrom { owner: Hash64, recipient: Hash64, atoms: String },
}

pub fn position_order(
    genesis: Hash64, model: Hash64, bond: Option<PalwBondKeyV2>, deadline: u64, nonce: u64, action: PositionAction,
) -> Result<Order, &'static str> {
    let side = match action {
        PositionAction::Transfer { recipient, atoms: value } => Side::Transfer { recipient, atoms: atoms(&value)?, nonce },
        PositionAction::Approve { spender, atoms: value } => Side::Approve { spender, atoms: atoms(&value)?, nonce },
        PositionAction::TransferFrom { owner, recipient, atoms: value } =>
            Side::TransferFrom { owner, recipient, atoms: atoms(&value)?, nonce },
    };
    Ok(Order { genesis, model, bond, deadline, side })
}

/// Decode the same atom quantities and reserve constraints used by the native quote.
#[cfg(feature = "native-rpc")]
pub fn market_amounts(response: &kaspa_rpc_core::GetMoe3PositionResponse)
    -> Result<kaspa_consensus_core::palw_model_market_v1::moe3::MarketAmounts, &'static str>
{
    use kaspa_consensus_core::palw_model_market_v1::moe3::MarketAmounts;
    if response.quantity_profile != "MOE3" || response.decimals != 8 {
        return Err("unexpected MOE3 quantity profile or decimals");
    }
    let market = MarketAmounts {
        inventory: atoms(&response.inventory_atoms)?,
        holders: atoms(&response.holder_atoms)?,
        retired: atoms(&response.retired_atoms)?,
        issued: atoms(&response.issued_atoms)?,
        real_cash: atoms(&response.real_sompi)?,
        virtual_cash: atoms(&response.virtual_sompi)?,
        seed_floor: atoms(&response.seed_floor_sompi)?,
    };
    market.effective_reserve().map_err(|_| "inconsistent MOE3 POSITION supply or market reserve")?;
    Ok(market)
}

/// Read one selected parent across any RpcApi transport. Keep the node's typed
/// refusal intact, and reject malformed units before passing a quote to a wallet.
#[cfg(feature = "native-rpc")]
pub async fn read_position(
    client: &impl kaspa_rpc_core::api::rpc::RpcApi,
    request: kaspa_rpc_core::GetMoe3PositionRequest,
) -> Result<kaspa_rpc_core::GetMoe3PositionResponse, kaspa_rpc_core::error::RpcError> {
    let parent = request.parent.parse::<Hash64>().ok();
    let model = request.model.parse::<Hash64>().ok();
    let response = client.get_moe3_position_call(None, request).await?;
    checked_position_response(parent, model, response)
}

#[cfg(feature = "native-rpc")]
fn checked_position_response(
    parent: Option<Hash64>, model: Option<Hash64>, response: kaspa_rpc_core::GetMoe3PositionResponse,
) -> Result<kaspa_rpc_core::GetMoe3PositionResponse, kaspa_rpc_core::error::RpcError> {
    use kaspa_rpc_core::error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError};
    let root = response.root.parse::<Hash64>().ok();
    let invalid = |reason: &str| {
        let mut diagnostic = RpcDiagnostic::new(DiagnosticCode::Corrupt, RetryClass::AfterRecovery, reason.into());
        diagnostic.parent = parent;
        diagnostic.root = root;
        RpcError::Diagnostic(Box::new(diagnostic))
    };
    let (Some(selected), Some(state_root)) = (parent, root) else {
        return Err(invalid("MOE3 response has an invalid root or parent"));
    };
    if selected == Hash64::default() || state_root == Hash64::default() || response.parent.parse::<Hash64>().ok() != parent
        || model.is_none() || response.model.parse::<Hash64>().ok() != model {
        return Err(invalid("MOE3 response has an invalid root or differs from the requested parent or model"));
    }
    let quantity = |field: &str| atoms(field).map_err(invalid);
    let balance = quantity(&response.balance_atoms)?;
    quantity(&response.allowance_atoms)?;
    if let Some(report) = &response.settlement {
        use kaspa_consensus_core::market_external_v1::PrefixView;
        report.validate_position_v1(PrefixView { block: selected, root: state_root }, balance).map_err(invalid)?;
    }
    let market = market_amounts(&response).map_err(invalid)?;
    if balance > market.holders {
        return Err(invalid("POSITION balance exceeds aggregate holdings"));
    }
    u64::try_from(atoms(&response.next_nonce).map_err(invalid)?)
        .map_err(|_| invalid("MOE3 signer nonce exceeds u64"))?;
    Ok(response)
}

#[cfg(all(test, feature = "native-rpc"))]
mod market_tests {
    use super::*;
    use kaspa_rpc_core::GetMoe3PositionResponse;

    #[test]
    fn selected_position_preserves_legacy_and_refuses_unbacked_withdrawal() {
        use kaspa_consensus_core::market_external_v1::{PositionSettlement, PositionStatus, PrefixView};
        use kaspa_rpc_core::error::{DiagnosticCode, RpcError};
        let h = Hash64::from_u64_word;
        let check = |r| checked_position_response(Some(h(1)), Some(h(2)), r);
        let mut response = GetMoe3PositionResponse {
            parent: h(1).to_string(), model: h(2).to_string(), root: h(3).to_string(),
            quantity_profile: "MOE3".into(), decimals: 8, balance_atoms: "2".into(),
            allowance_atoms: "3".into(), next_nonce: "1".into(), inventory_atoms: "1".into(),
            holder_atoms: "3".into(), retired_atoms: "1".into(), issued_atoms: "5".into(),
            real_sompi: "0".into(), virtual_sompi: "1".into(), seed_floor_sompi: "0".into(),
            settlement: None,
        };
        assert!(check(response.clone()).unwrap().settlement.is_none());
        let old = PrefixView { block: h(5), root: h(6) };
        response.settlement = Some(PositionSettlement {
            profile: h(4), safe: Some(old), settled: Some(old), settled_atoms: Some("1".into()),
            external_atoms: "0".into(), status: PositionStatus::Provisional,
        });
        assert!(check(response.clone()).is_ok());
        // Even the minimum of current and settled balances cannot authorize redemption.
        response.settlement.as_mut().unwrap().external_atoms = "1".into();
        let Err(RpcError::Diagnostic(d)) = check(response) else { panic!("missing corruption diagnostic") };
        assert_eq!((d.code, d.parent, d.root), (DiagnosticCode::Corrupt, Some(h(1)), Some(h(3))));
    }

    #[test]
    fn live_quote_requires_curve_inventory_and_cash_backing() {
        let mut response = GetMoe3PositionResponse {
            quantity_profile: "MOE3".into(), decimals: 8, inventory_atoms: "1".into(), holder_atoms: "3".into(), retired_atoms: "1".into(),
            issued_atoms: "5".into(), real_sompi: "0".into(), virtual_sompi: "1".into(),
            seed_floor_sompi: "0".into(), ..Default::default()
        };
        assert_eq!(market_amounts(&response).unwrap().issued, 5);
        response.virtual_sompi = "0".into();
        assert!(market_amounts(&response).is_err());
        response.virtual_sompi = "1".into();
        response.inventory_atoms = "0".into();
        response.holder_atoms = "4".into();
        assert!(market_amounts(&response).is_err());
    }
}
