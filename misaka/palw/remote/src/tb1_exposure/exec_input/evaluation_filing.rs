//! Receipt-scoped exchange between the non-paying worker and the fee holder.
use super::{Hash64, invalid};
use kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::{Qf1TerminalCarrier, Qf1TerminalRelation, TAG};
use std::{
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

pub(super) fn filename(block: Hash64) -> String {
    format!("evaluation-{block}.filing")
}

// No unversioned fallback. An earlier receipt of the same Claim can remain
// on disk after reorg but never supplies evidence for its replacement.
pub fn read(directory: &Path, claim: Hash64, block: Hash64) -> io::Result<Option<Vec<u8>>> {
    read_named(directory, claim, block, &filename(block))
}

pub(super) fn read_named(directory: &Path, claim: Hash64, block: Hash64, name: &str) -> io::Result<Option<Vec<u8>>> {
    let folder = directory.join(claim.to_string());
    match folder.symlink_metadata() {
        Ok(meta) if !meta.is_dir() => return Err(invalid("invalid evaluation Claim directory")),
        Ok(_) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    }
    let path = folder.join(name);
    let mut file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(invalid("expected regular evaluation disclosure"));
    }
    let mut prefix = [0; TAG.len() + 1];
    file.read_exact(&mut prefix)?;
    let relation = prefix
        .strip_prefix(TAG)
        .and_then(|bytes| Qf1TerminalRelation::from_code(bytes[0]))
        .ok_or_else(|| invalid("invalid evaluation disclosure tag or relation"))?;
    let cap = prefix.len() + 64 + relation.max_disclosure_bytes();
    if meta.len() > cap as u64 {
        return Err(invalid("oversized evaluation disclosure"));
    }
    let mut evidence = prefix.to_vec();
    file.take((cap - prefix.len() + 1) as u64).read_to_end(&mut evidence)?;
    if evidence.len() as u64 != meta.len()
        || !Qf1TerminalCarrier::decode(&evidence).is_ok_and(|carrier| carrier.original_block == block)
    {
        return Err(invalid("evaluation disclosure differs from the selected Original"));
    }
    Ok(Some(evidence))
}
