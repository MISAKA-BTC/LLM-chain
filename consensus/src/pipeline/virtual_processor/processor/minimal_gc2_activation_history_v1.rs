//! Reauthenticate staged public and isolated activations from the same native
//! accepted links and retained post-roots used by ordinary GC2 history. This
//! storage-only check never enters state replay, obtains a historical owner,
//! acquires virtual state again, or treats an incomplete import as stable.
use super::*;
use crate::consensus::reader_store_io_error;
use kaspa_consensus_core::{
    palw_native_resource_v1::NativeCoverageV1,
    palw_state_v2::gc2_protocol_profile::MinimalContract,
    palw_state_v2::{PalwChainStateV2, PalwStateV2Error},
};
use std::io;

fn invalid(why: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

/// Restore can run before the resolver worker exists. Drive only a completed
/// authenticated slice with strictly advancing progress. Every other pending
/// condition is returned unchanged, including missing history, quota and a
/// changed import capture. Memory remains the single existing native route.
fn drive_activation_slices_v1<T>(
    mut read: impl FnMut() -> io::Result<T>, mut exiting: impl FnMut() -> bool,
) -> io::Result<T> {
    let mut progress = None;
    loop {
        if exiting() { return Err(io::Error::new(io::ErrorKind::Interrupted, "MinimalGC2 restore is shutting down")); }
        match read() {
            Err(error) => {
                let next = error.get_ref().and_then(|source| source.downcast_ref::<super::gc2_ancestry_v1::Gc2RouteContinuationV1>())
                    .filter(|_| error.kind() == io::ErrorKind::WouldBlock).map(|slice| slice.progress);
                let Some(next) = next else { return Err(error) };
                if progress.is_some_and(|old| next <= old) {
                    return Err(io::Error::new(io::ErrorKind::WouldBlock, "MinimalGC2 native route continuation lost its advancing cursor"));
                }
                progress = Some(next);
                std::thread::yield_now();
            }
            result => return result,
        }
    }
}

impl VirtualStateProcessor {
    /// Checkpoints/cold restore/import already own or check their exact native
    /// point/session. Capture that same import epoch and pruning point around
    /// a bounded, resumable accepted-link walk. A pending slice is never proof.
    pub(crate) fn check_minimal_gc2_activation_history_v1(&self, state: &PalwChainStateV2) -> io::Result<()> {
        self.minimal_gc2_activation_history_in_capture_v1(state, false)
    }

    /// Only startup/import lifecycle callers may synchronously drive the same
    /// native continuation before their resolver is available. Normal reader,
    /// cache and template APIs use the one-slice entry above.
    pub(crate) fn restore_minimal_gc2_activation_history_v1(&self, state: &PalwChainStateV2) -> io::Result<()> {
        let params = &self.native_redemption_params_v33;
        let listing = state.last_point().filter(|tip| tip.block != params.genesis.hash)
            .and_then(|tip| params.listing_contract_at(tip.daa_score));
        state.check_listing_contract_v1(listing).map_err(|_| invalid("missing or foreign T13 market supply"))?;
        state.check_cycle_intake_history(params)?;
        state.check_permanent_lp_history(&self.native_redemption_params_v33)?;
        state.check_retired_pool_history(&self.native_redemption_params_v33)?;
        self.minimal_gc2_activation_history_in_capture_v1(state, true)
    }

    /// A pre-P2 opening belongs to the legacy selected chain. If the caller
    /// is already on P2, first authenticate the GC2 suffix up to its named
    /// adoption parent. Never infer GC2 ancestry from GHOSTDAG reachability.
    fn check_public_court_history_v1(&self, state: &PalwChainStateV2, restore: bool) -> io::Result<()> {
        use super::gc2_history_checked_v1::{check_history_header_v1, reachability_error};
        let params = &self.native_redemption_params_v33;
        state.check_public_court(params.palw_public_court).map_err(invalid)?;
        let Some(stage) = state.gc2_public_court()? else { return Ok(()) };
        let tip = state.last_point().ok_or_else(|| invalid("public Court checkpoint has no native point"))?;
        let a = stage.adoption_anchor;
        let view = self.palw_historical_view_capture_v1()?;
        view.check_minimal_activation_import_point_v1(tip.block)?;
        let result = (|| {
            let root = state.state_root();
            let read = |block| {
                let header = self.headers_store.get_header(block).map_err(reader_store_io_error)?;
                check_history_header_v1(&header, block)?;
                Ok::<_, io::Error>(header)
            };
            let top = read(tip.block)?;
            if (top.daa_score, top.blue_score) != (tip.daa_score, tip.blue_score)
                || self.gc2_palw_inner_root_checked_v1(tip.block)? != root
            {
                return Err(invalid("public Court checkpoint or anchor does not match retained native history"));
            }
            let legacy_tip = if let Some(profile) = params.isolated_gc2_profile_at(tip.daa_score) {
                let edge = profile.public_activation().and_then(|p| p.adoption_v2)
                    .ok_or_else(|| invalid("staged Court requires a public P2 V2 edge"))?.adoption_parent;
                let header = read(edge.block)?;
                let walk = || self.gc2_route_captured_v1(profile, edge.block, tip.block, false, view);
                let route = if restore { drive_activation_slices_v1(walk, || self.is_consensus_exiting.load(Ordering::Acquire))? }
                    else { walk()? };
                if !route.distance.is_some_and(|n| n > 0)
                    || (header.daa_score, header.blue_score) != (edge.daa_score, edge.blue_score)
                    || self.gc2_palw_inner_root_checked_v1(edge.block)? != edge.palw_state
                {
                    return Err(invalid("staged P2 predecessor is outside accepted history"));
                }
                edge.block
            } else { tip.block };
            // The predecessor DBs checked the exact Court edge up to B.
            // Only a pruned import that can join its legacy suffix to B may
            // use that opening. The P2 suffix above still needs every link.
            let scope = view.chain_history_scope_v1();
            if scope.import_epoch != 0
                && let Some(profile) = params.isolated_gc2_profile().filter(|p| p.public_activation().is_some())
            {
                let b = profile.manifest().bootstrap;
                if read(scope.pruning_point)?.blue_score >= b.blue_score && tip.blue_score >= b.blue_score {
                    let proof = self.gc2_verified_bootstrap_v1(profile)?;
                    let header = read(b.block)?;
                    if !proof.includes_court_v1(&stage)
                        || (header.daa_score, header.blue_score) != (b.daa_score, b.blue_score)
                        || self.gc2_palw_inner_root_checked_v1(b.block)? != proof.inner_root_v1()
                        || !self.gc2_is_chain_ancestor_inner_checked_v1(b.block, legacy_tip)?
                    {
                        return Err(invalid("public Court history does not join the locally audited GC2 bootstrap"));
                    }
                    return Ok(());
                }
            }
            let parent = read(a.block)?;
            if (parent.daa_score, parent.blue_score) != (a.daa_score, a.blue_score)
                || self.gc2_palw_inner_root_checked_v1(a.block)? != a.palw_state
            {
                return Err(invalid("public Court anchor does not match retained native history"));
            }
            let successor = self.reachability_service.try_selected_child(legacy_tip, a.block).map_err(reachability_error)?;
            let child = read(successor)?;
            stage.check_child_daa(child.daa_score)?;
            if self.gc2_security_parent_inner_checked_v1(successor)? != a.block || child.blue_score <= a.blue_score
                || self.gc2_palw_inner_root_checked_v1(tip.block)? != root
                || self.gc2_palw_inner_root_checked_v1(a.block)? != a.palw_state
            {
                return Err(invalid("public Court selected child or retained root changed"));
            }
            // The T12 predecessor uses a flat parent commitment. Refuse an
            // unsupported commitment form rather than accepting an inner hash
            // as an opening for a different historical rule.
            kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::palw_verify_committed_leaf_v2(
                params, &child.palw_state_root,
                &kaspa_consensus_core::palw_fork_choice_commitment_v1::PalwForkChoicePointV1 {
                    block: a.block, daa_score: a.daa_score, blue_score: a.blue_score,
                }, &[], &a.palw_state,
            ).map_err(|_| invalid("public Court child does not authenticate its parent root"))?;
            Ok(())
        })();
        self.check_palw_historical_capture_v1(&view)?;
        result
    }

    fn minimal_gc2_activation_history_in_capture_v1(&self, state: &PalwChainStateV2, restore: bool) -> io::Result<()> {
        state.check_genesis_work_history(&self.native_redemption_params_v33)?;
        self.check_public_court_history_v1(state, restore)?;
        let configured = self.native_redemption_params_v33.isolated_gc2_profile();
        let retained = state.gc2_minimal_contract().map_err(invalid)?;
        let expected = state.last_point().and_then(|point| configured.and_then(|profile| MinimalContract::at(profile, point.daa_score)));
        if retained.is_none() && expected.is_none() {
            // Old configurations, old blocks and pre-boundary checkpoints do
            // not gain a history lookup or an import requirement. An active
            // configured checkpoint missing its required row is not old data.
            return Ok(());
        }
        state.check_gc2_protocol_profile(configured).map_err(invalid)?;
        let value = retained.ok_or_else(|| invalid("MinimalGC2 active checkpoint is missing its immutable adoption row"))?;
        let profile = configured.ok_or_else(|| invalid("MinimalGC2 checkpoint has no configured base profile"))?;
        let point = state.last_point().ok_or_else(|| invalid("MinimalGC2 checkpoint has no native point"))?;
        let anchor = value.adoption_anchor;
        if MinimalContract::at(profile, point.daa_score) != Some(value)
            || anchor.block == point.block || anchor.daa_score >= value.activation_daa
        { return Err(invalid("MinimalGC2 checkpoint is not after its exact adoption parent")); }
        let view = self.palw_historical_view_capture_v1()?;
        view.check_minimal_activation_import_point_v1(point.block)?;
        let result = (|| {
            let point_root = state.state_root();
            if self.gc2_palw_inner_root_checked_v1(point.block)? != point_root {
                return Err(invalid("MinimalGC2 checkpoint differs from its actual retained native post-state"));
            }
            let anchor_header = self.headers_store.get_header(anchor.block).map_err(reader_store_io_error)?;
            let tip_header = self.headers_store.get_header(point.block).map_err(reader_store_io_error)?;
            for (header, block, daa, blue) in [
                (&anchor_header, anchor.block, anchor.daa_score, anchor.blue_score),
                (&tip_header, point.block, point.daa_score, point.blue_score),
            ] {
                if header.hash != block || kaspa_consensus_core::hashing::header::hash(header) != block
                    || header.daa_score != daa || header.blue_score != blue
                { return Err(invalid("MinimalGC2 native point differs from its actual header")); }
            }
            if self.gc2_palw_inner_root_checked_v1(anchor.block)? != anchor.palw_state {
                return Err(invalid("MinimalGC2 adoption parent differs from its retained native post-root"));
            }
            // This is the existing GC2 route/cache and native reservation. The
            // explicit capture admits only this caller's current import epoch;
            // ordinary route entry points continue to require stable history.
            let route = if restore {
                drive_activation_slices_v1(
                    || self.gc2_route_captured_v1(profile, anchor.block, point.block, false, view),
                    || self.is_consensus_exiting.load(Ordering::Acquire),
                )?
            } else {
                self.gc2_route_captured_v1(profile, anchor.block, point.block, false, view)?
            };
            let proof = route.witness.ok_or_else(|| invalid("MinimalGC2 adoption parent is outside accepted selected history"))?;
            if !route.distance.is_some_and(|distance| distance > 0)
                || proof.tip() != point.block || proof.anchor().block() != anchor.block
                || proof.anchor().profile() != profile.id() || proof.child().parent() != anchor.block
            { return Err(invalid("MinimalGC2 adoption proof changed point or selected successor")); }
            // Reauthenticate the selected successor even when the bounded
            // route is cached. Its ordinary accepted fold verifies the anchor's
            // post-state as the child's parent commitment, not the anchor's
            // own header parent root. No synthetic decoded state is authority.
            let actual_anchor = self.gc2_accepted_link_inner_checked_v1(anchor.block)?;
            let actual_child = self.gc2_accepted_link_inner_checked_v1(proof.child().block())?;
            let child_header = self.headers_store.get_header(actual_child.block()).map_err(reader_store_io_error)?;
            if let MinimalContract::Public(descriptor) = value { descriptor.check_child_daa(child_header.daa_score)?; }
            if child_header.hash != actual_child.block()
                || kaspa_consensus_core::hashing::header::hash(&child_header) != actual_child.block()
                || child_header.daa_score < value.activation_daa || child_header.blue_score <= anchor.blue_score
            {
                return Err(invalid("MinimalGC2 exact adoption successor does not cross its activation fence"));
            }
            if actual_anchor != proof.anchor() || actual_child != proof.child()
                || self.gc2_palw_inner_root_checked_v1(anchor.block)? != anchor.palw_state
                || self.gc2_palw_inner_root_checked_v1(point.block)? != point_root
            { return Err(invalid("MinimalGC2 accepted adoption evidence or native point owner changed during validation")); }
            Ok(())
        })();
        // Check even a failed read so an import generation change remains a
        // retry rather than a corruption verdict against mixed captures.
        self.check_palw_historical_capture_v1(&view)?;
        result
    }

    pub(crate) fn validate_minimal_gc2_activation_history_v1(
        &self, state: &PalwChainStateV2,
    ) -> Result<(), PalwStateV2Error> {
        self.check_minimal_gc2_activation_history_v1(state).map_err(activation_history_error_v1)
    }

    pub(crate) fn validate_minimal_gc2_activation_restore_v1(
        &self, state: &PalwChainStateV2,
    ) -> Result<(), PalwStateV2Error> {
        self.restore_minimal_gc2_activation_history_v1(state).map_err(activation_history_error_v1)
    }
}

fn activation_history_error_v1(why: io::Error) -> PalwStateV2Error {
    if why.kind() == io::ErrorKind::InvalidData {
        PalwStateV2Error::CarriageInconsistent(why.to_string())
    } else {
        PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<PalwChainStateV2>(
            "MinimalGC2 adopted native history", &why.to_string(),
        ))
    }
}

