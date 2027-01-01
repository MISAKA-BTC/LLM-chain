//! Compare the physical generation again at recovery review, even if
//! startup already checked its predecessor. This read never lifts a stop.
#[path = "gc2_recovery_installation/execution.rs"]
mod execution;
use super::*;
use crate::{
    consensus::reader_store_io_error,
    model::stores::gc2_ledger::{DbGc2LedgerStore, Gc2VirtualPublication, Gc2VirtualSidecarV2},
};
use kaspa_database::prelude::CachePolicy;
use std::io::{self, ErrorKind};

fn same_installation(
    expected: u64,
    observed: u64,
    publication: Gc2VirtualPublication,
    stored: Option<Gc2VirtualPublication>,
    tip: BlockHash,
    reviewed: Option<Gc2VirtualSidecarV2>,
) -> io::Result<Gc2VirtualSidecarV2> {
    if observed != expected
        || publication.ledger_tip != tip
        || stored != Some(publication)
        || reviewed.is_some_and(|pin| publication != Gc2VirtualPublication::Confirmed(pin))
    {
        return Err(io::Error::new(ErrorKind::WouldBlock, "recovery payment installation changed"));
    }
    // A legacy row can restore its original execution base but is never
    // an independent recovery publication.
    match publication {
        Gc2VirtualPublication::Confirmed(value) => Ok(value),
        Gc2VirtualPublication::Legacy(_) => Err(io::Error::new(ErrorKind::InvalidData, "missing recovery confirmation head")),
    }
}

impl VirtualStateProcessor {
    // A cold reader has no running service to finish a long ancestry walk.
    // Resume only a single fixed route, never an entire payment review or
    // handoff. Unknown holds, changed views and stalled cursors still fail.
    pub(crate) fn gc2_recovery_route_v3<T>(&self, read: impl FnMut() -> io::Result<T>) -> io::Result<T> {
        let view = self.palw_historical_view_checked_v1()?;
        super::super::gc2_ancestry_v1::resume_route(view.chain_history_scope_v1(), || self.gc2_recovery_guard_v1(view), read)
    }

    pub(crate) fn gc2_recovery_ancestor_v3(&self, low: BlockHash, high: BlockHash) -> io::Result<bool> {
        self.gc2_recovery_route_v3(|| self.gc2_is_chain_ancestor_checked_v1(low, high))
    }

    // The caller owns a short virtual_stores read guard.
    fn gc2_recovery_row_locked_v3(
        &self,
        tip: BlockHash,
        version: u64,
        reviewed: Option<Gc2VirtualSidecarV2>,
    ) -> io::Result<Gc2VirtualSidecarV2> {
        let (observed, _, published) = self.lkg_virtual_state.load_gc2_versioned();
        let published = published.ok_or(ErrorKind::WouldBlock)?;
        let stored = DbGc2LedgerStore::new(self.db.clone()).virtual_record().map_err(reader_store_io_error)?;
        same_installation(version, observed, published, stored, tip, reviewed)
    }

    pub(crate) fn gc2_recovery_publication_v3(
        &self,
        tip: BlockHash,
        version: u64,
        reviewed: Option<Gc2VirtualSidecarV2>,
    ) -> io::Result<Gc2VirtualSidecarV2> {
        // The final writer confirmation runs under the same issuer gate
        // as signal_exit. An exit before the first binding must win too.
        self.check_shutdown_boundary().map_err(|_| io::Error::from(ErrorKind::Interrupted))?;
        let _stores = self.virtual_stores.try_read().ok_or(ErrorKind::WouldBlock)?;
        self.gc2_recovery_row_locked_v3(tip, version, reviewed)
    }

