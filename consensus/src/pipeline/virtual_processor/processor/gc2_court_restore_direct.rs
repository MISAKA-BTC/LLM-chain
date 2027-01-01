//! Reopen initial direct deposits separately from the supplier's request
//! and answer totals. A direct case pins a block and an exclusive deadline,
//! never a RateClock observation or a supplier service interval.
use super::*;
use kaspa_consensus_core::palw_tb1::panel_material::{MAX_TRACE_PATH_DEPTH, MAX_TRACE_RECORD_BYTES, PanelMaterialCase, PublicOpening};
use std::cmp::Ordering;

type Point = (Hash64, u64, u64);

pub(super) fn side((block, daa, blue): Point, floor: Point, deadline: u64) -> io::Result<Ordering> {
    let order = blue.cmp(&floor.2);
    if daa >= deadline
        || (block == floor.0) != order.is_eq()
        || order.is_eq() && daa != floor.1
        || order.is_lt() && daa > floor.1
        || order.is_gt() && daa < floor.1
    {
        return Err(invalid("direct opening disagrees with its deadline or retained boundary"));
    }
    Ok(order)
}

pub(super) fn check_packet(
    state: &PalwChainStateV2,
    claim: Hash64,
    case: &PanelMaterialCase,
    position: PublicOpening,
    packet: &[u8],
    retained: bool,
) -> io::Result<()> {
    let prefix = position.supplied_packet(claim, &[]).ok_or_else(|| invalid("invalid direct opening coordinate"))?;
    let bytes = packet.strip_prefix(prefix.as_slice()).ok_or_else(|| invalid("direct opening differs from its case"))?;
    if bytes.len() > 2 + MAX_TRACE_RECORD_BYTES + 64 * MAX_TRACE_PATH_DEPTH {
        return Err(invalid("direct opening exceeds the native payload limit"));
    }
    let actor = position.key(claim);
    let descriptor = state.qf1_winner_trace_descriptor(claim).ok_or_else(|| invalid("missing direct opening descriptor"))?;
    let payload = [REPLY_TAG.as_slice(), actor.as_byte_slice(), bytes].concat();
    case.check_public_reply(claim, actor, Some(descriptor), &payload).ok_or_else(|| invalid("invalid direct opening proof"))?;
    if let Some((record, path)) = state.qf1_retained_opening(claim, position) {
        let (size, body) = bytes.split_first_chunk::<2>().ok_or_else(|| invalid("short direct opening"))?;
        if usize::from(u16::from_be_bytes(*size)) != record.len() || body.strip_prefix(record) != Some(path.as_ref()) {
            return Err(invalid("direct opening differs from the retained material"));
        }
    } else if retained {
        return Err(invalid("retained direct opening lost its record or path"));
    }
    Ok(())
}

// A capacity notice is limited to a single retained coordinate. A
// supplied packet has its own proof and marker and is checked separately.
fn capacity_request(claim: Hash64, position: PublicOpening, payload: &[u8]) -> io::Result<bool> {
    let Some(batch) = PublicOpening::read_retained_batch(claim, payload) else { return Ok(false) };
    if batch.as_slice() != [position] {
        return Err(invalid("Court capacity fee names another coordinate"));
    }
    Ok(true)
}

