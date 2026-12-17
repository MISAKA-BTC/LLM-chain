//! The normal funded Original and single-seat G14 fold these receipts only
//! after the selected transaction group passed native validation.
use super::*;
use crate::palw_state_v2::{
    PalwChainStateV2,
    gc2_original_receipt::{read_opening, read_source},
    gc2_shared_calendar::PendingFunding,
};

fn owner(r: &PalwKernelRouteStateV1, slot: Hash64) -> io::Result<Option<Hash64>> {
    let Some((id, true)) = plan2::slot_reservation(r, slot)? else { return Ok(None) };
    Ok(events::event_service_status(r, id)?.is_some().then_some(id))
}
pub(in crate::palw_state_v2) fn conditional_claim_available(r: &PalwKernelRouteStateV1, id: Hash64, service: u8) -> io::Result<bool> {
    let Some(c) = events::get(r, id)? else { return Ok(false) };
    Ok(c.live()
        && match service {
            7 => c.blocks[0] == Hash64::default(),
            8 => c.blocks[0] != Hash64::default() && c.blocks[1] == Hash64::default(),
            _ => false,
        })
}
pub(in crate::palw_state_v2) fn record(
    b: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    slot: Hash64,
    claim: Hash64,
    deadline: u64,
    g14: bool,
) -> Result<(), PalwStateV2Error> {
    let r = route(b)?;
    let Some(id) = owner(r, slot).map_err(transition_error)? else { return Ok(()) };
    if g14 && b.state.gc2_conditional_g14_id(claim).map_err(transition_error)? != Some(id) {
        // Accepted Originals preceding this reservation keep their existing Panel duty.
        return Ok(());
    }
    let mut c = events::get(r, id).map_err(transition_error)?.ok_or_else(stale)?;
    if !c.live() {
        return Err(stale());
    }
    let pending = plan2::read_pending(r, id).map_err(transition_error)?.ok_or_else(stale)?;
    if deadline < pending.grant.round.deadline_exclusive_daa
        || pending.grant.round.slot != slot
        || !b.extras.gc2_claim_quota.as_ref().is_some_and(|p| p.id == id && p.claim == claim && p.block == point.block && p.g14 == g14)
    {
        return Err(stale());
    }
    record_pair(&mut c, claim, point.block, g14)?;
    events::put(b, id, &c)
}
pub(super) fn record_pair(c: &mut events::Cursor, claim: Hash64, block: Hash64, g14: bool) -> Result<(), PalwStateV2Error> {
    let n = usize::from(g14);
    if !c.live()
        || claim == Hash64::default()
        || block == Hash64::default()
        || c.blocks[n] != Hash64::default()
        || g14 && (c.claim != claim || c.blocks[0] == Hash64::default() || c.blocks[0] == block)
    {
        return Err(stale());
    }
    c.claim = claim;
    c.blocks[n] = block;
    Ok(())
}
pub(in crate::palw_state_v2) fn completed_claim(r: &PalwKernelRouteStateV1, id: Hash64) -> io::Result<Option<Hash64>> {
    Ok(events::get(r, id)?.and_then(|c| (!c.blocks.contains(&Hash64::default())).then_some(c.claim)))
}
pub(super) fn validate(r: &PalwKernelRouteStateV1, c: &events::Cursor, p: &PendingFunding) -> io::Result<()> {
    validate_pair(r, c.claim, c.blocks, p.grant.round.slot, p.grant.round.deadline_exclusive_daa)
}
pub(super) fn validate_pair(
    r: &PalwKernelRouteStateV1,
    claim: Hash64,
    blocks: [Hash64; 2],
    slot: Hash64,
    deadline: u64,
) -> io::Result<()> {
    if claim == Hash64::default() {
        if blocks != [Hash64::default(); 2] {
            return Err(invalid("conditional Claim has no Original identity"));
        }
        return Ok(());
    }
    let o = read_source(r, claim)?.ok_or_else(|| invalid("conditional Claim lost its authoritative source"))?;
    if o.original_block != blocks[0] || o.work.registration_slot_key != slot || o.deadline < deadline {
        return Err(invalid("conditional Original changed its registration or native scope"));
    }
    if blocks[1] != Hash64::default() {
        let g = read_opening(r, claim)?.ok_or_else(|| invalid("conditional G14 lost its authenticated replay"))?;
        if g.g14_block != blocks[1] || g.original_block != o.original_block || g.g14_block == o.original_block {
            return Err(invalid("conditional G14 pair differs"));
        }
    }
    Ok(())
}
impl PalwChainStateV2 {
    pub fn gc2_conditional_original_id(&self, slot: Hash64) -> io::Result<Option<Hash64>> {
        let Some(r) = self.kernel_route() else { return Ok(None) };
        owner(r, slot)
    }
    pub fn gc2_conditional_g14_id(&self, claim: Hash64) -> io::Result<Option<Hash64>> {
        let Some(r) = self.kernel_route() else { return Ok(None) };
        let Some(o) = read_source(r, claim)? else { return Ok(None) };
        let Some(id) = owner(r, o.work.registration_slot_key)? else { return Ok(None) };
        let pair = super::conditional_claim_sources(r, id)?.ok_or_else(|| invalid("GC2 recorded slot lost its claim reservation"))?;
        Ok((pair.0 == Some(claim) && pair.1[0] == Some(o.original_block)).then_some(id))
    }
    pub(crate) fn gc2_original_marker_permits(&self, slot: Hash64, deadline: u64, blue: u64, daa: u64) -> io::Result<bool> {
        let Some(id) = self.gc2_conditional_original_id(slot)? else { return Ok(true) };
        let r = self.kernel_route().ok_or_else(|| invalid("missing conditional Original state"))?;
        let Some(c) = events::get(r, id)?.filter(|c| c.live()) else { return Ok(false) };
        let p = plan2::read_pending(r, id)?.ok_or_else(|| invalid("missing conditional Original terms"))?;
        Ok(c.blocks[0] == Hash64::default()
            && deadline >= p.grant.round.deadline_exclusive_daa
            && self.gc2_conditional_service_at(id, blue, daa, 7)?)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conditional_g14_consumes_only_once_after_the_exact_original() {
        let h = Hash64::from_u64_word;
        let mut c = events::Cursor::default();
        assert!(record_pair(&mut c, h(1), h(3), true).is_err());
        record_pair(&mut c, h(1), h(2), false).unwrap();
        assert!(record_pair(&mut c, h(1), h(2), false).is_err());
        assert!(record_pair(&mut c, h(1), h(2), true).is_err());
        assert!(record_pair(&mut c, h(4), h(3), true).is_err());
        record_pair(&mut c, h(1), h(3), true).unwrap();
        assert!(record_pair(&mut c, h(1), h(5), true).is_err());
    }
}
