//! The snapshot offered for IBD is not a moving waiver for carrier checks.
//! Local cold restore must still open events between the audited predecessor
//! and the served point. A pre-activation chain may have an older floor.
use super::super::{gc2_ancestry_v1::resume_route, palw_historical_state_v1::PalwHistoricalViewV1};
use super::*;
use crate::model::stores::pruning::PruningStoreReader;

type Point = (BlockHash, u64, u64); // ID, DAA, blue

pub(in super::super) struct CarrierFloorV1 {
    pub point: Point,
    capture: Option<PalwHistoricalViewV1>,
    limit: u32,
    remaining: u32,
}

fn boundary(served: Point, origin: Point, mut selected: impl FnMut(BlockHash, BlockHash) -> io::Result<bool>) -> io::Result<Point> {
    if served.0 == origin.0 {
        if served != origin {
            return Err(invalid("carrier floor clock differs from audited origin"));
        }
        return Ok(origin);
    }
    if served.2 == origin.2 || (served.2 < origin.2 && served.1 > origin.1) || (served.2 > origin.2 && served.1 < origin.1) {
        return Err(invalid("carrier floor is inconsistent with the adoption clock"));
    }
    if served.2 < origin.2 {
        // Preserve the original pre-activation checks. No descendant or
        // adoption is inferred here. The origin need not yet be present.
        return Ok(served);
    }
    if !selected(origin.0, served.0)? {
        return Err(invalid("served carrier history leaves the adopted branch"));
    }
    Ok(origin)
}

fn check_physical(
    completed: BlockHash,
    floor: BlockHash,
    mut ancestor: impl FnMut(BlockHash, BlockHash) -> io::Result<bool>,
) -> io::Result<()> {
    if completed != floor && !ancestor(completed, floor)? {
        return Err(super::super::palw_historical_state_v1::missing_history_v1("carrier floor precedes physical retention"));
    }
    Ok(())
}

impl CarrierFloorV1 {
    pub(in super::super) fn check(&self, vp: &VirtualStateProcessor) -> io::Result<()> {
        if vp.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
            return Err(ErrorKind::Interrupted.into());
        }
        if let Some(view) = &self.capture {
            // Never extend a pinned window during a long cold scan. The
            // pruned-import preflight separately mandates a window for v2.
            if !crate::consensus::factory::inspecting_stopped_gc2_owner(&vp.db) {
                crate::model::stores::gc2_bootstrap::freshness::ready(&vp.native_redemption_params_v33, false)?;
            }
            vp.check_palw_historical_capture_v1(view)?;
        }
        Ok(())
    }

    // Startup/import is synchronous. Yield at the same parent budget as the
    // route reader, retaining only the in-flight event and clock cursors.
    fn charge(&mut self, block: BlockHash, next_page: impl FnOnce(&Self) -> io::Result<()>) -> io::Result<()> {
        if block == self.point.0 {
            return Err(invalid("carrier walk passed the authenticated boundary"));
        }
        if self.remaining == 0 {
            next_page(self)?;
            self.remaining = self.limit;
        }
        self.remaining -= 1;
        Ok(())
    }

    // GC2 debit replay needs the same authenticated link as the parent
    // walk. Keep its page budget and pinned checks, without re-opening the
    // whole accepted order and sidecar a second time for the same edge.
    pub(in super::super) fn accepted_link(&mut self, vp: &VirtualStateProcessor, block: BlockHash) -> io::Result<Gc2AcceptedLink> {
        self.charge(block, |floor| {
            std::thread::yield_now();
            floor.check(vp)
        })?;
        let header = vp.headers_store.get_header(block).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, block)?;
        vp.gc2_accepted_link_inner_checked_v1(block)
    }

    pub(in super::super) fn parent(&mut self, vp: &VirtualStateProcessor, block: BlockHash) -> io::Result<BlockHash> {
        self.charge(block, |floor| {
            std::thread::yield_now();
            floor.check(vp)
        })?;
        vp.gc2_security_parent_inner_checked_v1(block)
    }
}