impl History<'_> {
    pub(super) fn capacity_packet(
        &self,
        state: &PalwChainStateV2,
        row: SelectedCourtV3,
        case: &PanelMaterialCase,
        position: PublicOpening,
        body: &Block,
        payload: &[u8],
    ) -> io::Result<()> {
        if capacity_request(row.claim, position, payload)? {
            let chain = self.vp.palw_network_domain_v2().as_bytes();
            state.check_gc2_material_request_marker_v3(&row, case.request_block(), chain, body, payload)
        } else {
            check_packet(state, row.claim, case, position, payload, false)
        }
    }

    pub(super) fn direct_deposits(
        &mut self,
        state: &PalwChainStateV2,
        row: SelectedCourtV3,
        through: u64,
        origin: Option<(Moe2AwardReference, u64)>,
        retained: bool,
    ) -> io::Result<()> {
        let floor = self.selected.court_history_floor_v3();
        let mut reference = origin.map(|(reference, _)| reference);
        state.visit_gc2_non_supplier_fees_v3(row.claim, |case, position, paid, extra, notice| {
            let block = case.request_block();
            let end = case.deadline();
            if block == row.original.block || end <= row.original.daa {
                return Err(invalid("direct opening conflicts with its Original"));
            }
            let body = if origin.is_some() || block == floor.0 {
                self.vp.restored_court_body_v3(state, block)?
            } else if let Some(body) = self.vp.archived_court_body_v3(state, block)? {
                body
            } else {
                // Missing archived bytes never establish a spend. Only a
                // strict upper bound or the actual header permits pruning.
                if end <= floor.1 || notice.is_some_and(|daa| daa < floor.1) {
                    return Ok(());
                }
                let header = self.vp.headers_store.get_header(block).map_err(reader_store_io_error)?;
                check_history_header_v1(&header, block)?;
                if side((block, header.daa_score, header.blue_score), floor, end)?.is_lt() {
                    return Ok(());
                }
                return Err(missing_history_v1("missing selected direct opening body"));
            };
            check_history_header_v1(&body.header, block)?;
            let (daa, blue) = (body.header.daa_score, body.header.blue_score);
            if daa < row.original.daa || daa > through || origin.is_some_and(|(_, first)| blue <= first) {
                return Err(invalid("direct opening outside its Original's history"));
            }
            let order = side((block, daa, blue), floor, end)?;
            if order.is_lt() && origin.is_some() {
                return Err(invalid("direct opening older than its retained Original"));
            }
            let source = match reference {
                Some(source) => source,
                None => *reference.insert(state.gc2_post_custody_reference_v3(&row)?),
            };
            let txs = &body.transactions;
            let (main, auxiliary) = material_transactions(source, txs, false)?;
            if let Some(lodged) = notice {
                // An exhausted request can be a coordinate or an offered
                // opening. Neither installed a part or answered a duty.
                if lodged != daa || extra.is_none() {
                    return Err(invalid("Court capacity fee lacks its original position or reference"));
                }
                self.capacity_packet(state, row, case, position, &body, &main.payload)?;
            } else {
                check_packet(state, row.claim, case, position, &main.payload, retained)?;
            }
            let main = material::signed_leg(txs, main, paid)?;
            let extra = extra.map(|payment| material::signed_leg(txs, auxiliary, payment)).transpose()?;
            match order {
                Ordering::Less => {
                    for leg in std::iter::once(main).chain(extra) {
                        self.materials.archived.remember(leg, block, daa, blue)?;
                    }
                    return Ok(());
                }
                // Its debit belongs to the next child. Do not require an
                // incoming floor delta or invent a schedule observation.
                Ordering::Equal => self.selected.court_floor_endpoint(None)?,
                Ordering::Greater => {
                    if self.selected.court_event(block, daa, None)? != blue {
                        return Err(invalid("direct opening changed its selected position"));
                    }
                }
            }
            if notice.is_some() {
                self.materials.remember(block, daa, main, extra)
            } else {
                self.materials.remember_as(block, daa, main, extra, material::Purpose::Delivery(row.claim))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_notice_keeps_its_single_coordinate_separate_from_an_offered_delivery() {
        use kaspa_consensus_core::palw_qf1::TreeKind;
        let claim = Hash64::from_u64_word(1);
        let first = PublicOpening { tree: TreeKind::Trace, index: 0, tile: None };
        let second = PublicOpening { index: 1, ..first };
        let request = PublicOpening::retained_batch(claim, &[first]).unwrap();
        let batch = PublicOpening::retained_batch(claim, &[first, second]).unwrap();
        assert!(capacity_request(claim, first, &request).unwrap());
        assert!(capacity_request(claim, second, &request).is_err());
        assert!(capacity_request(claim, first, &batch).is_err());
        let supplied = first.supplied_packet(claim, &[0, 1, 5]).unwrap();
        assert!(!capacity_request(claim, first, &supplied).unwrap());
    }

    #[test]
    fn direct_deposit_reopens_the_outgoing_floor_edge_without_moving_the_deadline() {
        let h = Hash64::from_u64_word;
        let floor = (h(4), 70, 100);
        assert_eq!(side((h(3), 70, 99), floor, 71).unwrap(), Ordering::Less);
        assert_eq!(side(floor, floor, 71).unwrap(), Ordering::Equal);
        assert_eq!(side((h(5), 70, 101), floor, 71).unwrap(), Ordering::Greater);
        for changed in [(h(4), 70, 99), (h(3), 70, 100), (h(4), 69, 100), (h(5), 69, 101), (h(5), 71, 101)] {
            assert!(side(changed, floor, 71).is_err());
        }
    }
}
