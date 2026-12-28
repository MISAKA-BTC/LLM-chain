//! Shared conversion of selected POSITION quantities. An older response
//! without a settlement extension does not establish a protected balance.
use kaspa_consensus_core::{Hash64, palw_market_observation_v1::atoms};

/// Decode the same atom quantities and reserve constraints used by the native quote.
pub fn market_amounts(
    response: &crate::GetMoe3PositionResponse,
) -> Result<kaspa_consensus_core::palw_model_market_v1::moe3::MarketAmounts, &'static str> {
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
pub async fn read_position(
    client: &(impl crate::api::rpc::RpcApi + ?Sized),
    request: crate::GetMoe3PositionRequest,
) -> Result<crate::GetMoe3PositionResponse, crate::error::RpcError> {
    let parent = request.parent.parse::<Hash64>().ok();
    let model = request.model.parse::<Hash64>().ok();
    let response = client.get_moe3_position_call(None, request).await?;
    checked_position_response(parent, model, response)
}

pub fn checked_position_response(
    parent: Option<Hash64>,
    model: Option<Hash64>,
    response: crate::GetMoe3PositionResponse,
) -> Result<crate::GetMoe3PositionResponse, crate::error::RpcError> {
    use crate::error::{DiagnosticCode, RetryClass, RpcDiagnostic, RpcError};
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
    if selected == Hash64::default()
        || state_root == Hash64::default()
        || response.parent.parse::<Hash64>().ok() != parent
        || model.is_none()
        || response.model.parse::<Hash64>().ok() != model
    {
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
    u64::try_from(atoms(&response.next_nonce).map_err(invalid)?).map_err(|_| invalid("MOE3 signer nonce exceeds u64"))?;
    Ok(response)
}

mod publication;
pub use publication::book::{BOOK_VIEW, read_owner_book};
pub use publication::{PUBLICATION_VIEW, PositionPublication};
