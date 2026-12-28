//! RFC-0019 order reads. The wallet and WASM use the same validation as the SDK.
pub use kaspa_consensus_core::palw_market_observation_v1::{
    OrderCheckpoint, OrderContract, SETTLEMENT_VIEW, check_order_result, next_order_checkpoint,
};

#[cfg(feature = "native-rpc")]
pub use kaspa_rpc_core::market_order::{CreditHistory, OrderUpdate, compare_order_credits, read_order_review, read_order_settlement};
#[cfg(feature = "native-rpc")]
mod payments;
#[cfg(feature = "native-rpc")]
pub use payments::{read_order_payment_review, read_order_payments, read_order_payments_at, same_order_sample};

use kaspa_consensus_core::{Hash64, config::params::Params, palw_market_observation_v1::Anchor};
use serde_json::Value;

// The caller supplies the expected order IDs. A replacement can advance its
// cursor only after both old and new orders saw the same publication.
pub fn next_observation_anchor(
    params: &Params,
    tip: Hash64,
    previous: Option<Anchor>,
    order: Hash64,
    result: &Value,
    replaced: Option<(Hash64, &Value)>,
) -> Result<Option<Anchor>, &'static str> {
    Ok(next_order_checkpoint(params, tip, previous, None, order, result, replaced)?.map(|point| point.anchor()))
}
