//! Direct opening receipts survive bulk evidence release. The initial
//! deposit has a native case of its own. A later replacement preserves
//! the earlier request instead and cannot be located from that case.
use super::*;
use crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
use crate::palw_state_v2::qf1_terminal_court::{CLOCKS, OPENING_COUNT, key as native_key, local_evidence_contract};
use crate::palw_tb1::panel_material::PublicOpening;
use crate::palw_tb1::winner_clock::Deadlines;

pub(super) fn visit(
    route: &Route,
    claim: Hash64,
    mut inspect: impl FnMut(&PanelMaterialCase, PublicOpening, MaterialPayment, Option<MaterialPayment>) -> io::Result<()>,
) -> io::Result<()> {
    let prefix = native_key(b'M', claim.as_byte_slice());
    let bound = local_evidence_contract(route, claim)
        .filter(|(p, _)| p.valid())
        .map_or(0, |(p, _)| u64::from(p.concurrent_cases) * u64::from(p.openings_per_case));
    // This is the cumulative coordinate index used by the native writer
    // and by shared_openings::validate_snapshot, not the released byte count.
    let mut remaining = match get::<u64>(route, public_key(OPENING_COUNT, claim))? {
        Some(count) if count > 0 && count <= bound => count,
        Some(_) => return Err(invalid()),
        None => 0,
    };
    for ((_, k), raw) in route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
        if k.len() != 129 || raw.len() == 80 {
            continue;
        }
        let actor = Hash64::from_bytes(k[prefix.len()..].try_into().map_err(|_| invalid())?);
        let case: PanelMaterialCase = borsh::from_slice(raw)?;
        let Some(position) = case.public_position(claim, actor) else { continue };
        remaining = remaining.checked_sub(1).ok_or_else(invalid)?;
        let scoped = |tag: &[u8]| [tag, claim.as_byte_slice(), actor.as_byte_slice()].concat();
        // Both a paid answer and an expired reservation retain their
        // request position. A direct deposit never creates this row.
        if let Some((block, daa)) = get::<(Hash64, u64)>(route, scoped(REQUEST_AT))? {
            if block != case.request || daa >= case.deadline {
                return Err(invalid());
            }
            continue;
        }
        let clock: Deadlines = get(route, public_key(CLOCKS, claim))?.ok_or_else(invalid)?;
        if case.pending
            || Some(case.deadline) != clock.hard_until.checked_add(1)
            || route.aux.contains_key(&(TABLE, scoped(REQUEST_SUPPLIER)))
            || route.aux.contains_key(&(TABLE, index(claim, actor)))
            || route.aux.contains_key(&(TABLE, public_key(OPENING_REPLY, actor)))
        {
            return Err(invalid());
        }
        let main = get(route, public_key(MATERIAL_PAYMENT, case.request))?.ok_or_else(invalid)?;
        let extra = get(route, public_key(REFERENCE_PAYMENT, case.request))?;
        debit(main)?;
        if let Some(reference) = extra {
            debit(reference)?;
            if reference.transaction == main.transaction || reference.input == main.input {
                return Err(invalid());
            }
        }
        inspect(&case, position, main, extra)?;
    }
    if remaining != 0 {
        return Err(invalid());
    }
    Ok(())
}

impl State {
    /// Reopen the one direct material payment named by each selected
    /// initial delivery. These independent expenses are not earnings.
    pub fn visit_gc2_direct_deposits_v3(
        &self,
        claim: Hash64,
        inspect: impl FnMut(&PanelMaterialCase, PublicOpening, MaterialPayment, Option<MaterialPayment>) -> io::Result<()>,
    ) -> io::Result<()> {
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        if !route.aux.contains_key(&(TABLE, key(CLAIM, claim))) {
            return Err(invalid());
        }
        visit(route, claim, inspect)
    }
}

// A receipt without a selected record is not a replacement. The incoming
// delta must contain the original empty-slot deletion and the same paid
// legs in the order the native writer produced them. Reopen the signed
// carrier and its accepted spend independently in the history reader.
pub(super) fn replacement<'a>(
    route: &Route,
    entries: &'a [Entry],
    block: Hash64,
    include: impl Fn(Hash64, Hash64) -> bool,
) -> io::Result<Option<(Hash64, Hash64, &'a [u8])>> {
    use crate::palw_state_v2::qf1_terminal_court::shared_openings;
    let mut found = None;
    for (i, entry) in entries.iter().enumerate() {
        let Entry::KernelRouteRow { table: TABLE, key, old, new: Some(bytes) } = entry else { continue };
        let Some(position) = shared_openings::record_position(key) else { continue };
        let claim = Hash64::from_bytes(key[8..72].try_into().map_err(|_| invalid())?);
        let actor = position.key(claim);
        if !include(claim, actor) {
            continue;
        }
        let (length, record) = bytes.split_first_chunk::<2>().ok_or_else(invalid)?;
        if old.is_some() || found.is_some() || usize::from(u16::from_be_bytes(*length)) != record.len() {
            return Err(invalid());
        }
        payments::deposit_rows(route, entries, i, claim, actor, true, block)?;
        found = Some((claim, actor, bytes.as_slice()));
    }
    Ok(found)
}

