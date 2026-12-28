//! T12 start and selected service resolution. Neither the G1 receipt nor the previous
//! committee's successor edge is rewritten.
use super::{Draft, Incident, TABLE, authorization, common_keys_row, enrollment::Opening, invalid, proposal::RECORD};
use crate::{
    Hash64,
    config::params::Params,
    palw_bond_budget_v1::first_exec,
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, TransitionBuilder, qf1_terminal_court::common_key_point_row},
    palw_tb1::{
        common_keys::{BODY_LEN, CommonDutyKeyBinding},
        common_rebootstrap::CommonRecovery,
        qualification::QualifiedExecPanel,
        rebootstrap::RecoveryPurpose,
        vss_public::successor_ready::{CommonVssEpoch, JointReadyReceipt},
    },
};
use sha3::{Digest, Sha3_512};
use std::io;
mod channel;
mod holder;
pub use holder::HolderScope;

pub(super) fn stored(state: &PalwChainStateV2, id: Hash64) -> io::Result<(PalwBlockContextV2, Opening)> {
    let bytes = state.kernel_route.as_ref().ok_or_else(invalid)?.aux.get(&(TABLE, key(START, id))).ok_or_else(invalid)?;
    let (at, opening, _): (PalwBlockContextV2, Opening, [u64; 3]) = borsh::from_slice(bytes)?;
    Ok((at, opening))
}

fn calendar(draft: &Draft) -> io::Result<[u64; 3]> {
    let blue = draft.terms.plan.rounds[0].vss_and_freeze_blue[0].checked_sub(135).ok_or_else(invalid)?;
    Ok([draft.fence, draft.terms.valid_from_daa, blue])
}

pub(super) const START: &[u8] = b"TB1/T12/expired-keys/start/v1/";
fn key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}

#[derive(Debug, Eq, PartialEq)]
pub struct ServiceReview {
    pub assignment: Hash64,
    pub authority: Hash64,
    pub activation: Hash64,
    pub key_blocks: [Hash64; 4],
    pub rounds: [Hash64; 3],
    /// Marker of the qualified EXEC and PANEL pair, never a job approval.
    pub prepared: Option<Hash64>,
    /// The selected preparation is still in its original time window.
    /// Does not establish payer eligibility, free capacity or job admission.
    pub exec_ready: bool,
}

// This capability never leaves this module. External callers receive only
// ServiceReview and cannot feed a synthetic epoch to a production worker.
pub(crate) struct VerifiedStart<'a> {
    draft: &'a Draft,
    id: Hash64,
    block: Hash64,
    key_blocks: [Hash64; 4],
    policy: Hash64,
    authority: Hash64,
}
impl VerifiedStart<'_> {
    pub(crate) fn terms(&self) -> &CommonRecovery {
        &self.draft.terms
    }
    pub(crate) fn assignment(&self) -> Hash64 {
        self.id
    }
    pub(crate) fn block(&self) -> Hash64 {
        self.block
    }
    pub(crate) fn verify(
        &self,
        id: Hash64,
        policy: Option<Hash64>,
        keys: &[Hash64; 4],
        blocks: &[Hash64; 4],
        authority: Hash64,
    ) -> io::Result<Hash64> {
        if id != self.id
            || policy != Some(self.policy)
            || *keys != self.draft.keys
            || *blocks != self.key_blocks
            || authority != self.authority
        {
            return Err(invalid());
        }
        Ok(self.block)
    }
}

fn authority(id: Hash64, policy: Hash64) -> Hash64 {
    // Signature-independent, including the signed contract's four commitments.
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/T12/expired-keys/authority/v1")
            .chain_update(id.as_byte_slice())
            .chain_update(policy.as_byte_slice())
            .finalize()
            .into(),
    )
}

