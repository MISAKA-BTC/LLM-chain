//! Absolute-ms material service receipts for newly consented Court contracts.
//! Old PanelMaterialCase.deadline remains its signed DAA commitment. These rows
//! own the new clock; they never encode milliseconds in a historical DAA field.
use super::*;
use crate::palw_tb1::panel_material::{MaterialCaseAnswered, MaterialCaseOpened, PanelMaterialCase};
#[path = "court6h_material_payments.rs"]
mod payments;
#[path = "court6h_supplier_history.rs"]
pub(super) mod history;
#[path = "court6h_material_reservation.rs"]
mod reservation;

const CASE: &[u8] = b"fast600/material-clock/v1/";
const RESERVED: &[u8] = b"fast600/material-reserved/v1/";
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
struct MaterialClock {
    claim: Hash64,
    actor: Hash64,
    request: Hash64,
    accepted_ms: u64,
    deadline_ms: u64,
    reply: Option<(Hash64, u64)>,
}
fn reply_in_window(clock: &MaterialClock, block: Hash64, ms: u64) -> bool {
    // Late supply can resolve the live need. Keep the original deadline for
    // objective responsibility; do not manufacture a successful timely answer.
    block != Hash64::default() && ms >= clock.accepted_ms
}
fn case_key(claim: Hash64, actor: Hash64) -> Vec<u8> {
    [CASE, claim.as_byte_slice(), actor.as_byte_slice()].concat()
}
fn native_key(claim: Hash64, actor: Hash64) -> Vec<u8> {
    [b"M".as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat()
}
fn get(route: &PalwKernelRouteStateV1, claim: Hash64, actor: Hash64) -> io::Result<Option<MaterialClock>> {
    route.aux.get(&(TABLE, case_key(claim, actor))).map(|v| borsh::from_slice(v)).transpose()
}
fn bounded_response_end(window: FastCourtWindowV1, now: u64, reserved: u64, count: usize) -> Option<u64> {
    if !window.filing_open() {
        return None;
    }
    if count == 0 {
        return window.material_fits(0).then_some(now);
    }
    reservation::batch_end(now, reserved, window.service_interval_ms, count)
        .filter(|end| window.data_end_ms.is_some_and(|limit| *end <= limit))
}
fn unreserved_ms(window: FastCourtWindowV1, reserved: u64) -> u64 {
    let now = window.selected_ms;
    // Existing responses consume data time, not the notice period a second time.
    let notice = window.notice_end_ms.unwrap_or(0).saturating_sub(now);
    let data = window.data_end_ms.unwrap_or(0).saturating_sub(now.max(reserved));
    notice.min(data)
}
fn response_end(state: &PalwChainStateV2, c: &Contract, now: u64, count: usize) -> io::Result<Option<u64>> {
    let mut window = state.fast_court_window(c.claim)?.ok_or_else(invalid)?;
    window.selected_ms = now;
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    let reserved = read::<u64>(route, RESERVED, c.claim)?.unwrap_or(now);
    Ok(bounded_response_end(window, now, reserved, count))
}
pub(in crate::palw_state_v2) fn reserve_material_batch(
    b: &mut TransitionBuilder<'_>,
    p: &PalwBlockContextV2,
    open: &MaterialCaseOpened,
) -> Result<bool, PalwStateV2Error> {
    let Some(route) = b.state.kernel_route.as_ref() else { return Ok(false) };
    let Some(c) = checked_contract(route, open.original).map_err(bad)? else { return Ok(false) };
    let now = accepting_clock(b, p, &c)?;
    let startup=b.state.minimal_supply_accepts_open(open).map_err(bad)?;
    if !startup {
        payments::Postage::new(open.payment, open.reference_payment).and_then(|fees| fees.check_live(&b.state, None)).map_err(bad)?;
    }
    let end = if startup { now } else { response_end(&b.state, &c, now, open.unanswered_coordinates())
        .map_err(bad)?
        .ok_or_else(|| bad("ms material batch consumes the reserved data/replay/filing tail"))? };
    if b.state.qf1_material_request_exists(open.original, open.actor) {
        return Ok(true);
    }
    for (actor, case) in std::iter::once((open.actor, &open.case)).chain(open.additional.iter().map(|(a, c)| (*a, c))) {
        if case.request != p.block
            || get(b.state.kernel_route.as_ref().ok_or_else(|| bad("missing route"))?, open.original, actor).map_err(bad)?.is_some()
        {
            return Err(bad("duplicate ms material request or changed accepting block"));
        }
        let reply = open.supplied.is_some().then_some((p.block, now));
        b.write_kernel_row_encoded_v1(
            TABLE,
            &case_key(open.original, actor),
            Some(&MaterialClock { claim: open.original, actor, request: p.block, accepted_ms: now, deadline_ms: end, reply }),
        )?;
    }
    if open.supplied.is_none() {
        b.write_kernel_row_encoded_v1(TABLE, &key(RESERVED, open.original), Some(&end))?;
    }
    Ok(true)
}
pub(in crate::palw_state_v2) fn accept_material_reply(
    b: &mut TransitionBuilder<'_>,
    p: &PalwBlockContextV2,
    answer: &MaterialCaseAnswered,
) -> Result<bool, PalwStateV2Error> {
    let Some(route) = b.state.kernel_route.as_ref() else { return Ok(false) };
    let Some(c) = checked_contract(route, answer.original).map_err(bad)? else { return Ok(false) };
    let mut clock =
        get(route, answer.original, answer.actor).map_err(bad)?.ok_or_else(|| bad("ms reply lost its selected request"))?;
    let now = accepting_clock(b, p, &c)?;
    if clock.request != answer.request || clock.reply.is_some() || now < clock.accepted_ms {
        return Err(bad("ms material reply outside its accepted service window"));
    }
    let fees = payments::Postage::new(answer.payment, answer.reference_payment).map_err(bad)?;
    fees.check_live(&b.state, Some((answer.original, answer.actor))).map_err(bad)?;
    fees.independent_of(payments::Postage::read_at(route, clock.request).map_err(bad)?).map_err(bad)?;
    clock.reply = Some((p.block, now));
    b.write_kernel_row_encoded_v1(TABLE, &case_key(answer.original, answer.actor), Some(&clock))?;
    Ok(true)
}
impl PalwChainStateV2 {
    /// Read-only time still free after earlier accepted batches. This is a
    /// local scheduling bound, not a promise of inclusion or a new reservation.
    pub fn fast_material_unreserved_ms(&self, claim: Hash64) -> io::Result<Option<u64>> {
        let Some(window) = self.fast_court_window(claim)? else { return Ok(None) };
        if !window.public_open() {
            return Ok(None);
        }
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let reserved = read::<u64>(route, RESERVED, claim)?.unwrap_or(window.selected_ms);
        Ok(Some(unreserved_ms(window, reserved)))
    }

    pub(crate) fn fast_material_service_fits(&self, claim: Hash64, count: usize) -> io::Result<Option<bool>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(c) = checked_contract(route, claim)? else { return Ok(None) };
        Ok(Some(response_end(self, &c, current_clock(self, &c)?, count)?.is_some()))
    }
    pub(crate) fn fast_material_response_open(
        &self,
        claim: Hash64,
        actor: Hash64,
        case: &PanelMaterialCase,
    ) -> io::Result<Option<bool>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(c) = checked_contract(route, claim)? else { return Ok(None) };
        let clock = get(route, claim, actor)?.ok_or_else(invalid)?;
        let now = current_clock(self, &c)?;
        Ok(Some(
            clock.request == case.request
                && case.pending
                && clock.reply.is_none()
                && now >= clock.accepted_ms
                && self.fast_final_court_terminal(claim)?.is_none(),
        ))
    }
    pub(crate) fn fast_material_answer_matches(
        &self,
        claim: Hash64,
        actor: Hash64,
        request: Hash64,
        reply: Hash64,
    ) -> io::Result<Option<bool>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        if checked_contract(route, claim)?.is_none() {
            return Ok(None);
        }
        let clock = get(route, claim, actor)?.ok_or_else(invalid)?;
        Ok(Some(
            clock.request == request && clock.reply.is_some_and(|(block, ms)| block == reply && reply_in_window(&clock, block, ms)),
        ))
    }
}
fn validate_one(route: &PalwKernelRouteStateV1, claim: Hash64, actor: Hash64) -> io::Result<()> {
    let clock = get(route, claim, actor)?.ok_or_else(invalid)?;
    let c = checked_contract(route, claim)?.ok_or_else(invalid)?;
    reservation::check_receipts(route, &clock)?;
    if let Some((start,end))=super::super::minimal_review::authenticated_startup_probe(route,claim,actor)? {
        if clock.claim!=claim || clock.actor!=actor || clock.accepted_ms!=start || clock.deadline_ms!=end
            ||clock.reply!=Some((clock.request,start)){return Err(invalid());}
        return Ok(());
    }
    let public = authenticated_public_window(route, claim)?.ok_or_else(invalid)?;
    let stages = c.court.stages(public.opened_ms).map_err(|_| invalid())?;
    let selected: Clock = borsh::from_slice(route.aux.get(&(TABLE, CLOCK.to_vec())).ok_or_else(invalid)?)?;
    let now = absolute_clock(&c, selected.elapsed_ms)?;
    let released = read::<PayloadReleaseReceiptV1>(route, RELEASE, claim)?.is_some();
    let native: Option<PanelMaterialCase> =
        route.aux.get(&(TABLE, native_key(claim, actor))).map(|v| borsh::from_slice(v)).transpose()?;
    if native.is_none() && !released {
        return Err(invalid());
    }
    if clock.claim != claim
        || clock.actor != actor
        || native.as_ref().is_some_and(|n| clock.request != n.request)
        || clock.accepted_ms < public.opened_ms
        || clock.accepted_ms > now
        || clock.deadline_ms < clock.accepted_ms
        || clock.deadline_ms > stages.data_end_ms
        || native.as_ref().is_some_and(|n| clock.reply.is_some() == n.pending)
        || clock.reply.is_some_and(|(block, ms)| ms > now || !reply_in_window(&clock, block, ms))
    {
        return Err(invalid());
    }
    Ok(())
}
pub(super) fn owns(k: &[u8]) -> bool {
    k.starts_with(CASE) || k.starts_with(RESERVED)
}
pub(super) fn check_delta(k: &[u8], old: &Option<Vec<u8>>, new: &Option<Vec<u8>>) -> Result<(), PalwStateV2Error> {
    if k.starts_with(CASE) {
        if k.len() != CASE.len() + 128 {
            return Err(bad("invalid ms material key"));
        }
        let after: MaterialClock =
            borsh::from_slice(new.as_ref().ok_or_else(|| bad("ms material clock cannot disappear"))?).map_err(bad)?;
        if case_key(after.claim, after.actor) != k || !reservation::valid_clock(&after) {
            return Err(bad("invalid ms material receipt identity or timing"));
        }
        if let Some(raw) = old {
            let before: MaterialClock = borsh::from_slice(raw).map_err(bad)?;
            if before.reply.is_some() || after.reply.is_none() || (MaterialClock { reply: before.reply, ..after }) != before {
                return Err(bad("changed immutable ms material request"));
            }
        }
    } else if k.starts_with(RESERVED) {
        if k.len() != RESERVED.len() + 64 {
            return Err(bad("invalid ms material reservation key"));
        }
        let after: u64 =
            borsh::from_slice(new.as_ref().ok_or_else(|| bad("ms material reservation cannot disappear"))?).map_err(bad)?;
        if old.as_ref().map(|r| borsh::from_slice::<u64>(r)).transpose().map_err(bad)?.is_some_and(|before| after < before) {
            return Err(bad("ms material reservation moved backwards"));
        }
    } else {
        return Err(bad("unknown ms material key"));
    }
    Ok(())
}
pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    // A missing clock is invisible when walking only the clock namespace.
    for ((_, k), raw) in route.aux.range((TABLE, CONTRACT.to_vec())..)
        .take_while(|((t, k), _)| *t == TABLE && k.starts_with(CONTRACT))
    {
        let c: Contract = borsh::from_slice(raw)?;
        if *k != key(CONTRACT, c.claim) { return Err(invalid()); }
        reservation::check_snapshot(route, c.claim, c.court.claim_service_interval_ms().map_err(|_| invalid())?)?;
        super::super::qf1_terminal_court::check_fast_material_bytes(route, c.claim)?;
    }
    for ((_, k), _) in route.aux.range((TABLE, CASE.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(CASE)) {
        if k.len() != CASE.len() + 128 {
            return Err(invalid());
        }
        let claim = Hash64::from_bytes(k[CASE.len()..CASE.len() + 64].try_into().map_err(|_| invalid())?);
        let actor = Hash64::from_bytes(k[CASE.len() + 64..].try_into().map_err(|_| invalid())?);
        validate_one(route, claim, actor)?;
    }
    for ((_, k), raw) in route.aux.range((TABLE, RESERVED.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(RESERVED))
    {
        let claim = Hash64::from_bytes(k[RESERVED.len()..].try_into().map_err(|_| invalid())?);
        let c = checked_contract(route, claim)?.ok_or_else(invalid)?;
        let end: u64 = borsh::from_slice(raw)?;
        let public = authenticated_public_window(route, claim)?.ok_or_else(invalid)?;
        if end < public.opened_ms || end > c.court.stages(public.opened_ms).map_err(|_| invalid())?.data_end_ms {
            return Err(invalid());
        }
    }
    Ok(())
}
pub(super) fn finish_delta(route: &PalwKernelRouteStateV1, delta: &PalwStateDeltaV2) -> io::Result<()> {
    reservation::check_delta_receipts(route, delta)?;
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, .. } = entry else { continue };
        if k.starts_with(CASE) && route.aux.contains_key(&(TABLE, k.clone())) {
            let claim = Hash64::from_bytes(k[CASE.len()..CASE.len() + 64].try_into().map_err(|_| invalid())?);
            let actor = Hash64::from_bytes(k[CASE.len() + 64..].try_into().map_err(|_| invalid())?);
            validate_one(route, claim, actor)?;
        }
    }
    Ok(())
}
pub(super) fn scan<R: io::Read>(
    k: &[u8],
    r: &mut crate::palw_native_resource_v1::NativeWireReaderV1<R>,
) -> io::Result<crate::palw_native_resource_v1::NativeWireShapeV1> {
    let n = r.remaining();
    if !(k.starts_with(CASE) && k.len() == CASE.len() + 128 && (n == 209 || n == 281)
        || k.starts_with(RESERVED) && k.len() == RESERVED.len() + 64 && n == 8)
    {
        return Err(invalid());
    }
    r.skip(n).map(|_| Default::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn late_material_does_not_erase_the_original_due_time() {
        let h = Hash64::from_u64_word;
        let clock = MaterialClock { claim: h(1), actor: h(2), request: h(3), accepted_ms: 1_000, deadline_ms: 2_000, reply: None };
        assert!(!reply_in_window(&clock, h(4), 999));
        assert!(reply_in_window(&clock, h(4), 2_000));
        assert!(reply_in_window(&clock, h(4), 86_400_000));
        assert!(!reply_in_window(&clock, Hash64::default(), 2_000));
        let answered = MaterialClock { reply: Some((h(4), 86_400_000)), ..clock };
        check_delta(&case_key(h(1), h(2)), &Some(borsh::to_vec(&clock).unwrap()), &Some(borsh::to_vec(&answered).unwrap())).unwrap();
        let changed = MaterialClock { deadline_ms: 86_400_001, ..answered };
        assert!(
            check_delta(&case_key(h(1), h(2)), &Some(borsh::to_vec(&clock).unwrap()), &Some(borsh::to_vec(&changed).unwrap()))
                .is_err()
        );
        assert!(
            check_delta(&case_key(h(1), h(2)), &Some(borsh::to_vec(&answered).unwrap()), &Some(borsh::to_vec(&clock).unwrap()))
                .is_err()
        );
    }
    #[test]
    fn bounded_batch_keeps_the_committed_replay_and_filing_tail() {
        let policy = crate::palw_tb1::winner_capacity::fast_court::test_policy();
        let stages = policy.stages(500_000).unwrap();
        let now = 1_000_000;
        let full = policy.claim_service_interval_ms().unwrap();
        let window = FastCourtWindowV1 {
            profile: Hash64::from_u64_word(1),
            selected_ms: now,
            opened_ms: Some(500_000),
            notice_end_ms: Some(22_100_000),
            data_end_ms: Some(stages.data_end_ms),
            replay_end_ms: Some(stages.replay_end_ms),
            filing_end_ms: Some(stages.filing_end_ms),
            service_target_ms: Some(stages.inclusion_end_ms),
            service_interval_ms: full,
            terminal: false,
            noticed: false,
            unresolved: false,
        };
        assert_eq!(unreserved_ms(window, now - 1), (22_100_000 - now).min(stages.data_end_ms - now));
        assert_eq!(unreserved_ms(window, stages.data_end_ms - 3), 3);
        assert_eq!(unreserved_ms(window, u64::MAX), 0);
        assert_eq!(unreserved_ms(FastCourtWindowV1 { notice_end_ms: Some(now + 2), ..window }, now), 2);
        assert_eq!(bounded_response_end(window, now, now, 2), Some(now + full * 2 + 1));
        assert_eq!(bounded_response_end(window, now, stages.data_end_ms - full, 1), None);
        assert_eq!(bounded_response_end(window, now, u64::MAX, 1), None);
    }
    #[test]
    fn unissued_public_window_cannot_admit_material_service() {
        let (mut state, c) = super::super::tests::fixture(1_000_000);
        super::super::tests::window_fixture(&mut state, &c, 500_000);
        assert!(state.fast_material_service_fits(c.claim, 1).is_err());
        assert!(state.fast_material_unreserved_ms(c.claim).is_err());
        let actor = Hash64::from_u64_word(811);
        let native = PanelMaterialCase {
            request: Hash64::from_u64_word(812),
            deadline: 1,
            attempt: [1; 32],
            root: Hash64::from_u64_word(813),
            count: 2,
            index: 1,
            pending: true,
        };
        let accepted = current_clock(&state, &c).unwrap();
        let clock = MaterialClock {
            claim: c.claim,
            actor,
            request: native.request,
            accepted_ms: accepted,
            deadline_ms: accepted + 1_000,
            reply: None,
        };
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, native_key(c.claim, actor)), borsh::to_vec(&native).unwrap());
        route.aux.insert((TABLE, case_key(c.claim, actor)), borsh::to_vec(&clock).unwrap());
        assert!(validate_snapshot(state.kernel_route.as_ref().unwrap()).is_err());
    }
}

pub(in crate::palw_state_v2) fn startup_material_receipt_matches(route:&PalwKernelRouteStateV1,claim:Hash64,actor:Hash64,block:Hash64,clock_ms:u64)->io::Result<bool>{
    Ok(get(route,claim,actor)?.is_some_and(|r|r.claim==claim&&r.actor==actor&&r.request==block
        &&r.accepted_ms==clock_ms&&r.deadline_ms==clock_ms&&r.reply==Some((block,clock_ms))))
}
