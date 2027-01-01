//! Reopen a charged request against the selected Original and each recorded
//! supplier turn. Neither a direct deposit nor an ordinary PANEL request
//! created these retained obligations.
use super::*;
mod archive;
mod prefix;
use crate::{
    block::Block,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_tb1::{
        panel_material::{OriginalMaterial, PublicOpening, REPLY_TAG, retained_request_marker},
        qf1_original_carrier::qf1_marker,
    },
};

// Reopen a recorded opportunity in the coordinate order of the actual
// paid request. A public request may have no attributable turn at all.
// Never rerun the scheduler against today's competing reservations.
fn check_slot(
    requested: u64,
    end: u64,
    remaining: usize,
    interval: u64,
    delay: Option<u64>,
    (assigned, through): (u64, u64),
) -> io::Result<()> {
    let start = crate::palw_state_v2::qf1_terminal_court::supplier_batch_start(end, interval, remaining).ok_or_else(invalid)?;
    if start <= requested
        || start.checked_add(interval).and_then(|n| n.checked_sub(1)) != Some(through)
        || assigned < start
        || delay.map_or(assigned != start, |d| assigned.checked_add(d).is_none_or(|n| n > through))
    {
        return Err(invalid());
    }
    Ok(())
}

fn check_assigned(state: &State, claim: Hash64, requested: u64, deadline: u64, remaining: usize, turn: (u64, u64)) -> io::Result<()> {
    let (interval, _, covered) = state.material_service_terms(claim).ok_or_else(invalid)?;
    let delay = if covered.is_some() {
        Some(state.qf1_supplier_funding(claim).ok_or_else(invalid)?.attribution.inclusion_delay_daa)
    } else {
        None
    };
    check_slot(requested, deadline, remaining, interval, delay, turn)
}

