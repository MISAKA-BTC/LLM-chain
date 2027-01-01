//! A delivery removes the pending capacity notice, never its two fees.
//! Read the delivery's selected journal and the original paid carrier;
//! no search by DAA, amount or guessed supplier is needed.
use super::*;
use kaspa_consensus_core::palw_tb1::panel_material::PublicOpening;

// The regular delivery reader already checked the opening path. A
// journal leaf must be its exact length-prefixed record and actor.
fn signed_record(claim: Hash64, position: PublicOpening, record: &[u8], packet: &[u8]) -> io::Result<()> {
    let matched = if let Some(reply) = packet.strip_prefix(REPLY_TAG) {
        reply.strip_prefix(position.key(claim).as_byte_slice()).is_some_and(|body| body.starts_with(record))
    } else {
        position.supplied_packet(claim, record).is_some_and(|prefix| packet.starts_with(&prefix))
    };
    matched.then_some(()).ok_or_else(|| invalid("capacity resolution differs from its signed opening"))
}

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
            let verify = |position, record: &[u8]| {
                let body = self.vp.restored_court_body_v3(state, block)?;
                check_history_header_v1(&body.header, block)?;
                let (source, main, _) = material_pair(&body.transactions)?;
                if source.claim != claim || state.qf1_material_payment(block).is_none_or(|payment| payment.transaction != main.id()) {
                    return Err(invalid("capacity resolution changed its delivery"));
                }
                signed_record(claim, position, record, &main.payload)
            };
            let Some((case, position, paid, extra, lodged)) = state.gc2_resolved_capacity_record_v3(claim, &delivery, verify)? else {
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
                let prior = pin.state().gc2_selected_court_v3(claim)?.ok_or_else(|| invalid("pinned notice lost its Claim"))?;
                if prior.original != row.original
                    || prior.work != row.work
                    || prior.reservation != row.reservation
                    || pin.state().gc2_material_reference_v3(&prior)? != state.gc2_material_reference_v3(&row)?
                {
                    return Err(invalid("pinned capacity notice changed its Original"));
                }
                if archived {
                    // The pin still excludes both inputs from live custody,
                    // even if no archived change can be reconstructed.
                    self.materials.cleared_archive(block, source)?;
                } else {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_resolution_matches_the_same_signed_leaf_for_supplies_and_replies() {
        use kaspa_consensus_core::palw_qf1::TreeKind;
        let claim = Hash64::from_u64_word(1);
        let pos = PublicOpening { tree: TreeKind::Trace, index: 2, tile: None };
        let record = [0, 1, 5];
        let leaf = [record.as_slice(), &[3; 64]].concat();
        let reply = [REPLY_TAG.as_slice(), pos.key(claim).as_byte_slice(), leaf.as_slice()].concat();
        for packet in [pos.supplied_packet(claim, &leaf).unwrap(), reply] {
            signed_record(claim, pos, &record, &packet).unwrap();
            assert!(signed_record(claim, pos, &[0, 1, 6], &packet).is_err());
            assert!(signed_record(claim, PublicOpening { index: 3, ..pos }, &record, &packet).is_err());
            assert!(signed_record(Hash64::from_u64_word(2), pos, &record, &packet).is_err());
        }
        assert!(signed_record(claim, pos, &record, &PublicOpening::retained_batch(claim, &[pos]).unwrap()).is_err());
    }
}