    // An approved handoff may advance the protected anchor in the same
    // physical DB. Read all links under one import and pruning scope.
    pub(crate) fn gc2_check_published_origin_v3(
        &self,
        params: &kaspa_consensus_core::config::params::Params,
        imported: BlockHash,
        version: u64,
        row: Gc2VirtualPublication,
    ) -> io::Result<bool> {
        self.gc2_checked_history_read_v1(|| {
            let tip = row.ledger_tip;
            if !self.gc2_is_chain_ancestor_inner_checked_v1(imported, tip)? {
                return Ok(false);
            }
            use crate::model::stores::gc2_bootstrap::trust;
            // Only a recovered writer has independent records to inherit.
            // Keep the state read under the same import/pruning view as the
            // publication and recheck the physical sidecar after ancestry.
            let native = trust::recovering(params)?.then(|| self.palw_certificate_state_v1(tip, None)).transpose()?;
            trust::check_published_prefix(
                params,
                row,
                native.as_ref().map(|point| &**point.state()),
                |low, high| self.gc2_is_chain_ancestor_inner_checked_v1(low, high),
                |expected| {
                    if let Some(point) = &native {
                        self.check_palw_historical_state_v1(point)?;
                    }
                    self.gc2_recovery_publication_v3(tip, version, Some(expected)).map(drop)
                },
            )?;
            Ok(true)
        })
    }

