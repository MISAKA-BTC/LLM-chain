//! A delivery removes the pending capacity notice, never its two fees.
//! Read the delivery's selected journal and the original paid carrier;
//! no search by DAA, amount or guessed supplier is needed.
use super::*;

impl History<'_> {
    pub(super) fn reopen_resolved_notices(&mut self, state: &PalwChainStateV2) -> io::Result<()> {
        let floor = self.selected.court_history_floor_v3();
        let mut cursor = None;
        while let Some((block, daa, claim)) = self.materials.next_delivery(cursor) {
            cursor = Some(block);
            if block == floor.0 {
                // Any cleared notice necessarily preceded this endpoint.
                // Its incoming receipt is not established by the snapshot.
                continue;
            }
            if self.vp.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let delivery = self.vp.retained_fee_journal(block)?;
            if delivery.point.daa_score != daa || delivery.point.blue_score <= floor.2 {
                return Err(invalid("Court delivery journal changed its selected position"));
            }
            let Some((case, position, paid, extra, lodged)) = state.gc2_resolved_capacity_v3(claim, &delivery)? else {
                continue;
            };
            let row = state.gc2_selected_court_v3(claim)?.ok_or_else(|| invalid("resolved Court notice lost its Claim"))?;
            let source = case.request_block();
            if source == row.original.block || lodged < row.original.daa {
                return Err(invalid("capacity notice precedes its Original"));
            }
            let above =
                after_floor(source, lodged, floor, || self.vp.headers_store.get_blue_score(source).map_err(reader_store_io_error))?;
            let archived = !above && source != floor.0;
            if above {
                let origin = self.vp.retained_fee_journal(source)?;
                state.check_gc2_capacity_origin_v3(claim, &delivery, &origin)?;
                if self.selected.court_event(source, lodged, None)? != origin.point.blue_score {
                    return Err(invalid("capacity notice moved on the selected path"));
                }
            } else {
                // A notice cleared above the floor was still pending at
                // the floor if lodged on or before it.
                let pin = self.court_floor_snapshot()?;
                state.check_gc2_capacity_snapshot_v3(claim, &delivery, pin.state())?;
                if !archived {
                    self.selected.court_floor_endpoint(None)?;
                }
            }
            drop(delivery);
            let body = if archived {
                let Some(body) = self.vp.archived_court_body_v3(state, source)? else { continue };
                body
            } else {
                self.vp.restored_court_body_v3(state, source)?
            };
            check_history_header_v1(&body.header, source)?;
            let blue = body.header.blue_score;
            let side = direct::side((source, lodged, blue), floor, case.deadline())?;
            if body.header.daa_score != lodged || side.is_gt() != above || side.is_lt() != archived {
                return Err(invalid("capacity receipt differs from the selected header"));
            }
            let txs = &body.transactions;
            let (main, reference) = material_transactions(state.gc2_material_reference_v3(&row)?, txs, false)?;
            self.capacity_packet(state, row, &case, position, &body, &main.payload)?;
            let main = material::signed_leg(txs, main, paid)?;
            let reference = material::signed_leg(txs, reference, extra)?;
            if archived {
                for leg in [main, reference] {
                    self.materials.archived.remember(leg, source, lodged, blue)?;
                }
            } else {
                self.materials.remember_as(source, lodged, main, Some(reference), material::Purpose::ResolvedNotice(claim))?;
            }
        }
        Ok(())
    }
}
