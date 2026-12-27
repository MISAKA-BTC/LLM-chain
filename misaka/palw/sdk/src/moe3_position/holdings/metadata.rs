//! The SDK resolves the committee from authenticated native state. The
//! transport-level display checks are shared with Wallet and WASM.
use super::*;
use kaspa_consensus_core::palw_tb1::mad2_admission::metadata::Scope;

pub(super) async fn read(
    client: &KaspaRpcClient, state: &PalwChainStateV2, params: &Params, model: Hash64, tip: Hash64, daa: u64,
) -> Option<Value> {
    let scope = Scope::from_selected(state, params, model).ok()??;
    kaspa_rpc_core::model_display::read(client, scope, model, tip, daa).await
}
