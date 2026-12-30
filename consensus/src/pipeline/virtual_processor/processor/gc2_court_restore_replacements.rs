//! A substitute opening keeps the supplier's original request. Locate
//! its own fee on the selected branch, before joining change outputs
//! across claims. A payment row by itself never establishes delivery.
use super::*;
use kaspa_consensus_core::{
    palw_native_resource_v1::{NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1},
    palw_tb1::panel_material::{PanelMaterialCase, PublicOpening},
};
use std::collections::BTreeMap;

#[path = "gc2_court_restore_replacement_floor.rs"]
mod boundary;

type Key = (Hash64, Hash64);
#[derive(Clone, Copy)]
enum Located {
    // The checkpoint parent can constrain later change. It does not
    // establish the missing incoming spend.
    Archived,
    Selected(Hash64),
}

fn spend_position(found: Option<Located>, retained: bool) -> io::Result<Option<Hash64>> {
    match found {
        Some(Located::Selected(block)) => Ok(Some(block)),
        _ if retained => Err(missing_history_v1("retained replacement lacks its selected deposit edge")),
        Some(Located::Archived) | None => Ok(None),
    }
}

struct Candidate {
    case: PanelMaterialCase,
    position: PublicOpening,
    hard: u64,
    cut: Option<CourtPointV3>,
    retained: bool,
    found: Option<Located>,
    lease: Option<NativeDemandLeaseV1>,
}

#[derive(Default)]
pub(super) struct Pending {
    slots: BTreeMap<Key, Candidate>,
    bounds: Option<(u64, u64)>,
}

impl Pending {
    pub(super) fn include(
        &mut self,
        state: &PalwChainStateV2,
        row: SelectedCourtV3,
        account: &MaterialAccount,
        through: u64,
        retained: bool,
    ) -> io::Result<()> {
        for (&actor, duty) in &account.duties {
            if duty.reply.is_some() {
                continue;
            }
            let Some((case, position)) = state.gc2_replacement_case_v3(row.claim, actor, retained)? else { continue };
            let hard = state.qf1_deadlines(row.claim).ok_or_else(|| invalid("missing replacement clock"))?.hard_until;
            let end = through.min(hard).min(duty.inconclusive.map_or(u64::MAX, |cut| cut.daa));
            let start = case.deadline();
            if start > end {
                if retained {
                    return Err(invalid("retained replacement precedes the original response deadline"));
                }
                continue;
            }
            let bytes = btree_node_envelope_bytes_v1::<Key, Candidate>() as u64;
            let lease = reserve_native_pending_requests_v1(bytes).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
            let std::collections::btree_map::Entry::Vacant(slot) = self.slots.entry((row.claim, actor)) else {
                return Err(invalid("duplicate pending replacement coordinate"));
            };
            let entry = slot.insert(Candidate { case, position, hard, cut: duty.inconclusive, retained, found: None, lease });
            if let Some(held) = &entry.lease {
                held.materialized_v1();
            }
            let (first, last) = self.bounds.unwrap_or((start, end));
            self.bounds = Some((first.min(start), last.max(end)));
        }
        Ok(())
    }
}

// Lock timestamps can tie. Only a strictly earlier selected position
// may have consumed the original placeholder.
fn eligible(
    due: u64,
    hard: u64,
    daa: u64,
    blue: u64,
    cut: Option<CourtPointV3>,
    score: impl FnOnce(Hash64) -> io::Result<u64>,
) -> io::Result<bool> {
    if !(due..=hard).contains(&daa) {
        return Ok(false);
    }
    let Some(cut) = cut else { return Ok(true) };
    Ok(daa < cut.daa || daa == cut.daa && blue < score(cut.block)?)
}