#[cfg(test)]
mod continuation_tests {
    use super::*;
    use super::super::gc2_ancestry_v1::Gc2RouteContinuationV1;

    fn next(progress: u64) -> io::Error {
        io::Error::new(io::ErrorKind::WouldBlock, Gc2RouteContinuationV1 { progress, scope: kaspa_consensus_core::api::ChainHistoryScopeV1 {
            import_epoch: 1, pruning_point: kaspa_consensus_core::Hash64::default(),
        } })
    }

    #[test]
    fn restore_drives_advancing_native_slices_without_a_worker() {
        let mut calls = 0;
        let result = drive_activation_slices_v1(|| {
            calls += 1;
            if calls < 4 { Err(next(calls * 32)) } else { Ok(99) }
        }, || false).unwrap();
        assert_eq!((result, calls), (99, 4));
    }

    #[test]
    fn missing_history_capacity_and_stalled_cursor_are_never_spun_or_accepted() {
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::InvalidData] {
            let mut calls = 0;
            let error = drive_activation_slices_v1::<()>(|| {
                calls += 1;
                Err(io::Error::new(kind, "missing native evidence or local quota"))
            }, || false).unwrap_err();
            assert_eq!((calls, error.kind()), (1, kind));
        }
        let mut calls = 0;
        let error = drive_activation_slices_v1::<()>(|| { calls += 1; Err(next(32)) }, || false).unwrap_err();
        assert_eq!((calls, error.kind()), (2, io::ErrorKind::WouldBlock));
        assert!(error.get_ref().unwrap().downcast_ref::<Gc2RouteContinuationV1>().is_none());
    }

    #[test]
    fn restore_checks_shutdown_between_authenticated_slices() {
        let mut checks = 0;
        let mut reads = 0;
        let error = drive_activation_slices_v1::<()>(|| { reads += 1; Err(next(1)) }, || {
            checks += 1; checks > 1
        }).unwrap_err();
        assert_eq!((reads, checks, error.kind()), (1, 2, io::ErrorKind::Interrupted));
    }
}