// The native writer emits owner rows in packet order. The GC2 mirror
// visits actors in key order, which need not match the paid batch.
pub(super) fn check_turns(
    state: &State,
    claim: Hash64,
    now: Observed,
    account: &court::MaterialAccount,
    entries: &[Entry],
) -> io::Result<()> {
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    funding::check_calendar(route, claim, account, now.daa)?;
    let mut remaining = account.duties.values().filter(|d| d.requested.block == now.block).count();
    if remaining == 0 {
        return Ok(());
    }
    let prefix = public_key(REQUEST_SUPPLIER, claim);
    let mut end = None;
    for entry in entries {
        let Entry::KernelRouteRow { table: TABLE, key, .. } = entry else { continue };
        let Some(bytes) = key.strip_prefix(prefix.as_slice()) else { continue };
        let actor = Hash64::from_bytes(bytes.try_into().map_err(|_| invalid())?);
        let duty = account.duties.get(&actor).ok_or_else(invalid)?;
        let deadline = duty.deadline_exclusive_daa;
        if duty.requested != now || end.replace(deadline).is_some_and(|old| old != deadline) {
            return Err(invalid());
        }
        let k = [REQUEST_TURN.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
        if let Some(turn) = get::<(u64, u64)>(route, k)? {
            check_assigned(state, claim, now.daa, deadline, remaining, turn)?;
        }
        // Even a coordinate with no attributable opportunity occupies
        // its position. Absence alone does not establish non-delivery.
        remaining = remaining.checked_sub(1).ok_or_else(invalid)?;
    }
    if remaining != 0 {
        return Err(invalid());
    }
    Ok(())
}

fn request(
    state: &State,
    claim: Hash64,
    at: Observed,
    packet: &[u8],
    mut check: impl FnMut(Hash64, PublicOpening) -> io::Result<(Observed, u64)>,
) -> io::Result<usize> {
    let positions = PublicOpening::read_retained_batch(claim, packet).ok_or_else(invalid)?;
    let mut end = None;
    for (i, &pos) in positions.iter().enumerate() {
        let actor = pos.key(claim);
        let (requested, deadline) = check(actor, pos)?;
        if let Some(turn) = state.qf1_material_request_turn(claim, actor) {
            check_assigned(state, claim, at.daa, deadline, positions.len() - i, turn)?;
        }
        // The native writer assigns one exclusive end to this whole batch.
        // Do not recompute it using today's queue or available slack.
        if requested != at || deadline <= at.daa || end.replace(deadline).is_some_and(|old| old != deadline) {
            return Err(invalid());
        }
    }
    Ok(positions.len())
}

impl State {
    /// Reopen the authenticated request at its original hard deadline.
    /// A paid capacity notice may have no booked supplier or observed turn.
    pub fn check_gc2_material_request_marker_v3(
        &self,
        selected: &Selected,
        block: Hash64,
        chain: [u8; 64],
        body: &Block,
        packet: &[u8],
    ) -> io::Result<()> {
        let end = self.qf1_deadlines(selected.claim).and_then(|c| c.hard_until.checked_add(1)).ok_or_else(invalid)?;
        let marker = retained_request_marker(chain, selected.claim, selected.original.block, end, packet).ok_or_else(invalid)?;
        if block != body.hash() || qf1_marker(body) != Some(marker) {
            return Err(invalid());
        }
        Ok(())
    }

    /// The full attempt and original slot remain in the authenticated
    /// source after the body is released. Never consult the current slot.
    pub fn gc2_post_custody_reference_v3(&self, row: &Selected) -> io::Result<Moe2AwardReference> {
        if self.qf1_material_required_at_tip(row.claim)? {
            return Err(invalid());
        }
        self.gc2_material_reference_v3(row)
    }

    /// The same Original identifies a signed material debit before or
    /// after custody. This does not authorize releasing its source.
    pub fn gc2_material_reference_v3(&self, row: &Selected) -> io::Result<Moe2AwardReference> {
        let source = self.gc2_original_source(row.claim)?.ok_or_else(invalid)?;
        if source.subject.original_id != row.claim
            || source.original_block != row.original.block
            || source.subject.work_key != row.work
            || source.reservation != row.reservation
        {
            return Err(invalid());
        }
        Ok(Moe2AwardReference {
            claim: row.claim,
            attempt: crate::palw_gc2::container_attempt_label(source.subject.attempt),
            close: source.work.execution_anchor,
            slot: source.work.exec_slot,
            reservation: row.reservation,
        })
    }
}

impl court::MaterialAccount {
    /// Only the payment body and selected duty survive. The payload cache
    /// is neither a prerequisite to checking a debit nor a new entitlement.
    pub fn check_post_custody_turn_v3(
        &self,
        state: &State,
        selected: &Selected,
        at: Observed,
        chain: [u8; 64],
        body: &Block,
        packet: &[u8],
    ) -> io::Result<usize> {
        if packet.starts_with(REPLY_TAG) {
            self.selected_reply(state, selected.claim, at, body)?;
            return Ok(0);
        }
        state.check_gc2_material_request_marker_v3(selected, at.block, chain, body, packet)?;
        self.post_custody_request(state, selected.claim, at, packet)
    }

    fn post_custody_request(&self, state: &State, claim: Hash64, at: Observed, packet: &[u8]) -> io::Result<usize> {
        request(state, claim, at, packet, |actor, _| {
            let duty = self.duties.get(&actor).ok_or_else(invalid)?;
            Ok((duty.requested, duty.deadline_exclusive_daa))
        })
    }

    pub fn check_retained_request_v3(
        &self,
        state: &State,
        original: &OriginalMaterial,
        selected: &Selected,
        at: Observed,
        chain: [u8; 64],
        body: &Block,
        packet: &[u8],
    ) -> io::Result<usize> {
        let claim = selected.claim;
        let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
        original.request_terms(selected.original.block, claim).ok_or_else(invalid)?;
        state.check_gc2_material_request_marker_v3(selected, at.block, chain, body, packet)?;
        request(state, claim, at, packet, |actor, pos| {
            let duty = self.duties.get(&actor).ok_or_else(invalid)?;
            let case: PanelMaterialCase = get(route, material_key(claim, actor))?.ok_or_else(invalid)?;
            let expected = original
                .case_at(pos, at.block, duty.deadline_exclusive_daa, |i| state.qf1_opened_position(claim, i))
                .ok_or_else(invalid)?;
            if case.request != expected.request
                || case.deadline != expected.deadline
                || case.attempt != expected.attempt
                || case.index != expected.index
                || case.root != expected.root
                || case.count != expected.count
                || case.pending != duty.reply.is_none()
            {
                return Err(invalid());
            }
            Ok((duty.requested, case.deadline))
        })
    }

    fn selected_reply<'a>(
        &self,
        state: &State,
        claim: Hash64,
        at: Observed,
        body: &'a Block,
    ) -> io::Result<(PublicOpening, &'a [u8], &'a [u8])> {
        let (actor, case, _) = state.material_reply_terms(claim, body).ok_or_else(invalid)?;
        let duty = self.duties.get(&actor).ok_or_else(invalid)?;
        let position = case.public_position(claim, actor).ok_or_else(invalid)?;
        if at.block != body.hash()
            || duty.reply != Some(at)
            || duty.requested.block != case.request
            || state.qf1_public_opening_reply_block(claim, position) != Some(at.block)
        {
            return Err(invalid());
        }
        let (record, siblings) = state.qf1_answered_public_opening(claim, body, position).ok_or_else(invalid)?;
        Ok((position, record, siblings))
    }

    pub fn check_retained_reply_v3(&self, state: &State, claim: Hash64, at: Observed, body: &Block) -> io::Result<()> {
        let (position, record, siblings) = self.selected_reply(state, claim, at, body)?;
        let (kept, path) = state.qf1_retained_opening(claim, position).ok_or_else(invalid)?;
        if record != kept || siblings != path.as_ref() {
            return Err(invalid());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_qf1::TreeKind;

    #[test]
    fn selected_supplier_turn_uses_paid_order_and_original_booking_even_with_an_unscheduled_sibling() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        use crate::palw_state_v2::qf1_terminal_court::{
            COVERED_MATERIAL_SERVICE, MATERIAL_SERVICE, MATERIAL_TURN_DUE, SUPPLIER_FUNDING,
        };
        use crate::palw_tb1::material_supplier::{AttributionPolicy, SupplierFunding};
        let h = Hash64::from_u64_word;
        let (claim, first, second) = (h(3), h(9), h(8));
        let now = Observed { block: h(4), daa: 10, ms: 99 };
        let grant = SupplierFunding {
            attribution: AttributionPolicy { from_daa: 1, inclusion_delay_daa: 2, protected_pair_mass: 400, relay_sompi_per_kg: 2 },
            inputs: [7, 8].map(|n| TransactionOutpoint::new(h(n), 0)),
            fees: [7, 4],
            reuse_response_change: true,
        };
        let mut state = State::genesis();
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let covered = (TABLE, public_key(COVERED_MATERIAL_SERVICE, claim));
        route.aux.insert(covered.clone(), borsh::to_vec(&(5u64, 1u64, 0u64)).unwrap());
        route.aux.insert((TABLE, public_key(SUPPLIER_FUNDING, claim)), borsh::to_vec(&grant).unwrap());
        let duty = court::MaterialDuty {
            offence: h(5),
            bond: PalwBondKeyV2(TransactionOutpoint::new(h(6), 0)),
            lot: 3,
            requested: now,
            deadline_exclusive_daa: 21,
            reply: None,
            inconclusive: None,
        };
        let mut account = court::MaterialAccount::default();
        let owners = [first, second].map(|actor| {
            account.duties.insert(actor, duty);
            let key = [REQUEST_SUPPLIER.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
            Entry::KernelRouteRow {
                table: TABLE,
                key,
                old: None,
                new: Some(borsh::to_vec(&(duty.offence, duty.bond, duty.lot)).unwrap()),
            }
        });
        let key = (TABLE, [REQUEST_TURN.as_slice(), claim.as_byte_slice(), first.as_byte_slice()].concat());
        let due = (TABLE, [MATERIAL_TURN_DUE.as_slice(), &13u64.to_be_bytes()].concat());
        route.aux.insert(key.clone(), borsh::to_vec(&(13u64, 15u64)).unwrap());
        route.aux.insert(due.clone(), borsh::to_vec(&(claim, first)).unwrap());
        state.kernel_route = Some(route);
        let check = |s: &State, rows: &[Entry]| check_turns(s, claim, now, &account, rows);
        check(&state, &owners).unwrap();
        assert!(check(&state, &owners[..1]).is_err());
        assert!(check(&state, &[owners[1].clone(), owners[0].clone()]).is_err());
        for wrong in [borsh::to_vec(&(claim, second)).unwrap(), borsh::to_vec(&((claim, first), true)).unwrap()] {
            state.kernel_route.as_mut().unwrap().aux.insert(due.clone(), wrong);
            assert!(check(&state, &owners).is_err());
        }
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.remove(&due);
        route.aux.remove(&covered);
        route.aux.insert((TABLE, public_key(MATERIAL_SERVICE, claim)), borsh::to_vec(&(5u64, 1u64)).unwrap());
        route.aux.insert(key, borsh::to_vec(&(11u64, 15u64)).unwrap());
        check(&state, &owners).unwrap();
    }

    #[test]
    fn paid_batch_cannot_move_the_original_supplier_turn_to_a_sibling_coordinate_or_retry() {
        // The two coordinates own [11, 15] and [16, 20]. A covered
        // assignment can move within its own range with room for inclusion.
        check_slot(10, 21, 2, 5, Some(2), (13, 15)).unwrap();
        check_slot(10, 21, 1, 5, Some(2), (16, 20)).unwrap();
        assert!(check_slot(10, 21, 2, 5, Some(2), (16, 20)).is_err());
        assert!(check_slot(10, 21, 1, 5, Some(2), (15, 20)).is_err());
        assert!(check_slot(10, 21, 2, 5, Some(2), (14, 15)).is_err());
        assert!(check_slot(11, 21, 2, 5, Some(2), (12, 15)).is_err());
        check_slot(10, 21, 2, 5, None, (11, 15)).unwrap();
        assert!(check_slot(10, 21, 2, 5, None, (12, 15)).is_err());
        assert!(check_slot(10, 21, 2, u64::MAX, None, (11, 15)).is_err());
    }

    #[test]
    fn post_custody_payment_requires_the_exact_request_generation_and_each_paid_coordinate() {
        let h = Hash64::from_u64_word;
        let claim = h(2);
        let at = Observed { block: h(3), daa: 7, ms: 100 };
        let other = Observed { block: h(4), ..at };
        let pair = [1, 2].map(|index| PublicOpening { tree: TreeKind::Trace, index, tile: None });
        let bytes = PublicOpening::retained_batch(claim, &pair).unwrap();
        let state = State::genesis();
        let check = |account: &court::MaterialAccount| account.post_custody_request(&state, claim, at, &bytes);
        let duty = court::MaterialDuty {
            offence: h(5),
            bond: PalwBondKeyV2(TransactionOutpoint::new(h(6), 0)),
            lot: 3,
            requested: at,
            deadline_exclusive_daa: 9,
            reply: None,
            inconclusive: Some(Observed { block: h(7), daa: 11, ms: 201 }),
        };
        let mut account = court::MaterialAccount::default();
        account.duties.insert(pair[0].key(claim), duty);
        assert!(check(&account).is_err());
        let second = pair[1].key(claim);
        account.duties.insert(second, court::MaterialDuty { requested: other, ..duty });
        assert!(check(&account).is_err());
        account.duties.insert(second, court::MaterialDuty { deadline_exclusive_daa: 10, ..duty });
        assert!(check(&account).is_err());
        account.duties.insert(second, duty);
        assert_eq!(check(&account).unwrap(), 2);
        assert!(account.post_custody_request(&state, h(8), at, &bytes).is_err());
        assert!(account.post_custody_request(&state, claim, other, &bytes).is_err());
    }

    #[test]
    fn selected_material_batch_requires_every_coordinate_and_one_original_deadline() {
        let h = Hash64::from_u64_word;
        let claim = h(1);
        let at = Observed { block: h(2), daa: 4, ms: 123 };
        let pos = |index| PublicOpening { tree: TreeKind::Trace, index, tile: None };
        for pair in [[pos(1), pos(2)], [pos(1), pos(4)]] {
            let packet = PublicOpening::retained_batch(claim, &pair).unwrap();
            let read = |second: Option<(Observed, u64)>, bytes: &[u8]| {
                request(&State::genesis(), claim, at, bytes, |key, p| {
                    if p == pair[0] && key == pair[0].key(claim) {
                        Ok((at, 8))
                    } else if p == pair[1] && key == pair[1].key(claim) {
                        second.ok_or_else(invalid)
                    } else {
                        Err(invalid())
                    }
                })
            };
            assert_eq!(read(Some((at, 8)), &packet).unwrap(), 2);
            assert!(read(None, &packet).is_err());
            assert!(read(Some((at, 9)), &packet).is_err());
            assert!(read(Some((Observed { block: h(3), ..at }, 8)), &packet).is_err());
            assert!(read(Some((at, 8)), &PublicOpening::retained_batch(claim, &[pos(1), pos(3)]).unwrap()).is_err());
            assert!(read(Some((at, 8)), &PublicOpening::retained_batch(h(7), &pair).unwrap()).is_err());
            assert!(read(Some((at, 8)), &pos(1).supplied_packet(claim, &[0, 1, 7]).unwrap()).is_err());
            assert!(request(&State::genesis(), claim, at, &packet, |_, _| Ok((at, at.daa))).is_err());
        }
    }
}
