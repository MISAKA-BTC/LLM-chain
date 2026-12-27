//! Local release authority must see both the ordinary finality witness
//! and the authenticated credit history. Never use a peer's latest tip,
//! a candidate's declared parent or a wall clock as the release frontier.
use super::{Consensus, ConsensusApi};
use kaspa_consensus_core::{BlockHash, palw_native_resource_v1::NativeChainStateV1};
use std::sync::Arc;

pub(super) type Finalized = (BlockHash, BlockHash, Arc<NativeChainStateV1>);

fn confirmed_path(
    point: BlockHash,
    confirmed: BlockHash,
    tip: BlockHash,
    mut ancestor: impl FnMut(BlockHash, BlockHash) -> std::io::Result<bool>,
) -> Result<(), String> {
    if !ancestor(point, confirmed).map_err(|e| e.to_string())? || !ancestor(confirmed, tip).map_err(|e| e.to_string())? {
        return Err("material finality outside confirmed GC2 ledger".into());
    }
    Ok(())
}

impl Consensus {
    pub(super) fn check_material_publication(&self, version: u64) -> Result<(), String> {
        if self.gc2_publication_ready_v1().map_err(|e| e.to_string())? != version {
            return Err("material release publication changed".into());
        }
        Ok(())
    }
    pub(super) fn check_material_finality(&self, version: u64, tip: BlockHash, finality: BlockHash) -> Result<(), String> {
        self.check_material_publication(version)?;
        let Some(profile) = self.config.params.isolated_gc2_profile() else { return Ok(()) };
        let (_, virtual_state, row) = self.lkg_virtual_state.load_gc2_versioned();
        if row.is_none() && !profile.active_at(virtual_state.daa_score) {
            return self.check_material_publication(version);
        }
        let vp = &self.virtual_processor;
        let (observed, confirmed, _) = vp.gc2_checked_market_publication_v1(profile).map_err(|e| e.to_string())?;
        if observed != tip {
            return Err("material release ledger changed".into());
        }
        confirmed_path(finality, confirmed, tip, |a, b| vp.gc2_is_chain_ancestor_checked_v1(a, b))?;
        self.check_material_publication(version)
    }

    pub(super) fn material_ledger_state(&self, point: BlockHash) -> Result<Arc<NativeChainStateV1>, String> {
        if self.lkg_virtual_state.load_gc2_versioned().2.is_some() {
            let owner = self.virtual_processor.palw_historical_state_checked_v1(point).map_err(|e| e.to_string())?;
            self.virtual_processor.check_palw_historical_state_v1(&owner).map_err(|e| e.to_string())?;
            return Ok(owner.state_owner());
        }
        self.virtual_processor
            .palw_candidate_state_v2_checked(point)
            .map(Arc::new)
            .map_err(|e| format!("material release state unavailable: {e:?}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finalized_material_needs_both_authenticated_segments() {
        let [a, b, c] = [1, 2, 3].map(BlockHash::from_u64_word);
        for denied in [(a, b), (b, c)] {
            assert!(confirmed_path(a, b, c, |x, y| Ok((x, y) != denied)).is_err());
        }
        assert!(confirmed_path(a, b, c, |_, _| Err(std::io::ErrorKind::WouldBlock.into())).is_err());
        let mut inspected = Vec::new();
        confirmed_path(a, b, c, |x, y| {
            inspected.push((x, y));
            Ok(true)
        })
        .unwrap();
        assert_eq!(inspected, vec![(a, b), (b, c)]);
        // Same IDs do not waive acceptance checks.
        assert!(confirmed_path(b, b, b, |_, _| Ok(false)).is_err());
    }
}
