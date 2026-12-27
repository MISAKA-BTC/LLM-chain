//! Local reservation keys are independent of the selected parent and outbox.
//! Only the exact journal can resume. Reorg, deadline expiry and a missing RPC
//! receipt cannot by themselves release a possibly signed payment.
use super::{error, signing_journal::digest};
use crate::CliError;
use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint};
use std::path::Path;

pub(super) fn root() -> Result<std::path::PathBuf, CliError> {
    Ok(dirs::home_dir().ok_or_else(|| error("missing EXEC signer home"))?.join(".misaka-exec-grants-v1"))
}

pub(super) fn prepare(
    genesis: Hash64,
    journal: &Path,
    assignment: Hash64,
    miner_slot: Option<u64>,
    terms: impl serde::Serialize,
    inputs: impl IntoIterator<Item = TransactionOutpoint>,
    resume: impl Into<super::grant_book::Mode>,
) -> Result<super::grant_book::Preparation, CliError> {
    let root = root()?;
    prepare_at(&root, genesis, journal, assignment, miner_slot, terms, inputs, resume)
}

pub(super) fn prepare_at(
    root: &Path,
    genesis: Hash64,
    journal: &Path,
    assignment: Hash64,
    miner_slot: Option<u64>,
    terms: impl serde::Serialize,
    inputs: impl IntoIterator<Item = TransactionOutpoint>,
    resume: impl Into<super::grant_book::Mode>,
) -> Result<super::grant_book::Preparation, CliError> {
    let directory = journal.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let path = directory.canonicalize().map_err(error)?.join(journal.file_name().ok_or_else(|| error("missing EXEC journal name"))?);
    let mut keys = inputs.into_iter().map(|input| digest(&("EXEC/input/v1", genesis, input))).collect::<Result<Vec<_>, _>>()?;
    if keys.is_empty() {
        return Err(error("empty EXEC payment inventory"));
    }
    // A producer represents the whole shared close, never each miner's
    // already signed draft. Slots of independent miners can run concurrently.
    keys.push(digest(&("EXEC/assignment/v1", genesis, assignment, miner_slot))?);
    keys.sort_unstable_by_key(|key| key.as_bytes());
    let owner = digest(&("EXEC/inventory/v1", genesis, path.as_os_str().as_encoded_bytes(), terms, &keys))?;
    let ids: Vec<_> = keys.into_iter().map(Hash64::as_bytes).collect();
    super::grant_book::prepare(root, owner.as_bytes(), &ids, resume).map_err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_outboxes_share_grants_only_in_the_same_network() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("book");
        let h = Hash64::from_u64_word;
        let point = |n| TransactionOutpoint::new(h(n), 0);
        let reserve = |genesis, name: &str, slot, tip, inputs: [u64; 2], resume| {
            prepare_at(&root, h(genesis), &tmp.path().join(name), h(14), slot, h(tip), inputs.map(point), resume)
                .and_then(|prepared| prepared.commit().map_err(error))
        };
        reserve(3, "miner", Some(0), 5, [1, 2], false).unwrap();
        reserve(3, "miner", Some(0), 5, [2, 1], true).unwrap();
        assert!(reserve(3, "miner", Some(0), 6, [1, 2], true).is_err());
        assert!(reserve(3, "other", Some(0), 5, [3, 4], false).is_err());
        assert!(reserve(3, "producer", None, 5, [4, 2], false).is_err());
        reserve(3, "producer", None, 5, [3, 4], false).unwrap();
        reserve(3, "other", Some(1), 5, [5, 6], false).unwrap();
        reserve(4, "other", Some(0), 5, [1, 2], false).unwrap();
    }
}