impl VirtualStateProcessor {
    pub(in super::super) fn carrier_floor_v1(&self) -> io::Result<CarrierFloorV1> {
        let profile = self.native_redemption_params_v33.isolated_gc2_profile();
        let capture = profile.map(|_| self.palw_historical_view_capture_v1()).transpose()?;
        let (served, completed) = {
            let store = self.pruning_point_store.try_read().ok_or_else(|| pending("carrier pruning point changing"))?;
            let served = store.pruning_point().map_err(reader_store_io_error)?;
            let completed = profile.map(|_| store.retention_checkpoint().map_err(reader_store_io_error)).transpose()?;
            (served, completed)
        };
        let header = self.headers_store.get_header(served).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, served)?;
        let served_point = (served, header.daa_score, header.blue_score);
        let mut floor = CarrierFloorV1 { point: served_point, capture, limit: u32::MAX, remaining: u32::MAX };
        if let (Some(profile), Some(view), Some(completed)) = (profile, capture, completed) {
            floor.check(self)?;
            view.check_minimal_activation_import_point_v1(served)?;
            let scope = view.chain_history_scope_v1();
            if scope.pruning_point != served {
                return Err(pending(super::super::palw_historical_state_v1::HistoryGenerationChanged));
            }
            let manifest = profile.manifest();
            floor.limit = manifest.history.max_parent_reads;
            if floor.limit == 0 {
                return Err(invalid("zero carrier history read budget"));
            }
            floor.remaining = floor.limit;
            let pin = manifest.bootstrap;
            let origin = (pin.block, pin.daa_score, pin.blue_score);
            if served_point.2 >= origin.2 {
                let adopted = self.gc2_verified_bootstrap_v1(profile)?;
                let h = self.headers_store.get_header(pin.block).map_err(reader_store_io_error)?;
                check_history_header_v1(&h, pin.block)?;
                // Exactly imported predecessors can lack their own delta
                // after snapshot rotation. The audited inverse opening is
                // usable only at this exact ID and cannot mask a conflicting row.
                if (h.daa_score, h.blue_score) != (pin.daa_score, pin.blue_score)
                    || h.utxo_commitment != pin.utxo_state
                    || h.evm_commitment_root != pin.evm_state
                    || self.gc2_palw_inner_root_checked_v1(pin.block)? != adopted.inner_root_v1()
                {
                    return Err(invalid("carrier history origin differs from adoption"));
                }
            }
            let point = boundary(served_point, origin, |low, high| {
                let route = resume_route(scope, || floor.check(self), || self.gc2_route_captured_v1(profile, low, high, false, view))?;
                Ok(route.distance.is_some_and(|n| n > 0))
            })?;
            // The completed physical cut cannot be rolled back by choosing
            // an older logical point. In particular an exact import of A
            // does not recreate history before A.
            check_physical(completed, point.0, |low, high| {
                self.reachability_service.try_is_chain_ancestor_of(low, high).map_err(reachability_error)
            })?;
            floor.point = point;
            floor.check(self)?;
        }
        Ok(floor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carrier_floor_rejects_lost_prefix_and_stops_before_changing_a_budget_page() {
        let h = BlockHash::from_u64_word;
        assert!(check_physical(h(3), h(3), |_, _| panic!("imported origin has no parent delta")).is_ok());
        assert!(check_physical(h(3), h(2), |_, _| Ok(false)).is_err());
        assert!(check_physical(h(2), h(3), |_, _| Err(pending("missing reachability"))).is_err());
        assert!(check_physical(h(2), h(3), |a, b| Ok(a == h(2) && b == h(3))).is_ok());
        for limit in [1, 7, 32] {
            let mut floor = CarrierFloorV1 { point: (h(1), 1, 1), capture: None, limit, remaining: limit };
            let mut pages = 1;
            for n in 0..(limit * 9) {
                floor
                    .charge(h(2 + u64::from(n)), |_| {
                        pages += 1;
                        Ok(())
                    })
                    .unwrap();
                assert_eq!(pages, 1 + n / limit);
            }
            assert_eq!(floor.remaining, 0);
            assert!(floor.charge(h(80), |_| Err(pending("epoch changed"))).is_err());
            assert_eq!(floor.remaining, 0);
            assert!(floor.charge(h(1), |_| panic!("read below floor")).is_err());
        }
    }

    #[test]
    fn carrier_floor_preserves_older_service_and_reopens_post_adoption_events_across_gc_cycles() {
        let h = BlockHash::from_u64_word;
        let origin = (h(4), 8, 10);
        let older = (h(3), 8, 9);
        assert_eq!(boundary(older, origin, |_, _| panic!("requires future adoption")).unwrap(), older);
        assert_eq!(boundary(origin, origin, |_, _| panic!("requires imported parent delta")).unwrap(), origin);
        for tip in [(h(5), 8, 11), (h(6), 11, 18), (h(7), 19, 91)] {
            let floor = boundary(tip, origin, |a, b| Ok(a == origin.0 && b == tip.0)).unwrap();
            assert_eq!(floor, origin);
            assert!(tip.2 > floor.2);
            assert!(boundary(tip, origin, |_, _| Ok(false)).is_err());
            assert_eq!(boundary(tip, origin, |_, _| Err(pending("missing edge"))).unwrap_err().kind(), ErrorKind::WouldBlock);
        }
        for bad in [(h(8), 8, 10), (h(4), 7, 10), (h(2), 9, 8), (h(9), 7, 11)] {
            assert!(boundary(bad, origin, |_, _| Ok(true)).is_err());
        }
    }
}
