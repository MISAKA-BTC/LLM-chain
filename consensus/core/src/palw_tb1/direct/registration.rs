//! Direct first term only. The immutable roster and all four owner,
//! operator, duty, channel and payment consents authenticate the cohort.
//! History depth alone never authorizes start, publication or settlement.
//! Use the selected-parent API, including GC2's SecurityParent projection.
use super::*;
use crate::api::ConsensusApi;

pub const AUTHENTICATED: u16 = 2;
// The non-event selected-depth bounds are committed in this version.
// They are independent of EXEC and PANEL certificates and native finality.
pub const REGISTRATION_EDGES: u64 = 3;
pub const REGISTRATION_BLUE: u64 = 3;
pub const REGISTRATION_DAA: u64 = 1;

impl Config {
    pub fn registration_rules(&self) -> Hash64 {
        if self.version == 1 {
            return Self::rules_id();
        }
        digest(
            b"MISAKA/TB1/direct/rules/v2",
            &(GENESIS, REGISTER, START, self.version, REGISTRATION_EDGES, REGISTRATION_BLUE, REGISTRATION_DAA),
        )
    }

    /// Return the common selected prefix and whether it covers the registration.
    /// The caller must first resolve the Genesis config and verify the signed
    /// registration in its own parent state. An unavailable path is an error.
    pub fn registration_cut(&self, history: &dyn ConsensusApi, parent: Hash64, anchor: Hash64) -> io::Result<(Hash64, bool)> {
        check(self.version == AUTHENTICATED && parent != Hash64::default() && anchor != Hash64::default())?;
        let read = |id| {
            let header = history.get_header(id).map_err(io::Error::other)?;
            check(header.hash == id)?;
            Ok::<_, io::Error>(header)
        };
        let tip = read(parent)?;
        let origin = read(anchor)?;
        let mut cursor = tip.clone();
        for _ in 0..REGISTRATION_EDGES {
            if cursor.direct_parents().is_empty() {
                return Ok((cursor.hash, false));
            }
            let id = history.get_selected_parent_hash(cursor.hash).map_err(io::Error::other)?;
            check(id != Hash64::default() && cursor.direct_parents().contains(&id))?;
            let previous = read(id)?;
            check(previous.blue_score < cursor.blue_score && previous.daa_score <= cursor.daa_score)?;
            cursor = previous;
        }
        let covered = tip.blue_score.checked_sub(origin.blue_score).is_some_and(|d| d >= REGISTRATION_BLUE)
            && tip.daa_score.checked_sub(origin.daa_score).is_some_and(|d| d >= REGISTRATION_DAA)
            && (cursor.hash == anchor || history.is_chain_ancestor_of(anchor, cursor.hash).map_err(io::Error::other)?);
        Ok((cursor.hash, covered))
    }
}
