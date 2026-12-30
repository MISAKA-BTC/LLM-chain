//! Reopen a charged request against the selected Original and each recorded
//! supplier turn. Neither a direct deposit nor an ordinary PANEL request
//! created these retained obligations.
use super::*;
mod archive;
use crate::{
    block::Block,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_tb1::{
        panel_material::{OriginalMaterial, PublicOpening, REPLY_TAG, retained_request_marker},
        qf1_original_carrier::qf1_marker,
    },
};

fn request(
    claim: Hash64,
    at: Observed,
    packet: &[u8],
    mut check: impl FnMut(Hash64, PublicOpening) -> io::Result<(Observed, u64)>,
) -> io::Result<usize> {
    let positions = PublicOpening::read_retained_batch(claim, packet).ok_or_else(invalid)?;
    let mut end = None;
    for &pos in &positions {
        let (requested, deadline) = check(pos.key(claim), pos)?;
        // The native writer assigns one exclusive end to this whole batch.
        // Do not recompute it using today's queue or available slack.
        if requested != at || deadline <= at.daa || end.replace(deadline).is_some_and(|old| old != deadline) {
            return Err(invalid());
        }
    }
    Ok(positions.len())
}

fn check_request_marker(
    state: &State,
    selected: &Selected,
    at: Observed,
    chain: [u8; 64],
    body: &Block,
    packet: &[u8],
) -> io::Result<()> {
    let end = state.qf1_deadlines(selected.claim).and_then(|c| c.hard_until.checked_add(1)).ok_or_else(invalid)?;
    let marker = retained_request_marker(chain, selected.claim, selected.original.block, end, packet).ok_or_else(invalid)?;
    if at.block != body.hash() || qf1_marker(body) != Some(marker) {
        return Err(invalid());
    }
    Ok(())
}

impl State {
    /// The full attempt and original slot remain in the authenticated
    /// source after the body is released. Never consult the current slot.
    pub fn gc2_post_custody_reference_v3(&self, row: &Selected) -> io::Result<Moe2AwardReference> {
        let source = self.gc2_original_source(row.claim)?.ok_or_else(invalid)?;
        if source.subject.original_id != row.claim
            || source.original_block != row.original.block
            || source.subject.work_key != row.work
            || source.reservation != row.reservation
            || self.qf1_material_required_at_tip(row.claim)?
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
        check_request_marker(state, selected, at, chain, body, packet)?;
        self.post_custody_request(selected.claim, at, packet)
    }

    fn post_custody_request(&self, claim: Hash64, at: Observed, packet: &[u8]) -> io::Result<usize> {
        request(claim, at, packet, |actor, _| {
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
        check_request_marker(state, selected, at, chain, body, packet)?;
        request(claim, at, packet, |actor, pos| {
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
    fn post_custody_payment_requires_the_exact_request_generation_and_each_paid_coordinate() {
        let h = Hash64::from_u64_word;
        let claim = h(2);
        let at = Observed { block: h(3), daa: 7, ms: 100 };
        let other = Observed { block: h(4), ..at };
        let pair = [1, 2].map(|index| PublicOpening { tree: TreeKind::Trace, index, tile: None });
        let bytes = PublicOpening::retained_batch(claim, &pair).unwrap();
        let check = |account: &court::MaterialAccount| account.post_custody_request(claim, at, &bytes);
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
        assert!(account.post_custody_request(h(8), at, &bytes).is_err());
        assert!(account.post_custody_request(claim, other, &bytes).is_err());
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
                request(claim, at, bytes, |key, p| {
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
            assert!(request(claim, at, &packet, |_, _| Ok((at, at.daa))).is_err());
        }
    }
}
