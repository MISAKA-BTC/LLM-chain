//! Bounded, parent-scoped staging for the configured local heartbeat producer.
use kaspa_rpc_core::{RpcError, RpcResult, SubmitPaidExecDraftRequest, SubmitPaidExecDraftResponse};
use serde_json::{Map, Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::Path,
};

const DRAFT_FILE: &str = "paid-exec-drafts.json";
const MAX_BYTES: u64 = 2 << 20;

pub(crate) fn store(
    directory: &Path,
    request: SubmitPaidExecDraftRequest,
    response: &SubmitPaidExecDraftResponse,
    limit: usize,
) -> RpcResult<()> {
    let error = |reason: std::io::Error| RpcError::General(reason.to_string());
    let path = directory.join(DRAFT_FILE);
    let mut current = match File::open(&path) {
        Ok(file) => {
            let mut raw = Vec::new();
            file.take(MAX_BYTES + 1).read_to_end(&mut raw).map_err(error)?;
            if raw.len() as u64 > MAX_BYTES {
                return Err(RpcError::General("local paid EXEC inbox exceeds its capacity".into()));
            }
            serde_json::from_slice::<Value>(&raw).map_err(|e| RpcError::General(e.to_string()))?
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Value::Null,
        Err(err) => return Err(error(err)),
    };
    let genesis = json!(request.genesis);
    let tip = json!(request.pinned_block);
    if current["genesis"] != genesis || current["pinnedBlock"] != tip {
        current = json!({"genesis":genesis, "pinnedBlock":tip, "drafts":Map::new()});
    }
    let drafts = current["drafts"].as_object_mut().ok_or_else(|| RpcError::General("invalid retained paid EXEC inbox".into()))?;
    let slot = response.slot.to_string();
    let draft = json!({
        "genesis":request.genesis, "pinned_block":request.pinned_block, "source_parent":request.source_parent,
        "transactions":[request.close,request.program]
    });
    if let Some(previous) = drafts.get(&slot) {
        if previous == &draft {
            return Ok(());
        }
        return Err(RpcError::General("paid EXEC slot already has a different signed draft".into()));
    }
    if drafts.len() >= limit {
        return Err(RpcError::General("paid EXEC inbox is full for the selected parent".into()));
    }
    drafts.insert(slot, draft);
    let bytes = serde_json::to_vec(&current).map_err(|e| RpcError::General(e.to_string()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(RpcError::General("paid EXEC inbox exceeds its byte budget".into()));
    }
    // The caller holds the sole insertion permit. An unfinished temporary file
    // is scoped to the node's operator-owned inbox, and is never read by a worker.
    let temp = directory.join(".paid-exec-drafts.pending");
    match fs::remove_file(&temp) {
        Ok(()) => (),
        Err(err) if err.kind() == ErrorKind::NotFound => (),
        Err(err) => return Err(error(err)),
    }
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp).map_err(error)?;
    file.write_all(&bytes).and_then(|()| file.sync_all()).map_err(error)?;
    fs::rename(temp, path).map_err(error)?;
    File::open(directory).and_then(|dir| dir.sync_all()).map_err(error)
}