pub(super) fn connect(
    b: &mut TransitionBuilder<'_>,
    params: &Params,
    incident: &Incident,
    draft: &Draft,
    at: &PalwBlockContextV2,
    refs: [Hash64; 5],
    opening: Opening,
    packets: [&[u8]; 4],
) -> io::Result<ServiceReview> {
    let id = draft.id()?;
    let policy = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?.id();
    let auth = authority(id, policy);
    let parent = b.state.last_point().ok_or_else(invalid)?;
    if opening.parent != parent.block
        || id != refs[0]
        || opening.tx == Hash64::default()
        || opening.full == Hash64::default()
        || b.state.tb1_cohort_authority(id)?.is_some()
        || b.state.tb1_common_joint_ready(id)?.is_some()
        || b.state.kernel_route.as_ref().ok_or_else(invalid)?.aux.contains_key(&(TABLE, key(START, id)))
    {
        return Err(invalid());
    }
    for (i, packet) in packets.iter().enumerate() {
        let binding: CommonDutyKeyBinding = borsh::from_slice(packet.get(..BODY_LEN).ok_or_else(invalid)?)?;
        let seat = i as u8;
        if binding.seat != seat
            || binding.assignment != id
            || binding.successor_key_commitment() != draft.keys[i]
            || b.state.tb1_common_duty_keys(id, seat)?.is_some()
            || b.state.tb1_common_key_point(id, seat)?.is_some()
        {
            return Err(invalid());
        }
        b.write_kernel_row_encoded_v1(TABLE, &common_keys_row(id, seat), Some(&binding)).map_err(io::Error::other)?;
        b.write_kernel_row_encoded_v1(TABLE, &common_key_point_row(id, seat), Some(&opening.points[i])).map_err(io::Error::other)?;
    }
    b.write_kernel_row_encoded_v1(TABLE, &key(authorization::AUTHORITY, id), Some(&auth)).map_err(io::Error::other)?;
    b.write_kernel_row_encoded_v1(TABLE, &key(START, id), Some(&(*at, opening, calendar(draft)?))).map_err(io::Error::other)?;
    read(&b.state, params, incident, draft, at, refs, opening, at.daa_score)
}

pub(super) struct Resolved {
    pub(super) review: ServiceReview,
    pub(super) epoch: CommonVssEpoch,
    pub(super) ready: Option<JointReadyReceipt>,
}

// Only the five-carrier review and tests inspect the in-memory projection.
// The selected-history entry point additionally replays the VSS transcripts.
fn read(
    state: &PalwChainStateV2,
    params: &Params,
    incident: &Incident,
    draft: &Draft,
    at: &PalwBlockContextV2,
    refs: [Hash64; 5],
    opening: Opening,
    now: u64,
) -> io::Result<ServiceReview> {
    Ok(resolve(state, params, incident, draft, at, refs, opening, now)?.review)
}

pub(super) fn resolve(
    state: &PalwChainStateV2,
    params: &Params,
    incident: &Incident,
    draft: &Draft,
    at: &PalwBlockContextV2,
    refs: [Hash64; 5],
    opening: Opening,
    now: u64,
) -> io::Result<Resolved> {
    let policy = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?.id();
    checked_epoch(state, incident, draft, at, refs, opening, now, policy, false)
}

