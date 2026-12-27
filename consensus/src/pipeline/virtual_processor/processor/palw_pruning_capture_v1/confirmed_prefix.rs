//! The physical body floor protects accepted links. PublicPrefix is a
//! separate paid export cache. Its only reader checks the original frozen
//! seed and refuses requests at or after material_until_daa. Do not move
//! the body floor, delete a delta, or touch another Court family here.
use super::*;
use kaspa_database::prelude::StoreResult;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Cut {
    point: BlockHash,
    epoch: u64,
    generation: u64,
    checkpoint: BlockHash,
}

impl VirtualStateProcessor {
    pub(crate) fn gc_confirmed_prefix_history_v1(&self) -> StoreResult<usize> {
        let params = &self.native_redemption_params_v33;
        let Some(profile) = params.isolated_gc2_profile() else { return self.gc_expired_prefix_history() };
        let fresh = || crate::model::stores::gc2_bootstrap::freshness::ready(params, true).is_ok();
        if !fresh() {
            return Ok(0);
        }
        // Probe one ordered expiry key. Do not run a credit walk when no
        // expired rows could benefit from a newer logical release point.
        let probe = self.with_material_gc_v1(|palw, point, checkpoint, epoch| {
            if point == checkpoint || point == self.genesis.hash {
                return Ok(None);
            }
            let daa = self.headers_store.get_daa_score(point)?;
            if !profile.active_at(daa) {
                return Ok(None);
            }
            let (_, first) = palw.gc_prefix_history_page_v1(&mut WriteBatch::default(), daa, 0)?;
            if first.is_none_or(|until| until >= daa) {
                return Ok(None);
            }
            Ok(Some(Cut { point, epoch, checkpoint, generation: self.lkg_virtual_state.load_versioned().0 }))
        })?;
        let Some(probe) = probe else { return Ok(0) };
        let Some(cut) = probe else { return self.gc_expired_prefix_history() };
        let verify = || -> std::io::Result<bool> {
            // No GC writer held over the ordinary bounded history walk.
            let view = self.palw_historical_view_checked_v1()?;
            let scope = view.chain_history_scope_v1();
            if scope.pruning_point != cut.point || scope.import_epoch != cut.epoch {
                return Ok(false);
            }
            let (tip, confirmed, _) = self.gc2_checked_market_publication_v1(profile)?;
            if !self.gc2_is_chain_ancestor_checked_v1(cut.point, confirmed)?
                || !self.gc2_is_chain_ancestor_checked_v1(confirmed, tip)?
            {
                return Ok(false);
            }
            if let Some(anchor) = crate::model::stores::gc2_bootstrap::recovery::configured(profile)
                && !self.gc2_is_chain_ancestor_checked_v1(anchor.block(), tip)?
            {
                return Ok(false);
            }
            self.gc2_recovery_guard_v1(view)?;
            Ok(true)
        };
        match verify() {
            Ok(true) => (),
            Ok(false) => return Ok(0),
            Err(error) => {
                debug!("GC2 paid prefix collection deferred: {error}");
                return Ok(0);
            }
        }
        Ok(self
            .with_material_gc_v1(|palw, point, checkpoint, epoch| {
                let capture = || Cut { point, checkpoint, epoch, generation: self.lkg_virtual_state.load_versioned().0 };
                if capture() != cut {
                    return Ok(0);
                }
                let daa = self.headers_store.get_daa_score(point)?;
                let mut batch = WriteBatch::default();
                // Reauthenticate the actual bytes behind every expiry index.
                let (count, _) = palw.gc_prefix_history_page_v1(&mut batch, daa, Self::PREFIX_GC_BATCH)?;
                if count == 0 {
                    return Ok(0);
                }
                // Try-only, in the same serialisation domain as publication and
                // new certificate observations. A busy archive is a local retry.
                let Some(archive) = self.gc2_certificate_archive.try_lock() else { return Ok(0) };
                if archive.publication_pending(profile)? || capture() != cut || !fresh() {
                    return Ok(0);
                }
                self.db.write(batch)?;
                debug!("GC2 paid prefix collection: served={point} daa={daa} body_floor={checkpoint} rows={count}");
                Ok(count)
            })?
            .unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefix_expiry_cannot_cross_import_or_publication_at_the_same_point() {
        let cut = Cut { point: BlockHash::from_u64_word(2), checkpoint: BlockHash::from_u64_word(1), epoch: 3, generation: 4 };
        assert_ne!(cut, Cut { epoch: 4, ..cut });
        assert_ne!(cut, Cut { generation: 5, ..cut });
        assert_ne!(cut, Cut { point: cut.checkpoint, ..cut });
        assert_ne!(cut, Cut { checkpoint: cut.point, ..cut });
    }
}