    pub(crate) fn gc2_review_installed_payments_v3(&self, tip: BlockHash, version: u64) -> io::Result<()> {
        let profile = self.native_redemption_params_v33.isolated_gc2_profile().ok_or(ErrorKind::Unsupported)?;
        self.gc2_checked_history_read_v1(|| {
            let native = self.palw_certificate_state_v1(tip, None)?;
            let state = native.state();
            let root = self.palw_committed_root_v1(state);
            let capture = |reviewed| {
                let stores = self.virtual_stores.try_read().ok_or(ErrorKind::WouldBlock)?;
                let published = self.gc2_recovery_row_locked_v3(tip, version, reviewed)?;
                let view = stores.state.get().map_err(reader_store_io_error)?;
                published.check_view(profile, &view).map_err(reader_store_io_error)?;
                if self.gc2_virtual_ledger_tip_store_v1(&view).map_err(reader_store_io_error)? != tip
                    || root != published.base.parent_palw_commitment
                {
                    return Err(io::Error::new(ErrorKind::InvalidData, "recovery native payment point differs from installed ledger"));
                }
                Ok((published, view, stores.utxo_set.clone_with_new_cache(CachePolicy::Empty)))
            };

            // Do not hold a virtual reader across replay of retained originals.
            // A concurrent publication invalidates even a negative observation.
            let (reviewed, view, cash) = capture(None)?;
            let checked = self
                .check_selected_payouts_v1(tip, Some(state), &cash, &view)
                .and_then(|()| self.check_court_custody_v1(state, &cash, Some(&view)))
                .and_then(|_| self.check_restored_custody_v1(state, &cash, Some(&view)));
            self.check_palw_historical_state_v1(&native)?;
            self.gc2_clean_generation_v1(profile, version)?;
            capture(Some(reviewed))?;
            checked
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::stores::gc2_ledger::Gc2VirtualSidecarV1;

    #[test]
    fn a_retired_processor_cannot_confirm_an_initial_recovery_publication() {
        use crate::consensus::test_consensus::TestConsensus;
        use kaspa_consensus_core::config::{ConfigBuilder, params::MAINNET_PARAMS};
        let config = ConfigBuilder::new(MAINNET_PARAMS).skip_proof_of_work().build();
        let consensus = TestConsensus::new(&config);
        let handles = consensus.init();
        let processor = consensus.virtual_processor().clone();
        consensus.shutdown(handles);
        // Even with a retained processor handle, exit takes precedence
        // over any attempt to inspect or publish an installed sidecar.
        let result = processor.gc2_recovery_publication_v3(config.params.genesis.hash, 1, None);
        assert_eq!(result.unwrap_err().kind(), ErrorKind::Interrupted);
    }

    #[test]
    fn cold_payment_edges_resume_separately_and_reject_a_changed_pruning_point() {
        use super::super::super::gc2_ancestry_v1::{Gc2RouteContinuationV1, resume_route};
        use kaspa_consensus_core::api::ChainHistoryScopeV1;
        let h = BlockHash::from_u64_word;
        let scope = ChainHistoryScopeV1 { import_epoch: 1, pruning_point: h(2) };
        let slice = |scope, progress| io::Error::new(ErrorKind::WouldBlock, Gc2RouteContinuationV1 { scope, progress });
        let mut edges = Vec::new();
        // Progress is local to one edge. A second payment starts at a
        // smaller cursor and must never repeat an already observed row.
        for (block, first) in [(h(3), 20), (h(4), 1)] {
            let mut attempts = [Err(slice(scope, first)), Err(slice(scope, first + 1)), Ok(block)].into_iter();
            edges.push(resume_route(scope, || Ok(()), || attempts.next().unwrap()).unwrap());
        }
        assert_eq!(edges, [h(3), h(4)]);
        let moved = ChainHistoryScopeV1 { pruning_point: h(9), ..scope };
        let mut attempts = [Err(slice(scope, 1)), Err(slice(moved, 2)), Ok(h(5))].into_iter();
        assert!(resume_route(scope, || Ok(()), || attempts.next().unwrap()).is_err());
        assert_eq!(attempts.len(), 1);
    }

    #[test]
    fn installed_recovery_requires_the_exact_virtual_binding_even_at_the_same_tip() {
        let h = BlockHash::from_u64_word;
        let base = Gc2VirtualSidecarV1 {
            version: 1,
            protocol_profile: h(1),
            network: h(2),
            genesis: h(3),
            ledger_tip: h(4),
            secure_head: h(5),
            parent_palw_commitment: h(6),
            parent_utxo_commitment: h(7),
            parent_evm_commitment: h(8),
            effective_order: h(9),
            virtual_binding: h(10),
            certified_index: h(11),
            generation: 1,
        };
        let publication = |base| Gc2VirtualPublication::from(Gc2VirtualSidecarV2 { base, confirmed_head: h(12) });
        let active = publication(base);
        let reviewed = same_installation(7, 7, active, Some(active), h(4), None).unwrap();
        assert_eq!(reviewed.confirmed_head, h(12));
        same_installation(7, 7, active, Some(active), h(4), Some(reviewed)).unwrap();
        let legacy = Gc2VirtualPublication::from(base);
        assert_eq!(same_installation(7, 7, legacy, Some(legacy), h(4), None).unwrap_err().kind(), ErrorKind::InvalidData);
        for (generation, stored, tip) in [
            (8, Some(active), h(4)),
            (7, None, h(4)),
            (7, Some(active), h(8)),
            (7, Some(base.into()), h(4)),
            (7, Some(Gc2VirtualSidecarV2 { base, confirmed_head: h(13) }.into()), h(4)),
            (7, Some(publication(Gc2VirtualSidecarV1 { secure_head: h(15), ..base })), h(4)),
            (7, Some(publication(Gc2VirtualSidecarV1 { effective_order: h(16), ..base })), h(4)),
            (7, Some(publication(Gc2VirtualSidecarV1 { certified_index: h(17), ..base })), h(4)),
            (7, Some(publication(Gc2VirtualSidecarV1 { virtual_binding: h(14), ..base })), h(4)),
            (7, Some(publication(Gc2VirtualSidecarV1 { parent_utxo_commitment: h(13), ..base })), h(4)),
            (7, Some(publication(Gc2VirtualSidecarV1 { parent_palw_commitment: h(18), ..base })), h(4)),
        ] {
            assert_eq!(same_installation(7, generation, active, stored, tip, None).unwrap_err().kind(), ErrorKind::WouldBlock);
            if let Some(current) = stored {
                // Both readers can now agree with each other but differ from the prior review.
                assert_eq!(
                    same_installation(7, generation, current, stored, tip, Some(reviewed)).unwrap_err().kind(),
                    ErrorKind::WouldBlock
                );
            }
        }
    }
}