fn checked_epoch(
    state: &PalwChainStateV2,
    incident: &Incident,
    draft: &Draft,
    at: &PalwBlockContextV2,
    refs: [Hash64; 5],
    opening: Opening,
    now: u64,
    policy: Hash64,
    historical: bool,
) -> io::Result<Resolved> {
    let terms = &draft.terms;
    let id = draft.check(incident, draft.rules, at)?;
    let auth = authority(id, policy);
    let rows = &state.kernel_route.as_ref().ok_or_else(invalid)?.aux;
    let matches = |k: Vec<u8>, v: Vec<u8>| rows.get(&(TABLE, k)) == Some(&v);
    if id != refs[0]
        || id == terms.assignment()
        || auth == incident.authority
        || now < at.daa_score
        || !matches(incident.consumption_key(), borsh::to_vec(&id)?)
        || !matches(key(RECORD, id), borsh::to_vec(&(incident.id, incident.authority, at.block, refs))?)
        || !matches(key(START, id), borsh::to_vec(&(*at, opening, calendar(draft)?))?)
        || state.tb1_cohort_successor(incident.authority)?.is_some()
        || (!historical && state.tb1_current_common_handover()?.is_some())
    {
        return Err(invalid());
    }
    let duty = state.tb1_common_service_duty(id).map_err(io::Error::other)?.ok_or_else(invalid)?;
    let capacity = state.tb1_stage_reservation(id)?.ok_or_else(invalid)?;
    if duty.seats != terms.seats.map(|s| (s.operator, s.bond))
        || duty.exposure_sompi != terms.terms.exposure_sompi
        || duty.service_until_exclusive != terms.terms.service_until_exclusive
        || duty.evidence_until_exclusive != terms.terms.evidence_until_exclusive
        || capacity.assignment != id
        || capacity.policy != policy
        || capacity.accepted_blue != at.blue_score
        || capacity.accepted_daa != at.daa_score
        || (!historical && !state.tb1_open_stage_assignments()?.contains(&id))
    {
        return Err(invalid());
    }
    capacity.check_plan_intervals(&terms.plan, duty.evidence_until_exclusive)?;
    for (i, point) in opening.points.iter().enumerate() {
        if point.0 == Hash64::default()
            || point.0 == at.block
            || point.1 >= at.blue_score
            || state.tb1_common_key_point(id, i as u8)? != Some(*point)
        {
            return Err(invalid());
        }
    }
    let start = VerifiedStart { draft, id, block: at.block, key_blocks: opening.points.map(|p| p.0), policy, authority: auth };
    let epoch = CommonVssEpoch::for_reviewed_start(state, &start)?;
    let rounds = RecoveryPurpose::ORDERED.map(|p| epoch.round_ref(p));
    if epoch.epoch_number != 3
        || !epoch.uses_authenticated_policy(Some(policy))?
        || rounds.iter().enumerate().any(|(i, r)| *r == Hash64::default() || rounds[..i].contains(r))
        || state.tb1_generation_decision(id)?.is_some()
        || state.tb1_common_handover(rounds[2])?.is_some()
    {
        return Err(invalid());
    }
    let ready = state.tb1_common_joint_ready(id)?;
    let prepared = if let Some(joint) = &ready {
        if [Hash64::default(), at.block, joint.parent].contains(&joint.block) || joint.parent == Hash64::default() {
            return Err(invalid());
        }
        let pair = QualifiedExecPanel::from_common_ready(state, &epoch, joint)?;
        let marker = Hash64::from_bytes(pair.commitment());
        if state.common_prepared_row(joint.block)? != Some([id, rounds[2], marker]) {
            return Err(invalid());
        }
        Some(marker)
    } else {
        None
    };
    let exec_ready = !historical
        && prepared.is_some()
        && now >= terms.terms.service_from_daa
        && now < duty.service_until_exclusive
        && first_exec::ready_for(state, now, epoch.assignment, &epoch.plan)?;
    let review = ServiceReview {
        assignment: epoch.assignment,
        authority: auth,
        activation: epoch.activated_at,
        key_blocks: epoch.key_blocks,
        rounds,
        prepared,
        exec_ready,
    };
    Ok(Resolved { review, epoch, ready })
}

fn selected_id(state: &PalwChainStateV2) -> io::Result<Option<Hash64>> {
    use super::CONSUMED;
    let Some(route) = &state.kernel_route else { return Ok(None) };
    let rows = &route.aux;
    let find = |prefix: &[u8]| {
        rows.range((TABLE, prefix.to_vec())..)
            .take_while(|((t, k), _)| *t == TABLE && k.starts_with(prefix))
            .find(|((_, k), _)| k.len() == prefix.len() + 64)
            .map(|(_, v)| v)
    };
    let Some(raw) = find(CONSUMED) else {
        if find(START).is_some() || find(RECORD).is_some() {
            return Err(invalid());
        }
        return Ok(None);
    };
    let id: Hash64 = borsh::from_slice(raw)?;
    Ok(Some(id))
}

/// A selected close identifies custody; only its configured network may
/// use it. Require the first selected child before any Joint, and retain
/// the two-Blue margin used by the history verifier.
pub(crate) fn check_joint_window(params: &Params, state: &PalwChainStateV2, id: Hash64, blue: u64, daa: u64) -> io::Result<()> {
    if selected_id(state)? != Some(id) {
        return Ok(());
    }
    let fence = params.palw_t12_enrollment.as_deref().filter(|f| f.id() == id).ok_or_else(invalid)?;
    let draft = &fence.terms().draft;
    let (at, _) = stored(state, id)?;
    let [exec, panel, _] = &draft.terms.plan.rounds;
    if state.last_point().is_none_or(|p| p.blue_score <= at.blue_score || p.daa_score > daa || p.blue_score >= blue)
        || !(draft.enrollment_end..exec.release_from_daa).contains(&daa)
        || blue <= exec.vss_and_freeze_blue[4].max(panel.vss_and_freeze_blue[4])
        || blue.checked_add(2).is_none_or(|n| n > exec.vss_and_freeze_blue[5])
    {
        return Err(invalid());
    }
    Ok(())
}

