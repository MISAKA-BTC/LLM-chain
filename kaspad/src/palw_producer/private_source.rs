//! One parent-pinned job for a local paid-profile source miner.
use kaspa_consensus_core::{
    Hash64, palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::moe3_award::source_template_reference,
};
use serde::Deserialize;
use std::{fs::File, io::Read};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    parent: Hash64,
    extra_data: String,
}

pub(super) fn requested(genesis: Hash64, parent: Hash64) -> Result<Option<Moe2AwardReference>, String> {
    let Some(path) = std::env::var_os("MISAKA_PRIVATE_MOE3_SOURCE_REQUEST") else { return Ok(None) };
    let mut reader = File::open(path).map_err(|e| format!("private source request: {e}"))?.take(4097);
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > 4096 { return Err("oversize private source request".into()); }
    let request: Request = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if request.parent != parent { return Err("private source request is for another selected parent".into()); }
    source_template_reference(genesis, request.extra_data.as_bytes()).map(Some).map_err(str::to_owned)
}