impl VirtualStateProcessor {
    // The selected parent owns the fee row. Open only that block's
    // retained delta and keep its native lease until the comparison.
    pub(in crate::pipeline::virtual_processor) fn gc2_fee_origin_v3(
        &self,
        parent: Hash64,
        block: Hash64,
    ) -> io::Result<kaspa_consensus_core::palw_native_resource_v1::NativeStateDeltaV1> {
        use crate::model::services::reachability::ReachabilityService;
        if self.is_consensus_exiting.load(std::sync::atomic::Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if block != parent
            && !self
                .reachability_service
                .try_is_chain_ancestor_of(block, parent)
                .map_err(|_| missing_history_v1("missing Court fee ancestry"))?
        {
            return Err(invalid("Court fee carrier is not on the candidate parent"));
        }
        self.retained_fee_journal(block)
    }

    pub(super) fn retained_fee_journal(
        &self,
        block: Hash64,
    ) -> io::Result<kaspa_consensus_core::palw_native_resource_v1::NativeStateDeltaV1> {
        let header = self.headers_store.get_header(block).map_err(reader_store_io_error)?;
        check_history_header_v1(&header, block)?;
        let store = self.palw_state_v2_store.try_read().ok_or(io::ErrorKind::WouldBlock)?.clone();
        let (_, delta) = store.delta_of_retained_v1(block).map_err(|error| match error {
            StoreError::KeyNotFound(_) => missing_history_v1("missing selected Court fee journal"),
            other => reader_store_io_error(other),
        })?;
        if (delta.point.block, delta.point.daa_score, delta.point.blue_score) != (block, header.daa_score, header.blue_score) {
            return Err(invalid("Court fee journal and header differ"));
        }
        Ok(delta)
    }
}

impl History<'_> {
    pub(super) fn reopen_replacements(
        &mut self,
        state: &PalwChainStateV2,
        retired: Option<&dyn Fn(TransactionOutpoint) -> io::Result<()>>,
    ) -> io::Result<()> {
        let Pending { mut slots, bounds } = std::mem::take(&mut self.replacements);
        let Some((first, last)) = bounds else {
            self.reopen_resolved_notices(state)?;
            return state.check_gc2_displaced_fees_v3(std::iter::empty(), self.materials.resolved_notices(), retired);
        };
        let floor = self.selected.court_history_floor_v3();
        if first <= floor.1 {
            self.boundary_replacements(state, &mut slots, floor)?;
        }
        // One paged walk shared by all interested coordinates. Only a
        // material payment not yet accounted for needs a delta lookup.
        let mut block = self.tip;
        let mut child: Option<(u64, u64)> = None;
        while floor.1 <= last && block != floor.0 {
            let header = self.vp.headers_store.get_header(block).map_err(reader_store_io_error)?;
            check_history_header_v1(&header, block)?;
            let (daa, blue) = (header.daa_score, header.blue_score);
            if blue <= floor.2 || daa < floor.1 || child.is_some_and(|(d, b)| daa > d || blue >= b) {
                return Err(invalid("replacement search left the pinned selected history"));
            }
            if daa < first {
                break;
            }
            if daa <= last
                && !self.materials.has_turn(block)
                && (state.qf1_material_payment(block).is_some() || state.qf1_material_reference_payment(block).is_some())
            {
                let store = self
                    .vp
                    .palw_state_v2_store
                    .try_read()
                    .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "replacement history changing"))?
                    .clone();
                let (_, delta) = store.delta_of_retained_v1(block).map_err(|error| match error {
                    StoreError::KeyNotFound(_) => missing_history_v1("missing selected replacement journal"),
                    other => reader_store_io_error(other),
                })?;
                if (delta.point.block, delta.point.daa_score, delta.point.blue_score) != (block, daa, blue) {
                    return Err(invalid("replacement journal differs from the selected block"));
                }
                if let Some((claim, actor, record)) = state.gc2_replacement_record_v3(&delta, |c, a| slots.contains_key(&(c, a)))? {
                    let entry = slots.get_mut(&(claim, actor)).ok_or_else(|| invalid("unknown replacement coordinate"))?;
                    let before_cut = eligible(entry.case.deadline(), entry.hard, daa, blue, entry.cut, |id| {
                        self.vp.headers_store.get_blue_score(id).map_err(reader_store_io_error)
                    })?;
                    if entry.found.is_some() || !before_cut {
                        return Err(invalid("duplicate or out-of-window direct replacement"));
                    }
                    let row = state.gc2_selected_court_v3(claim)?.ok_or_else(|| invalid("missing replacement Claim"))?;
                    let source = state.gc2_material_reference_v3(&row)?;
                    let body = self.vp.restored_court_body_v3(state, block)?;
                    check_history_header_v1(&body.header, block)?;
                    let txs = &body.transactions;
                    let (main, auxiliary) = material_transactions(source, txs, false)?;
                    let prefix = entry.position.supplied_packet(claim, record).ok_or_else(|| invalid("invalid replacement record"))?;
                    if !main.payload.starts_with(&prefix) {
                        return Err(invalid("signed replacement differs from the selected record"));
                    }
                    direct::check_packet(state, claim, &entry.case, entry.position, &main.payload, entry.retained)?;
                    let paid = state.qf1_material_payment(block).ok_or_else(|| invalid("missing replacement payment"))?;
                    let main = material::signed_leg(txs, main, paid)?;
                    let extra = state
                        .qf1_material_reference_payment(block)
                        .map(|payment| material::signed_leg(txs, auxiliary, payment))
                        .transpose()?;
                    if self.selected.court_event(block, daa, None)? != blue {
                        return Err(invalid("replacement moved on the selected branch"));
                    }
                    self.materials.remember_as(block, daa, main, extra, material::Purpose::Delivery(claim))?;
                    entry.found = Some(Located::Selected(block));
                }
            }
            child = Some((daa, blue));
            block = self.selected.court_parent(block)?;
        }
        // Bulk release makes an empty slot indistinguishable from an
        // absent coordinate. Never infer either delivery or default.
        let selected = slots.iter().filter_map(|(&(claim, actor), slot)| {
            spend_position(slot.found, slot.retained).transpose().map(|position| position.map(|block| (claim, actor, block)))
        });
        self.reopen_resolved_notices(state)?;
        state.check_gc2_displaced_fees_v3(selected, self.materials.resolved_notices(), retired)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_archived_parent_or_empty_slot_never_selects_replacement_fees() {
        let block = Hash64::from_u64_word(19);
        for status in [None, Some(Located::Archived)] {
            assert_eq!(spend_position(status, false).unwrap(), None);
            assert!(spend_position(status, true).is_err());
        }
        for held in [false, true] {
            assert_eq!(spend_position(Some(Located::Selected(block)), held).unwrap(), Some(block));
        }
    }

    #[test]
    fn replacement_starts_at_the_original_due_and_stops_before_a_tied_lock() {
        let lock = CourtPointV3 { block: Hash64::from_u64_word(9), daa: 11, ms: 20 };
        let before = |daa| eligible(10, 12, daa, 6, Some(lock), |_| panic!("different DAA")).unwrap();
        assert!(!before(9));
        assert!(before(10));
        assert!(!before(12));
        assert!(eligible(10, 12, 12, 8, None, |_| unreachable!()).unwrap());
        assert!(!eligible(10, 12, 13, 9, None, |_| unreachable!()).unwrap());
        for blue in [7, 8, 9] {
            assert_eq!(eligible(10, 12, 11, blue, Some(lock), |_| Ok(8)).unwrap(), blue < 8);
        }
        assert!(eligible(10, 12, 11, 7, Some(lock), |_| Err(io::ErrorKind::WouldBlock.into())).is_err());
    }
}