// Do not re-open a registration transaction or a closed service on the
// budget hot path. A newly folded close cannot have a Joint in that block.
pub(crate) fn selected_paid_ready(state: &PalwChainStateV2, now: u64) -> io::Result<Option<bool>> {
    let Some(id) = selected_id(state)? else { return Ok(None) };
    if state.tb1_common_joint_ready(id)?.is_none() {
        return Ok(Some(false));
    }
    let (at, _, [_, a, _]): (PalwBlockContextV2, Opening, [u64; 3]) =
        borsh::from_slice(state.kernel_route.as_ref().ok_or_else(invalid)?.aux.get(&(TABLE, key(START, id))).ok_or_else(invalid)?)?;
    if now < a.checked_add(16).ok_or_else(invalid)? || now >= a.checked_add(316).ok_or_else(invalid)? || now < at.daa_score {
        return Ok(Some(false));
    }
    let epoch = selected_epoch(state, None)?.ok_or_else(invalid)?;
    Ok(Some(first_exec::ready_for(state, now, id, &epoch.plan)?))
}

// The state has exactly one writer for these records: an authenticated
// enrollment close. No decoder or caller can choose new terms here. A
// missing marker on a partially restored close must not reactivate G1.
// A historical round lookup does not select its holder for new work.
pub(crate) fn selected_epoch(state: &PalwChainStateV2, role: Option<Hash64>) -> io::Result<Option<CommonVssEpoch>> {
    use super::{EnrollmentFence, common_round_ref, enrollment, incident_at, proposal};
    let Some(id) = selected_id(state)? else { return Ok(None) };
    let rows = &state.kernel_route.as_ref().ok_or_else(invalid)?.aux;
    if role.is_some_and(|r| r != common_round_ref(id, RecoveryPurpose::Role)) {
        return Ok(None);
    }
    let point = state.last_point().ok_or_else(invalid)?;
    let historical = role.is_some() && state.tb1_current_common_handover()?.is_some();
    let incident = incident_at(state, crate::config::genesis::PALW_T12_GENESIS.hash, historical)?.ok_or_else(invalid)?;
    let (at, opening, [fence, origin, blue]): (PalwBlockContextV2, Opening, [u64; 3]) =
        borsh::from_slice(rows.get(&(TABLE, key(START, id))).ok_or_else(invalid)?)?;
    if point.blue_score < at.blue_score
        || (point.blue_score == at.blue_score) != (point.block == at.block)
        || (point.block == at.block && *point != at)
    {
        return Err(invalid());
    }
    let mut commitments = [Hash64::default(); 4];
    for (i, c) in commitments.iter_mut().enumerate() {
        let row = state.tb1_common_duty_keys(id, i as u8)?.ok_or_else(invalid)?;
        if row.network != incident.network {
            return Err(invalid());
        }
        *c = row.successor_key_commitment();
    }
    let draft = Draft::derive(&incident, EnrollmentFence::rule_id(), fence, origin, blue, proposal::anchor(), commitments)?;
    let (_, _, _, refs): (Hash64, Hash64, Hash64, [Hash64; 5]) =
        borsh::from_slice(rows.get(&(TABLE, key(RECORD, id))).ok_or_else(invalid)?)?;
    if refs[0] != id || draft.id()? != id {
        return Err(invalid());
    }
    enrollment::bound_packets(state, &incident, &draft, opening, refs)?;
    let policy = state.tb1_stage_reservation(id)?.ok_or_else(invalid)?.policy;
    Ok(Some(checked_epoch(state, &incident, &draft, &at, refs, opening, point.daa_score, policy, historical)?.epoch))
}

