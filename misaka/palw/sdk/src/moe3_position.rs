//! Signed transaction payload preparation for the native eight-decimal POSITION ledger.
use kaspa_consensus_core::{Hash64, palw_state_v2::{PalwBondKeyV2, moe3_order::{Order, Side}}};
use serde::Deserialize;

#[cfg(feature = "native-rpc")]
pub mod holdings;
#[cfg(feature = "native-rpc")]
pub mod movement;

pub use kaspa_consensus_core::palw_market_observation_v1::atoms;

/// Selected-state holder preparation and unsigned custody payments. These
/// do not use a POSITION order, a wallet allowance or the submission RPC.
pub mod custody {
    pub use kaspa_consensus_core::palw_state_v2::moe3_order::evidence::{
        Capacity,
        payment::{
            Funding, Request,
            plan::{Plan, Sponsor},
        },
    };
}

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

#[cfg(feature = "native-rpc")]
pub use kaspa_rpc_core::market_position::{market_amounts, read_owner_book, read_position};

#[cfg(all(test, feature = "native-rpc"))]
mod market_tests {
    use super::*;
    use kaspa_rpc_core::{GetMoe3PositionResponse, market_position::checked_position_response};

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
