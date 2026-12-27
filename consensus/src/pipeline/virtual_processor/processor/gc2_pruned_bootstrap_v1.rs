//! RFC-0018. A remote pruning point cannot move the locally audited starting
//! point forward. In particular a block between adoption and activation can
//! already omit the accepted ancestry needed to validate the first GC2 link.
use super::*;
use kaspa_consensus_core::palw_gc2::profile::{BootstrapCommitments, Gc2Profile};

fn permitted_history_start(block: BlockHash, daa: u64, blue: u64, checkpoint: &BootstrapCommitments) -> bool {
    if block == checkpoint.block {
        return (daa, blue) == (checkpoint.daa_score, checkpoint.blue_score);
    }
    // Legacy sync can start earlier and replay through adoption. Equal DAA
    // alone does not imply the same selected block or the same branch.
    daa <= checkpoint.daa_score && blue < checkpoint.blue_score
}

impl VirtualStateProcessor {
    fn gc2_require_unpublished_v1(&self, profile: Gc2Profile, target: BlockHash) -> PruningImportResult<()> {
        let unavailable = |why: String| PruningImportError::PruningPointImportContextUnavailable(target, why);
        let (generation, local, published) = self.lkg_virtual_state.load_gc2_versioned();
        let stored = crate::model::stores::gc2_ledger::DbGc2LedgerStore::new(self.db.clone())
            .virtual_record()
            .map_err(|err| unavailable(err.to_string()))?;
        if gc2_history_checked_v1::gc2_import_would_replace_active_v1(
            profile.manifest().activation_daa,
            local.daa_score,
            published.is_some() || stored.is_some(),
        ) {
            return Err(unavailable("intrusive import would replace an active GC2 ledger".into()));
        }
        if self.lkg_virtual_state.load_versioned().0 != generation {
            return Err(unavailable("GC2 publication changed during pruning import preflight".into()));
        }
        Ok(())
    }

    /// Active-instance check before acquiring a peer proof and again at the
    /// staging handoff. The peer's target header need not be present locally.
    pub(crate) fn gc2_pruned_bootstrap_allowed_v1(&self, point: BlockHash) -> bool {
        let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile() else { return false };
        point == profile.manifest().bootstrap.block
            && crate::model::stores::gc2_bootstrap::freshness::ready(&self.native_redemption_params_v33, true).is_ok()
            && self.gc2_verified_bootstrap_v1(profile).is_ok()
            && self.gc2_require_unpublished_v1(profile, point).is_ok()
    }

    /// Runs before storing a proof or resetting import state. At this point a
    /// fresh staging DB does not yet have GHOSTDAG data for the target.
    pub(crate) fn gc2_check_pruning_context_v1(&self, header: &Header) -> PruningImportResult<()> {
        let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile() else { return Ok(()) };
        let point = header.hash;
        crate::model::stores::gc2_bootstrap::freshness::ready(&self.native_redemption_params_v33, true)
            .map_err(|e| PruningImportError::PruningPointImportContextUnavailable(point, e.to_string()))?;
        let manifest = profile.manifest();
        let pin = &manifest.bootstrap;
        let mismatch = |reason: &str| PruningImportError::PruningPointImportGenerationMismatch(point, reason.into());
        gc2_history_checked_v1::check_history_header_v1(header, point).map_err(|e| mismatch(&e.to_string()))?;
        if header.version == kaspa_consensus_core::header::GC2_HEADER_VERSION || profile.active_at(header.daa_score) {
            return Err(PruningImportError::PruningPointImportContextUnavailable(
                point,
                "GC2 requires ordinary retained block and certificate history from the original adopted checkpoint".into(),
            ));
        }
        if !permitted_history_start(point, header.daa_score, header.blue_score, pin) {
            return Err(mismatch("pruning target skips or contradicts the adopted GC2 checkpoint"));
        }
        if point == pin.block {
            if header.utxo_commitment != pin.utxo_state || header.evm_commitment_root != pin.evm_state {
                return Err(mismatch("GC2 bootstrap header differs from the adopted UTXO or EVM root"));
            }
            self.gc2_verified_bootstrap_v1(profile)
                .map_err(|e| PruningImportError::PruningPointImportContextUnavailable(point, e.to_string()))?;
        }
        self.gc2_require_unpublished_v1(profile, point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gc2_pruned_start_cannot_skip_the_audited_predecessor_on_a_daa_plateau() {
        let hash = BlockHash::from_u64_word;
        let pin = BootstrapCommitments {
            block: hash(17),
            daa_score: 100,
            blue_score: 111,
            palw_state: hash(1),
            utxo_state: hash(2),
            evm_state: hash(3),
            effective_order: hash(4),
            certified_index: hash(5),
            pending_liabilities: hash(6),
            retained_material: hash(7),
            legacy_identity: Default::default(),
            legacy_schedule: Default::default(),
        };
        for (block, daa, blue, allowed) in [
            (17, 100, 111, true),
            (17, 99, 111, false),
            (17, 100, 110, false),
            (18, 100, 111, false),
            (18, 100, 112, false),
            (18, 99, 111, false),
            (18, 101, 110, false),
            (16, 100, 110, true),
            (16, 99, 103, true),
        ] {
            assert_eq!(permitted_history_start(hash(block), daa, blue, &pin), allowed);
        }
    }
}
