//! Durable local fence after authenticated payload retirement. This marker is
//! never a consensus verdict or proof; it prevents a local cache/replay fallback
//! from resurrecting an unavailable claim below its recorded rollback frontier.
use kaspa_consensus_core::{Hash64, palw_state_v2::court6h::PayloadReleaseReceiptV1};
use serde::{Deserialize, Serialize};
use std::{
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PayloadRetirementV1 {
    pub version: u16,
    pub genesis: Hash64,
    pub claim: Hash64,
    pub original_block: Hash64,
    pub release_id: Hash64,
    pub rollback_floor: Hash64,
    pub inventory_digest: String,
}

impl PayloadRetirementV1 {
    /// The caller must first authenticate matching selected/finalized releases.
    pub fn from_release(genesis: Hash64, release: &PayloadReleaseReceiptV1, inventory_digest: String) -> io::Result<Self> {
        let marker = Self {
            version: 1,
            genesis,
            claim: release.claim,
            original_block: release.original_block,
            release_id: release.id()?,
            rollback_floor: release.released_block,
            inventory_digest,
        };
        marker.validate(release.claim)?;
        Ok(marker)
    }
    pub fn validate(&self, claim: Hash64) -> io::Result<()> {
        if self.version != 1
            || self.claim != claim
            || [self.genesis, self.claim, self.original_block, self.release_id, self.rollback_floor].contains(&Hash64::default())
            || self.inventory_digest.len() != 128
            || !self.inventory_digest.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid payload retirement fence"));
        }
        Ok(())
    }
}

pub fn filename(claim: Hash64) -> String {
    format!("fast600-expired-{claim}.json")
}

pub fn read(directory: &Path, claim: Hash64) -> io::Result<Option<PayloadRetirementV1>> {
    let file =
        match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(directory.join(filename(claim))) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "nonregular payload retirement fence"));
    }
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes)?;
    if bytes.len() > 4096 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "oversized payload retirement fence"));
    }
    let marker: PayloadRetirementV1 = serde_json::from_slice(&bytes)?;
    marker.validate(claim)?;
    Ok(Some(marker))
}

/// Run before every local read and before any network/cache fallback. Even if
/// all payload bytes are manually copied back, this claim remains retired.
pub fn require_available(directory: &Path, claim: Hash64) -> io::Result<()> {
    if let Some(marker) = read(directory, claim)? {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "HistoricalMaterialUnavailable: claim {} was released; restart from a checkpoint at or after rollback frontier {}",
                claim, marker.rollback_floor
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retirement_fence_survives_payload_recreation_and_bad_markers_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let marker = PayloadRetirementV1 {
            version: 1,
            genesis: h(1),
            claim: h(2),
            original_block: h(3),
            release_id: h(4),
            rollback_floor: h(5),
            inventory_digest: "a".repeat(128),
        };
        assert!(require_available(dir.path(), h(2)).is_ok());
        std::fs::write(dir.path().join(filename(h(2))), serde_json::to_vec(&marker).unwrap()).unwrap();
        std::fs::write(dir.path().join(format!("original-{}.tiles", h(2))), b"restored old bytes").unwrap();
        let error = require_available(dir.path(), h(2)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(error.to_string().contains("HistoricalMaterialUnavailable"));
        assert!(require_available(dir.path(), h(3)).is_ok());
        std::fs::write(dir.path().join(filename(h(2))), b"corrupt").unwrap();
        assert!(require_available(dir.path(), h(2)).is_err());
    }
}