impl State {
    /// The unresolved coordinate still names its first request, even
    /// after a replacement. A retained empty slot excludes a deposit.
    pub fn gc2_replacement_case_v3(
        &self,
        claim: Hash64,
        actor: Hash64,
        retained: bool,
    ) -> io::Result<Option<(PanelMaterialCase, PublicOpening)>> {
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let duty: Duty = get(route, index(claim, actor))?.ok_or_else(invalid)?;
        let case: PanelMaterialCase = get(route, material_key(claim, actor))?.ok_or_else(invalid)?;
        let position = case.public_position(claim, actor).ok_or_else(invalid)?;
        if !case.pending || case.request != duty.request.block || case.deadline != duty.deadline || duty.reply.is_some() {
            return Err(invalid());
        }
        if let Some(slot) = route.aux.get(&(TABLE, opening_part_key(claim, actor))) {
            if !slot.is_empty() || self.qf1_retained_opening(claim, position).is_some() {
                return Err(invalid());
            }
            return Ok(None);
        }
        if retained {
            check_kept_reply(route, claim, actor)?;
        }
        Ok(Some((case, position)))
    }

    pub fn gc2_replacement_record_v3<'a>(
        &self,
        delta: &'a PalwStateDeltaV2,
        include: impl Fn(Hash64, Hash64) -> bool,
    ) -> io::Result<Option<(Hash64, Hash64, &'a [u8])>> {
        replacement(self.kernel_route.as_ref().ok_or_else(invalid)?, &delta.entries, delta.point.block, include)
    }
}

// The current duty may have reached its original inconclusive cut
// since the pinned state. No other field can move with a deposit.
pub(super) fn same_request(prior: Duty, later: Duty, block: Hash64) -> bool {
    prior.reply.is_none()
        && prior.request.block != block
        && prior.inconclusive.is_none_or(|cut| cut.block != block && later.inconclusive == Some(cut))
        && Duty { inconclusive: later.inconclusive, ..prior } == later
}

impl State {
    /// Reopen a signed replacement at the retained boundary from the
    /// already committed child, without manufacturing its incoming delta.
    pub fn check_gc2_replacement_snapshot_v3(
        &self,
        current: &Self,
        source: Moe2AwardReference,
        actor: Hash64,
        block: Hash64,
    ) -> io::Result<()> {
        let claim = source.claim;
        let old = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let tip = current.kernel_route.as_ref().ok_or_else(invalid)?;
        let prior: Duty = get(old, index(claim, actor))?.ok_or_else(invalid)?;
        let later: Duty = get(tip, index(claim, actor))?.ok_or_else(invalid)?;
        let case = (TABLE, material_key(claim, actor));
        let selected = self.gc2_selected_court_v3(claim)?.ok_or_else(invalid)?;
        let head = current.gc2_selected_court_v3(claim)?.ok_or_else(invalid)?;
        if (selected.original, selected.work, selected.reservation) != (head.original, head.work, head.reservation)
            || selected.original.block == block
            || !same_request(prior, later, block)
            || prior.inconclusive != selected.locked
            || self.qf1_material_request_at(claim, actor) != Some((prior.request.block, prior.request.daa))
            || self.qf1_material_request_supplier(claim, actor) != Some(prior.owner)
            || old.aux.get(&case) != tip.aux.get(&case)
            || old.aux.contains_key(&(TABLE, public_key(OPENING_REPLY, actor)))
            || prior.paid != charges(old, prior.request.block)?
            || charges(old, block)? != charges(tip, block)?
            || self.qf1_deadlines(claim).map(|c| c.hard_until) != current.qf1_deadlines(claim).map(|c| c.hard_until)
            || self.qf1_winner_trace_descriptor(claim) != current.qf1_winner_trace_descriptor(claim)
            || self.gc2_material_reference_v3(&selected)? != source
            || current.gc2_material_reference_v3(&head)? != source
        {
            return Err(invalid());
        }
        Ok(())
    }
}
