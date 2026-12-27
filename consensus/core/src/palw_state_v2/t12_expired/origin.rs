//! Closed T12 review. These rows are written only to the disposable builder
//! used by the five-carrier review. Neither the G1 receipt nor the previous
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

pub(super) fn stored(state: &PalwChainStateV2, id: Hash64) -> io::Result<(PalwBlockContextV2, Opening)> {
    let bytes = state.kernel_route.as_ref().ok_or_else(invalid)?.aux.get(&(TABLE, key(START, id))).ok_or_else(invalid)?;
    borsh::from_slice(bytes)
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
    b.write_kernel_row_encoded_v1(TABLE, &key(START, id), Some(&(*at, opening))).map_err(io::Error::other)?;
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
    let terms = &draft.terms;
    let id = draft.check(incident, draft.rules, at)?;
    let policy = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?.id();
    let auth = authority(id, policy);
    let rows = &state.kernel_route.as_ref().ok_or_else(invalid)?.aux;
    let matches = |k: Vec<u8>, v: Vec<u8>| rows.get(&(TABLE, k)) == Some(&v);
    if id != refs[0]
        || id == terms.assignment()
        || auth == incident.authority
        || now < at.daa_score
        || !matches(incident.consumption_key(), borsh::to_vec(&id)?)
        || !matches(key(RECORD, id), borsh::to_vec(&(incident.id, incident.authority, at.block, refs))?)
        || !matches(key(START, id), borsh::to_vec(&(*at, opening))?)
        || state.tb1_cohort_successor(incident.authority)?.is_some()
        || state.tb1_current_common_handover()?.is_some()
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
        || !state.tb1_open_stage_assignments()?.contains(&id)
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
    let exec_ready = prepared.is_some()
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
    }
    let reverted = revert_delta_v2(&restored, &delta, &policy).unwrap();
    assert_eq!(reverted.state_root(), parent.state_root());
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
    assert!(!again(&s, t.plan.rounds[0].release_from_daa).unwrap().exec_ready);
    ready.rounds[1].round = result.rounds[2];
    s.kernel_route.as_mut().unwrap().aux.insert(k, borsh::to_vec(&ready).unwrap());
    assert!(again(&s, start).is_err());
    restored
}