#[cfg(test)]
pub(super) fn exercise(
    params: &Params,
    incident: &Incident,
    draft: &Draft,
    parent: &PalwChainStateV2,
    at: PalwBlockContextV2,
    refs: [Hash64; 5],
    opening: Opening,
    packets: [&[u8]; 4],
) -> PalwChainStateV2 {
    use crate::palw_state_v2::{
        apply_delta_v2,
        bmr1::common_tb1,
        fast_cycle::tests::{finish, fixture},
        qf1_terminal_court::commit_stage_allocation,
        revert_delta_v2,
    };
    use crate::palw_tb1::{
        stage_capacity::Allocation,
        vss_public::successor_ready::{JointReadyReceipt, RetainedReadyCut},
    };
    let h = Hash64::from_u64_word;
    let (policy, _, _, extras) = fixture();
    let id = draft.id().unwrap();
    let t = &draft.terms;
    let history = super::tests::public_rows().kernel_route.unwrap().aux;
    let allocation = Allocation::review(params, &parent, id, &t.plan, at.blue_score, at.daa_score, t.terms.evidence_until_exclusive)
        .unwrap()
        .unwrap();
    let mut b = TransitionBuilder::new(&parent, &policy, false, false, false, false, &extras);
    common_tb1::bind(
        &mut b,
        &at,
        id,
        &t.seats.map(|s| (s.operator, s.bond)),
        t.terms.service_until_exclusive,
        t.terms.evidence_until_exclusive,
        t.terms.exposure_sompi,
    )
    .unwrap();
    commit_stage_allocation(&mut b, &at, id, &allocation).unwrap();
    super::proposal::record(&mut b, incident, refs, at.block).unwrap();
    let result = connect(&mut b, params, incident, draft, &at, refs, opening, packets).unwrap();
    assert_eq!(result.assignment, id);
    assert_eq!(result.activation, at.block);
    assert_eq!(result.key_blocks, opening.points.map(|p| p.0));
    assert!(!result.exec_ready);
    assert!(connect(&mut b, params, incident, draft, &at, refs, opening, packets).is_err());
    let (after, delta) = finish(b, at, 15);
    let restored = apply_delta_v2(&parent, &delta, &policy).unwrap();
    assert_eq!(restored.state_root(), after.state_root());
    for (k, v) in history {
        assert_eq!(restored.kernel_route.as_ref().unwrap().aux.get(&k), Some(&v));
    }
    let again = |s: &PalwChainStateV2, now| read(s, params, incident, draft, &at, refs, opening, now);
    let start = draft.enrollment_end;
    assert_eq!(again(&restored, start).unwrap(), result);
    use crate::palw_tb1::common_role::RoleSource;
    use crate::palw_tb1::common_role::calendar::SelectedCalendar;
    let initial_id = incident.initial.assignment();
    let calendar = |s: &PalwChainStateV2| SelectedCalendar::current(s).unwrap().unwrap();
    let by_id = |s: &PalwChainStateV2, assignment| SelectedCalendar::for_assignment(s, assignment).unwrap();
    assert!(selected_epoch(parent, None).unwrap().is_none());
    assert_eq!(calendar(parent).assignment, initial_id);
    assert!(by_id(parent, id).is_none());
    let selected = calendar(&restored);
    assert_eq!((selected.assignment, selected.generation, selected.block), (id, 3, at.block));
    assert_eq!(borsh::to_vec(&selected.plan).unwrap(), borsh::to_vec(&t.plan).unwrap());
    assert_eq!(by_id(&restored, id).unwrap().plan.rounds[0].release_from_daa, t.plan.rounds[0].release_from_daa);
    assert_eq!(
        by_id(&restored, initial_id).unwrap().plan.rounds[0].release_from_daa,
        incident.initial.plan.rounds[0].release_from_daa
    );
    assert!(by_id(&restored, h(9191)).is_none());
    let current = CommonVssEpoch::from_state(&restored).unwrap().unwrap();
    assert_eq!(current.assignment, id);
    assert_eq!(current.activated_at, at.block);
    assert_eq!(current.key_blocks, result.key_blocks);
    let role = RoleSource::selected(&restored).unwrap().unwrap();
    assert_eq!(role.epoch_number(), 3);
    assert_eq!(role.round(), result.rounds[2]);
    assert_eq!(RoleSource::for_schedule(&restored, id).unwrap().unwrap().round(), role.round());
    assert_eq!(selected_paid_ready(&restored, start).unwrap(), Some(false));
    let enabled = super::EnrollmentFence::candidate(params, parent, draft.fence, id, &borsh::to_vec(draft).unwrap()).unwrap();
    channel::exercise(enabled.palw_t12_enrollment.as_deref().unwrap(), &current, packets);
    let blue = t.plan.rounds[0].vss_and_freeze_blue[4].max(t.plan.rounds[1].vss_and_freeze_blue[4]) + 1;
    assert!(check_joint_window(&enabled, &restored, id, blue, start).is_err());
    let mut child = restored.clone();
    child.last_point = Some(PalwBlockContextV2 { block: h(113), blue_score: at.blue_score + 1, ..at });
    assert!(check_joint_window(params, &child, id, blue, start).is_err());
    assert!(check_joint_window(&enabled, &child, id, blue, start - 1).is_err());
    assert!(check_joint_window(&enabled, &child, id, blue - 1, start).is_err());
    check_joint_window(&enabled, &child, id, blue, start).unwrap();
    assert!(check_joint_window(&enabled, &child, id, t.plan.rounds[0].vss_and_freeze_blue[5] - 1, start).is_err());
    assert!(check_joint_window(&enabled, &child, id, blue, t.plan.rounds[0].release_from_daa).is_err());
    assert!(super::selected(params, &restored).unwrap().is_none());
    for back in [1, 9, 17] {
        let mut broken = restored.clone();
        let start_row = broken.kernel_route.as_mut().unwrap().aux.get_mut(&(TABLE, key(START, id))).unwrap();
        let pos = start_row.len() - back;
        start_row[pos] ^= 1;
        assert!(CommonVssEpoch::from_state(&broken).is_err());
    }
    for k in [
        key(START, id),
        key(authorization::AUTHORITY, id),
        common_key_point_row(id, 0),
        common_keys_row(id, 1),
        incident.consumption_key(),
    ] {
        let mut broken = restored.clone();
        assert!(broken.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, k)).is_some());
        assert!(again(&broken, start).is_err());
        assert!(CommonVssEpoch::from_state(&broken).is_err());
        assert!(SelectedCalendar::current(&broken).is_err());
        assert!(SelectedCalendar::for_assignment(&broken, id).is_err());
    }
    let reverted = revert_delta_v2(&restored, &delta, &policy).unwrap();
    assert_eq!(calendar(&reverted).assignment, initial_id);
    assert!(by_id(&reverted, id).is_none());
    assert_eq!(reverted.state_root(), parent.state_root());
    assert!(selected_epoch(&reverted, None).unwrap().is_none());
    let replayed = apply_delta_v2(&reverted, &delta, &policy).unwrap();
    assert_eq!(calendar(&replayed).assignment, id);
    assert_eq!(CommonVssEpoch::from_state(&replayed).unwrap().unwrap().assignment, id);
    assert!(again(&reverted, start).is_err());
    // Model only the retained Ready index, not dealer participation. A
    // receipt for another PANEL round must never unlock this assignment.
    let mut ready = JointReadyReceipt {
        block: h(74),
        parent: h(73),
        plan: id,
        rounds: std::array::from_fn(|i| RetainedReadyCut {
            round: result.rounds[i],
            cut: h(70 + i as u64),
            ends: [Some((h(2), h(3))); 4],
            holder_masks: [7; 4],
        }),
    };
    let mut s = restored.clone();
    let k = (TABLE, key(b"TB1/common-joint-ready/v2/", id));
    s.kernel_route.as_mut().unwrap().aux.insert(k.clone(), borsh::to_vec(&ready).unwrap());
    assert!(again(&s, start).is_err());
    let epoch = resolve(&restored, params, incident, draft, &at, refs, opening, start).unwrap().epoch;
    let marker = Hash64::from_bytes(QualifiedExecPanel::from_common_ready(&s, &epoch, &ready).unwrap().commitment());
    let prep = (TABLE, key(b"TB1/common-prepared/v2/", ready.block));
    for bad in
        [[id, result.rounds[2], h(91)], [id, result.rounds[0], marker], [incident.initial.assignment(), result.rounds[2], marker]]
    {
        s.kernel_route.as_mut().unwrap().aux.insert(prep.clone(), borsh::to_vec(&bad).unwrap());
        assert!(again(&s, start).is_err());
    }
    s.kernel_route.as_mut().unwrap().aux.insert(prep, borsh::to_vec(&[id, result.rounds[2], marker]).unwrap());
    assert_eq!(again(&s, start).unwrap().prepared, Some(marker));
    assert!(!again(&s, start - 1).unwrap().exec_ready);
    assert!(again(&s, start).unwrap().exec_ready);
    assert_eq!(s.tb1_common_prepared_epoch(ready.block).unwrap().unwrap().assignment, id);
    assert_eq!(selected_paid_ready(&s, start - 1).unwrap(), Some(false));
    assert_eq!(selected_paid_ready(&s, start).unwrap(), Some(true));
    assert_eq!(selected_paid_ready(&s, t.plan.rounds[0].release_from_daa).unwrap(), Some(false));
    assert!(!again(&s, t.plan.rounds[0].release_from_daa).unwrap().exec_ready);
    ready.rounds[1].round = result.rounds[2];
    s.kernel_route.as_mut().unwrap().aux.insert(k, borsh::to_vec(&ready).unwrap());
    assert!(again(&s, start).is_err());
    restored
}
