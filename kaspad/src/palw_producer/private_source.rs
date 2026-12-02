//! One parent-pinned job for a local paid-profile source miner.
use kaspa_consensus_core::{
    Hash64, palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::moe3_award::{SOURCE_REQUEST_V2, source_template_reference},
};
use serde::Deserialize;
use std::{fs::File, io::Read};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    parent: Hash64,
    extra_data: String,
}

pub(super) fn requested(genesis: Hash64, parent: Hash64) -> Result<Option<(Moe2AwardReference, bool)>, String> {
    let launch = std::env::var_os("MISAKA_PRIVATE_MOE3_LAUNCH_DIR").map(std::path::PathBuf::from);
    let path = launch.as_ref().map(|dir| dir.join("source-request.json"))
        .or_else(|| std::env::var_os("MISAKA_PRIVATE_MOE3_SOURCE_REQUEST").map(Into::into));
    let Some(path) = path else { return Ok(None) };
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if launch.is_some() && e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("private source request: {e}")),
    };
    let mut reader = file.take(4097);
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > 4096 { return Err("oversize private source request".into()); }
    decode_source_request(genesis, parent, &bytes).map(Some)
}

fn decode_source_request(genesis: Hash64, parent: Hash64, bytes: &[u8]) -> Result<(Moe2AwardReference, bool), String> {
    let request: Request = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if request.parent != parent { return Err("private source request is for another selected parent".into()); }
    let bytes = request.extra_data.as_bytes();
    let job = source_template_reference(genesis, bytes).map_err(str::to_owned)?;
    Ok((job, bytes.starts_with(SOURCE_REQUEST_V2)))
}

/// A paid-profile signer can hand its sealed award to a separate submitBlock
/// client. Publish exactly once so the observer never sees a partial block.
pub(super) fn award_export(parent: Hash64, txs: &[kaspa_consensus_core::tx::Transaction]) -> Result<Option<std::path::PathBuf>, String> {
    let path = if let Some(dir) = std::env::var_os("MISAKA_PRIVATE_MOE3_LAUNCH_DIR") {
        let dir = std::path::PathBuf::from(dir);
        let permit = match std::fs::read_to_string(dir.join("award-parent")) {
            Ok(permit) => permit,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        if permit != parent.to_string() { return Err("award export parent changed".into()); }
        dir.join("signed-award.json")
    } else if let Some(path) = std::env::var_os("MISAKA_PRIVATE_MOE3_SIGNED_AWARD") {
        path.into()
    } else {
        return Ok(None);
    };
    if path.exists() { return Err("private signed award already published".into()); }
    if !txs.iter().any(|tx| tx.subnetwork_id == kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        && tx.payload.as_slice() == kaspa_consensus_core::palw_state_v2::moe3_award::TAG) {
        return Err("waiting for the funded MOE3 award in the private template".into());
    }
    Ok(Some(path))
}

pub(super) fn export(path: &std::path::Path, block: &kaspa_consensus_core::block::Block) -> Result<(), String> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).ok_or("signed award needs an output directory")?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    serde_json::to_writer(tmp.as_file_mut(), &kaspa_rpc_core::RpcBlock::from(block)).map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist_noclobber(path).map_err(|e| e.to_string())?;
    Ok(())
}

/// A rehearsal controller may allocate one ordinary floor-production turn at a
/// particular parent while its heartbeat miner is idle. Consensus admission
/// and the signed attempt still use the regular producer.
pub(super) fn floor_turn(parent: Hash64) -> bool {
    let Some(path) = std::env::var_os("MISAKA_PRIVATE_FLOOR_PARENT") else { return true };
    let Ok(file) = File::open(path) else { return false };
    let mut bytes = Vec::new();
    file.take(129).read_to_end(&mut bytes).is_ok() && bytes == parent.to_string().as_bytes()
}

/// Only ordinary rehearsal turns offer a completion window. Linking the offer
/// races atomically with the controller closing it to new winners.
pub(super) fn reserve_floor_finish(parent: Hash64) -> Result<Option<std::path::PathBuf>, String> {
    let Some(path) = std::env::var_os("MISAKA_PRIVATE_FLOOR_PARENT") else { return Ok(None) };
    let permit = std::path::PathBuf::from(path);
    let offer = permit.with_extension(format!("{parent}.offer"));
    let finishing = permit.with_extension(format!("{parent}.finishing"));
    match std::fs::hard_link(offer, &finishing) {
        Ok(()) => Ok(Some(finishing)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("private floor completion permit: {error}")),
    }
}

#[cfg(test)]
mod source_contract_tests {
    use super::*;
    use kaspa_consensus_core::palw_state_v2::moe3_award::source_template_request_at;

    #[test]
    fn local_source_preserves_the_requested_contract_and_parent() {
        let id = Hash64::from_u64_word;
        let job = Moe2AwardReference { claim: id(1), attempt: [2; 32], close: id(3), slot: 4, reservation: id(5) };
        for v2 in [false, true] {
            let extra = String::from_utf8(source_template_request_at(id(6), job, v2)).unwrap();
            let wire = serde_json::to_vec(&serde_json::json!({"parent":id(7),"extraData":extra})).unwrap();
            assert_eq!(decode_source_request(id(6), id(7), &wire).unwrap(), (job, v2));
            assert!(decode_source_request(id(6), id(8), &wire).is_err());
        }
    }
}
