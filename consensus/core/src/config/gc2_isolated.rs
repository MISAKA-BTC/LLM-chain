//! Explicit, size-bounded operator pin for prospective rules on an existing
//! paid genesis. Reading this file neither connects nor activates any network.
use crate::palw_gc2::profile::{IsolatedGc2Manifest, MAX_MANIFEST_BYTES};
use std::path::Path;
pub use super::gc2_input::{read_pinned_bytes, sha256_reader};

pub fn load_pinned(path: &Path, digest: &str) -> Result<IsolatedGc2Manifest, String> {
    let bytes = read_pinned_bytes(path, digest, MAX_MANIFEST_BYTES)?;
    IsolatedGc2Manifest::from_bytes(&bytes).map_err(|e| e.to_string())
}
