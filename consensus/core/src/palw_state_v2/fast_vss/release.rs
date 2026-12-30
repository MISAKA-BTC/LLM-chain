//! Native common freeze, short-finality and share publication for both new
//! execution purposes. Caller-owned consumer verification precedes freeze.
use super::*;
use crate::palw_state_v2::moe3_order::batch::venue::supply;
use crate::palw_tb1::fast_cycle_release as wire;
#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod dispatch_tests;

const FREEZE: &[u8] = b"FastVss/v1/freeze/";
const CLOSE: &[u8] = b"FastVss/v1/close/";
const REVIEW_CLOSE: &[u8] = b"FastVss/v1/review-close-v2/";
const SHORT: &[u8] = b"FastVss/v1/short/";
const SHARE: &[u8] = b"FastVss/v1/share/";
const CERT: &[u8] = b"FastVss/v1/certificate/";

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct FastRoundFreezeReceiptV1 {
    pub cycle: Hash64,
    pub purpose: u8,
    pub round: Hash64,
    pub close: PhaseCutV1,
    pub selected_parent: Hash64,
    pub preparation: Hash64,
    pub qual_root: Hash64,
    pub freeze: Hash64,
    pub consumer_root: Hash64,
    pub policy_root: Hash64,
}
impl FastRoundFreezeReceiptV1 {
    fn commitment(&self) -> Hash64 {
        freeze_commitment(
            self.cycle,
            self.purpose,
            self.round,
            self.selected_parent,
            self.preparation,
            self.qual_root,
            self.consumer_root,
            self.policy_root,
        )
    }
}
pub fn freeze_commitment(
    cycle: Hash64,
    purpose: u8,
    round: Hash64,
    selected_parent: Hash64,
    preparation: Hash64,
    qual_root: Hash64,
    consumer_root: Hash64,
    policy_root: Hash64,
) -> Hash64 {
    digest(
        b"MISAKA/PALW/FastFinal600/native-freeze/v1",
        &borsh::to_vec(&(cycle, purpose, round, selected_parent, preparation, qual_root, consumer_root, policy_root))
            .expect("fixed cycle freeze"),
    )
}
#[derive(Clone)]
pub struct VerifiedFastFreezeV1 {
    row: FastRoundFreezeReceiptV1,
}
impl VerifiedFastFreezeV1 {
    pub fn receipt(&self) -> FastRoundFreezeReceiptV1 {
        self.row
    }
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct FastPublicationPacketV1 {
    pub cycle: Hash64,
    pub round: Hash64,
    pub accepted: PhaseCutV1,
    pub payload: Vec<u8>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct FastCertificateReceiptV1 {
    pub cycle: Hash64,
    pub purpose: u8,
    pub round: Hash64,
    pub close: Hash64,
    pub freeze: Hash64,
    pub accepted: PhaseCutV1,
    pub parent: Hash64,
    pub release_root: Hash64,
    pub seed: [u8; 32],
}
#[derive(Clone)]
enum PublicationMutationV1 {
    Short(FastPublicationPacketV1),
    Share(FastPublicationPacketV1, u8),
    Certificate(FastCertificateReceiptV1),
}
#[derive(Clone)]
pub struct VerifiedPublicationV1 {
    parent: Hash64,
    mutation: PublicationMutationV1,
}
impl VerifiedPublicationV1 {
    pub fn round(&self) -> Hash64 {
        match &self.mutation {
            PublicationMutationV1::Short(r) | PublicationMutationV1::Share(r, _) => r.round,
            PublicationMutationV1::Certificate(r) => r.round,
        }
    }
}

fn read<T: BorshDeserialize>(state: &PalwChainStateV2, k: Vec<u8>) -> io::Result<Option<T>> {
    state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, k))).map(|v| borsh::from_slice(v)).transpose()
}
impl PalwChainStateV2 {
    pub fn fast_vss_freeze(&self, round: Hash64) -> io::Result<Option<FastRoundFreezeReceiptV1>> {
        let Some(row) = read::<FastRoundFreezeReceiptV1>(self, key(FREEZE, round))? else { return Ok(None) };
        if row.round != round || row.freeze != row.commitment() || row.purpose > 1 {
            return Err(invalid("native cycle freeze changes its canonical identity"));
        }
        Ok(Some(row))
    }
    pub fn fast_vss_freeze_by_close(&self, close: Hash64) -> io::Result<Option<FastRoundFreezeReceiptV1>> {
        let Some(round) = read::<Hash64>(self, key(CLOSE, close))? else { return Ok(None) };
        let row = self.fast_vss_freeze(round)?.ok_or_else(|| invalid("native cycle close index lost freeze"))?;
        if row.close.block != close {
            return Err(invalid("cycle close pointer changed native point"));
        }
        Ok(Some(row))
    }
    pub fn fast_vss_short_freeze(&self, round: Hash64) -> io::Result<Option<FastPublicationPacketV1>> {
        read(self, key(SHORT, round))
    }
    pub fn fast_vss_releases(&self, round: Hash64) -> io::Result<Vec<FastPublicationPacketV1>> {
        let mut rows = Vec::new();
        for holder in 0..4u8 {
            if let Some(row) = read(self, [SHARE, round.as_byte_slice(), &[holder]].concat())? {
                rows.push(row);
            }
        }
        Ok(rows)
    }
    pub fn fast_vss_certificate(&self, round: Hash64) -> io::Result<Option<FastCertificateReceiptV1>> {
        read(self, key(CERT, round))
    }
}

// G1 Ready can predate service and V4 Ready can predate handover. For EXEC the unique Job is required
// even when only previewing freeze or inspecting a retained publication.
// Later rotation does not revoke a Job admitted during the original term.
// PANEL and review use independent_panel / check_scope and their Original.
fn resident_exec_job(
    state: &PalwChainStateV2, cycle: &CycleVssStateV1, purpose: u8, bound: Option<&FastRoundFreezeReceiptV1>,
) -> io::Result<()> {
    use crate::palw_fast_final600::cycle::CycleLeaseV1;
    use crate::palw_state_v2::fast_jobs::JobPhaseV1;
    if cycle.plan.version != CyclePlanV1::INDEPENDENT || purpose != 0 {
        return Ok(());
    }
    let lease = state.fast_cycle_lease(cycle.plan.lease)?.ok_or_else(|| invalid("EXEC freeze lost lease"))?;
    if !lease.lease.initial_resident() && lease.lease.version != CycleLeaseV1::CERTIFIED_SUCCESSOR {
        return Ok(());
    }
    let mismatch = || invalid("initial or certified EXEC requires its one admitted Job");
    let queue = state.fast_cycle_queue(cycle.plan.lease, cycle.plan.cycle_sequence)?.ok_or_else(mismatch)?;
    let [id] = queue.inner_offer_ids.as_slice() else { return Err(mismatch()) };
    let job = state.fast_cycle_offer(*id)?.ok_or_else(mismatch)?;
    if job.offer.lease != cycle.plan.lease || job.offer.cycle_sequence != cycle.plan.cycle_sequence
        || !state.fast_job_window_at_acceptance(&lease, &job)? {
        return Err(mismatch());
    }
    let Some(freeze) = bound else {
        return if matches!(job.phase, JobPhaseV1::Queued) { Ok(()) } else { Err(mismatch()) };
    };
    let exec = state.fast_exec_close_for_cycle(cycle.id())?.ok_or_else(mismatch)?;
    if !matches!(job.phase, JobPhaseV1::ExecBound { close, slot: 0, .. } if close == freeze.close.block)
        || exec.close.rows.len() != 1 || exec.close.rows[0].offer != *id
        || exec.lease != cycle.plan.lease || exec.accepted.block != freeze.close.block
        || exec.close.round != freeze.round || exec.freeze != freeze.freeze || exec.close.consumer_root() != freeze.consumer_root
    {
        return Err(mismatch());
    }
    Ok(())
}

#[test]
fn initial_ready_after_a_failed_pair_never_releases_without_its_selected_consumers() {
    use crate::palw_fast_final600::cycle::CycleLeaseV1;
    use crate::palw_state_v2::fast_cycle::tests::lease_fixture_with_epoch;
    let (state, lease) = super::independent_tests::joint_ready_with(|keys| {
        lease_fixture_with_epoch(keys, CycleLeaseV1::RESIDENT, 1, |_| {})
    });
    let duty = state.fast_cycle_lease(lease).unwrap().unwrap();
    assert!(duty.lease.initial_resident());
    let cycle = state.fast_vss_cycle(cycle_id(lease, 103)).unwrap().unwrap();
    let ready = cycle.ready().unwrap();
    assert_ne!(ready.rounds[0].round, ready.rounds[1].round);
    let start = cycle.profile.cycle_start(103).unwrap();
    assert_eq!(release_window(&state, &cycle, 0).unwrap().0, start);
    assert_eq!(release_window(&state, &cycle, 1).unwrap().0, start + 240_000);
    // No selected recovery in this post-lease fixture, no paid Job or Original.
    assert!(!state.fast_job_authority_active(&duty.lease).unwrap());
    assert!(resident_exec_job(&state, &cycle, 0, None).is_err());
    // Even a claimed PANEL close inside the time window cannot replace
    // the selected paid Original and the frozen candidate set.
    let panel = FastRoundFreezeReceiptV1 {
        cycle: cycle.id(), purpose: 1, round: ready.rounds[1].round, close: ready.accepted,
        selected_parent: ready.accepted.block, preparation: ready.id(), qual_root: lease,
        freeze: lease, consumer_root: lease, policy_root: lease,
    };
    assert!(selected_window(&state, &cycle, &panel, &duty.lease).is_err());
    for round in &ready.rounds {
        assert!(scope(&state, round.round, true).is_err());
        assert!(state.fast_vss_releases(round.round).unwrap().is_empty());
    }
}

#[test]
fn certified_successor_can_prepare_both_rounds_without_opening_job_or_exec_freeze() {
    use crate::palw_fast_final600::cycle::CycleLeaseV1;
    use crate::palw_state_v2::fast_cycle::tests::lease_fixture;
    let (state, lease) = super::independent_tests::joint_ready_with(|keys| lease_fixture(keys, CycleLeaseV1::CERTIFIED_SUCCESSOR));
    let duty = state.fast_cycle_lease(lease).unwrap().unwrap();
    let cycle = state.fast_vss_cycle(cycle_id(lease, 103)).unwrap().unwrap();
    let ready = cycle.ready().unwrap();
    let at = ready.accepted;
    assert_ne!(ready.rounds[0].round, ready.rounds[1].round);
    assert!(!state.fast_job_authority_active(&duty.lease).unwrap());
    assert!(!state.fast_job_window(&duty, 103, ConsensusTimeMs(at.clock_ms), at.blue_score + 1, at.daa_score).unwrap());
    assert!(resident_exec_job(&state, &cycle, 0, None).is_err());
    assert!(state.fast_vss_freeze(ready.rounds[0].round).unwrap().is_none());
}

/// Scope-only native freeze validation shared by EXEC registration and PANEL
/// consumer owners. Their checked update seals this result only after checking
/// the actual full registered job or selected Original set.
pub fn verify_freeze_scope(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    round: Hash64,
    consumer_root: Hash64,
    policy_root: Hash64,
) -> io::Result<VerifiedFastFreezeV1> {
    let parent = state.last_point().ok_or_else(|| invalid("cycle freeze lacks selected parent"))?;
    let (cycle, purpose) = find_round(state, round)?.ok_or_else(|| invalid("freeze names an unknown native cycle round"))?;
    if !cycle.plan.is_execution() || (cycle.plan.version == CyclePlanV1::INDEPENDENT && purpose != 0) {
        return Err(invalid("review scope requires its native candidate-bound freeze transition"));
    }
    let ready = cycle.ready().ok_or_else(|| invalid("freeze lacks complete accepted joint Ready"))?;
    resident_exec_job(state, &cycle, purpose, None)?;
    let clock = super::super::fast_jobs::inclusion_clock(params, native, state, &cycle.profile)?;
    let lease = state.fast_cycle_lease(cycle.plan.lease)?.ok_or_else(|| invalid("freeze lost signed lease"))?;
    let start = cycle.profile.cycle_start(cycle.plan.cycle_sequence).map_err(invalid)?;
    let cutoff = if purpose == 0 {
        start
    } else {
        start.checked_add(crate::palw_fast_final600::PANEL_READY_END_MS).ok_or_else(|| invalid("PANEL freeze calendar overflow"))?
    };
    if params.palw_fast_final600_at(point.daa_score) != Some(cycle.profile)
        || cycle.reclaimed_at.is_some()
        || lease.closed()
        || state.fast_vss_freeze(round)?.is_some()
        || consumer_root == Hash64::default()
        || policy_root == Hash64::default()
        || point.blue_score <= parent.blue_score
        || point.daa_score < parent.daa_score
        || point.blue_score <= ready.accepted.blue_score
        || ready.accepted.clock_ms > clock.0
        || clock.0 >= cutoff
        || point.daa_score >= lease.lease.original_service_until_exclusive_daa
        || (purpose == 1
            && clock.0
                < start
                    .checked_add(crate::palw_fast_final600::ORIGINAL_WINDOW_MS[0])
                    .ok_or_else(|| invalid("PANEL intake calendar overflow"))?)
    {
        return Err(invalid("cycle freeze lacks exact prior Ready, finite clock or unused round"));
    }
    let mut row = FastRoundFreezeReceiptV1 {
        cycle: cycle.id(),
        purpose,
        round,
        close: PhaseCutV1::at(point, clock),
        selected_parent: parent.block,
        preparation: ready.accepted.block,
        qual_root: ready.rounds[purpose as usize].qual_root,
        freeze: Hash64::default(),
        consumer_root,
        policy_root,
    };
    row.freeze = row.commitment();
    Ok(VerifiedFastFreezeV1 { row })
}

pub(in crate::palw_state_v2) fn bind_round_freeze(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    proof: &VerifiedFastFreezeV1,
) -> Result<(), PalwStateV2Error> {
    let row = proof.row;
    let cycle = builder.state.fast_vss_cycle(row.cycle).map_err(|_| INVALID)?.ok_or(INVALID)?;
    if row.close.block != point.block
        || row.close.blue_score != point.blue_score
        || row.close.daa_score != point.daa_score
        || builder.state.last_point().map(|p| p.block) != Some(row.selected_parent)
        || builder.state.fast_vss_freeze(row.round).map_err(|_| INVALID)?.is_some()
        || builder.state.fast_vss_freeze_by_close(point.block).map_err(|_| INVALID)?.is_some()
        || row.freeze != row.commitment()
    {
        return Err(INVALID);
    }
    transition::write(builder, cycle.plan.lease, key(FREEZE, row.round), Some(&row))?;
    transition::write(builder, cycle.plan.lease, key(CLOSE, point.block), Some(&row.round))
}
fn close_index(cycle: &CycleVssStateV1, freeze: &FastRoundFreezeReceiptV1) -> Vec<u8> {
    if cycle.plan.listing_pair().is_some() || cycle.plan.version == 2 || (cycle.plan.version == CyclePlanV1::INDEPENDENT && freeze.purpose == 1) {
        [REVIEW_CLOSE, freeze.close.block.as_byte_slice(), freeze.round.as_byte_slice()].concat()
    } else { key(CLOSE, freeze.close.block) }
}
pub(super) fn freeze_reserved_panel(
    b: &mut TransitionBuilder<'_>, scope: &crate::palw_minimal_randomness_v1::ReviewRandomnessScopeV1,
    point: PalwBlockContextV2, clock: ConsensusTimeMs,
) -> Result<(), PalwStateV2Error> {
    let id = cycle_id(scope.lease, scope.cycle_sequence);
    let cycle = b.state.fast_vss_cycle(id).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let ready = cycle.ready().ok_or(INVALID)?;
    let start = cycle.profile.cycle_start(scope.cycle_sequence).map_err(|_| INVALID)?;
    let first = start.checked_add(crate::palw_fast_final600::ORIGINAL_WINDOW_MS[0]).ok_or(INVALID)?;
    let (_, end) = release_window(&b.state, &cycle, 1).map_err(|_| INVALID)?;
    if !(first..end).contains(&clock.0) || clock.0 >= scope.original_deadline_ms
        || point.daa_score >= scope.original_deadline_daa || cycle.reclaimed_at.is_some() { return Ok(()); }
    let round = cycle.round_refs(&b.state).map_err(|_| INVALID)?[1].id();
    let mut freeze = FastRoundFreezeReceiptV1 {
        cycle: id, purpose: 1, round, close: PhaseCutV1::at(point, clock),
        selected_parent: b.state.last_point().ok_or(INVALID)?.block,
        preparation: ready.accepted.block, qual_root: ready.rounds[1].qual_root,
        consumer_root: scope.candidate_set, policy_root: cycle.profile.review.ok_or(INVALID)?.id(),
        freeze: Hash64::default(),
    };
    freeze.freeze = freeze.commitment();
    if let Some(previous) = b.state.fast_vss_freeze(round).map_err(|_| INVALID)? {
        if review::independent_panel(&b.state, &cycle, &previous).map_err(|_| INVALID)? != *scope { return Err(INVALID); }
        return Ok(());
    }
    if review::independent_panel(&b.state, &cycle, &freeze).map_err(|_| INVALID)? != *scope { return Err(INVALID); }
    transition::write(b, scope.lease, key(FREEZE, round), Some(&freeze))?;
    transition::write(b, scope.lease, close_index(&cycle, &freeze), Some(&round))
}

pub(super) fn bind_review_freeze(
    builder: &mut TransitionBuilder<'_>, point: PalwBlockContextV2, row: FastRoundFreezeReceiptV1,
) -> Result<(), PalwStateV2Error> {
    let cycle = builder.state.fast_vss_cycle(row.cycle).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let scope = review::check_scope(&builder.state, &cycle).map_err(|_| INVALID)?;
    let set = builder.state.minimal_review_candidate_set(scope.claim).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let ready = cycle.ready().ok_or(INVALID)?;
    let idx = usize::from(row.purpose);
    if idx >= 2 || row.close.block != point.block || row.close.blue_score != point.blue_score
        || row.close.daa_score != point.daa_score
        || row.selected_parent != builder.state.last_point().ok_or(INVALID)?.block
        || row.consumer_root != scope.candidate_set || row.policy_root != set.policy.id()
        || row.preparation != ready.accepted.block || row.qual_root != ready.rounds[idx].qual_root
        || row.round != cycle.round_refs(&builder.state).map_err(|_| INVALID)?[idx].id()
        || row.freeze != row.commitment() || row.close.blue_score <= ready.accepted.blue_score
        || row.close.clock_ms > scope.bounds().map_err(|_| INVALID)?[6]
        || row.close.daa_score >= scope.original_deadline_daa
        || builder.state.fast_vss_freeze(row.round).map_err(|_| INVALID)?.is_some()
    { return Err(INVALID) }
    let index = close_index(&cycle, &row);
    if builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE, index.clone())) { return Err(INVALID) }
    transition::write(builder, cycle.plan.lease, key(FREEZE, row.round), Some(&row))?;
    transition::write(builder, cycle.plan.lease, index, Some(&row.round))
}
fn scope(state: &PalwChainStateV2, round: Hash64, live: bool) -> io::Result<(CycleVssStateV1, FastRoundFreezeReceiptV1, QualifiedRoundV1)> {
    let freeze = state.fast_vss_freeze(round)?.ok_or_else(|| invalid("cycle publication lacks accepted freeze"))?;
    let row = state.fast_vss_cycle(freeze.cycle)?.ok_or_else(|| invalid("publication lost cycle"))?;
    let ready = row.ready().ok_or_else(|| invalid("publication lost complete Ready"))?;
    resident_exec_job(state, &row, freeze.purpose, Some(&freeze))?;
    let qualified = ready.rounds[freeze.purpose as usize];
    if qualified.round != round || qualified.qual_root != freeze.qual_root || row.reclaimed_at.is_some() {
        return Err(invalid("publication differs from original native qualification"));
    }
    if row.plan.version == CyclePlanV1::INDEPENDENT && freeze.purpose == 1 {
        review::independent_panel(state, &row, &freeze)?;
    }
    if row.plan.version == 2 {
        let scope = review::check_scope(state, &row)?;
        if freeze.purpose == 0 && state.fast_cycle_lease(scope.lease)?.is_none_or(|d| d.lease.independent()) {
            return Err(invalid("no alternate G14 draw for independent lease"));
        }
        let set = state.minimal_review_candidate_set(scope.claim)?.ok_or_else(|| invalid("review freeze lost candidates"))?;
        if freeze.consumer_root != scope.candidate_set || freeze.policy_root != set.policy.id()
            || row.round_refs(state)?[freeze.purpose as usize].id() != round
        { return Err(invalid("review freeze changes its independent purpose or fixed candidates")); }
    }
    if row.plan.listing_pair().is_some(){supply::window(state,&freeze,live)?;}
    Ok((row, freeze, qualified))
}
fn release_window(state: &PalwChainStateV2, row: &CycleVssStateV1, purpose: u8) -> io::Result<(u64, u64)> {
    if row.plan.version == 2 {
        let bounds = review::check_scope(state, row)?.bounds().map_err(invalid)?;
        return Ok((bounds[6].checked_add(1).ok_or_else(|| invalid("review release start overflow"))?, bounds[8]));
    }
    if row.plan.listing_pair().is_some(){
        let round=row.round_refs(state)?.get(usize::from(purpose)).ok_or_else(||invalid("market publication purpose"))?.id();
        let f=state.fast_vss_freeze(round)?.ok_or_else(||invalid("market release lacks selected freeze"))?;
        return supply::window(state,&f,false);
    }
    let start = row.profile.cycle_start(row.plan.cycle_sequence).map_err(invalid)?;
    if purpose == 0 {
        Ok((start, start.checked_add(crate::palw_fast_final600::EXEC_RELEASE_END_MS).ok_or_else(|| invalid("EXEC clock overflow"))?))
    } else {
        Ok((
            start.checked_add(crate::palw_fast_final600::ORIGINAL_WINDOW_MS[1]).ok_or_else(|| invalid("PANEL clock overflow"))?,
            start.checked_add(crate::palw_fast_final600::PANEL_READY_END_MS).ok_or_else(|| invalid("PANEL clock overflow"))?,
        ))
    }
}
/// Read-only projection of the admission windows for the signer and retained outbox.
/// Phase endpoints are inclusive. Original and service deadlines are exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicationWindowV1 {
    pub short_through: u64,
    pub release_from: u64,
    pub release_through: u64,
    pub certificate_from: u64,
    pub through: u64,
    deadline_daa: u64,
    deadline_ms: Option<u64>,
}
impl PublicationWindowV1 {
    pub fn expired(&self, daa: u64, clock: ConsensusTimeMs) -> bool {
        clock.0 > self.through || daa >= self.deadline_daa || self.deadline_ms.is_some_and(|end| clock.0 >= end)
    }
}

/// A reserved PANEL belongs to the original EXEC cycle. It does not have a
/// review-plan ID, so derive its deadlines from the paid Original on this branch.
pub fn publication_window(
    state: &PalwChainStateV2, cycle: &CycleVssStateV1, freeze: &FastRoundFreezeReceiptV1,
) -> io::Result<PublicationWindowV1> {
    if freeze.purpose > 1 || freeze.cycle != cycle.id() || state.fast_vss_freeze(freeze.round)? != Some(*freeze) {
        return Err(invalid("publication window differs from native freeze"));
    }
    let lease = state.fast_cycle_lease(cycle.plan.lease)?.ok_or_else(|| invalid("publication window lost lease"))?;
    resident_exec_job(state, cycle, freeze.purpose, Some(freeze))?;
    selected_window(state, cycle, freeze, &lease.lease)
}

// The signer and native admission have each checked the selected freeze
// and consumer. Do not walk the accepted queue a second time.
fn selected_window(
    state: &PalwChainStateV2, cycle: &CycleVssStateV1, freeze: &FastRoundFreezeReceiptV1,
    lease: &crate::palw_fast_final600::cycle::CycleLeaseV1,
) -> io::Result<PublicationWindowV1> {
    let service = lease.original_service_until_exclusive_daa;
    if cycle.plan.listing_pair().is_some() && !supply::pending(state,freeze.round)? {
        return Ok(PublicationWindowV1{short_through:0,release_from:0,release_through:0,certificate_from:0,through:0,deadline_daa:0,deadline_ms:None});
    }
    if cycle.plan.version == 2 {
        let scope = review::check_scope(state, cycle)?;
        let b = scope.bounds().map_err(invalid)?;
        return Ok(PublicationWindowV1 {
            short_through: b[6], release_from: b[6].checked_add(1).ok_or_else(|| invalid("review release overflow"))?,
            release_through: b[7], certificate_from: b[7].checked_add(1).ok_or_else(|| invalid("review certificate overflow"))?,
            through: b[8], deadline_daa: service.min(scope.original_deadline_daa), deadline_ms: None,
        });
    }
    let (from, through) = release_window(state, cycle, freeze.purpose)?;
    let through = if cycle.plan.listing_pair().is_some() {
        supply::raw_through(state,&cycle.profile,through,lease.coverage_until_ms.min(cycle.expiry_ms(state)?))?
    }else{through};
    let mut window = PublicationWindowV1 {
        short_through: through, release_from: from, release_through: through, certificate_from: from, through,
        deadline_daa: service, deadline_ms: None,
    };
    if cycle.plan.version == CyclePlanV1::INDEPENDENT && freeze.purpose == 1 {
        let original = review::independent_panel(state, cycle, freeze)?;
        window.deadline_daa = service.min(original.original_deadline_daa);
        window.deadline_ms = Some(original.original_deadline_ms);
    }
    Ok(window)
}

pub fn verify_publication(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    payload: &[u8],
    mut unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> io::Result<VerifiedPublicationV1> {
    let round = if payload.starts_with(wire::SHORT_TAG) {
        wire::short_header(payload)?.0
    } else if payload.starts_with(wire::RELEASE_TAG) {
        wire::decode_release(payload)?.round
    } else {
        wire::certificate_header(payload)?.0
    };
    let (cycle, freeze, qualified) = scope(state, round,true)?;
    if cycle.plan.listing_pair().is_some() && !params.t13_market_1_at(point.daa_score){return Err(invalid("inactive listing publication"))}
    let parent = state.last_point().ok_or_else(|| invalid("cycle publication lacks exact parent"))?;
    let raw_clock = super::super::fast_jobs::inclusion_clock(params, native, state, &cycle.profile)?;
    let lease = state.fast_cycle_lease(cycle.plan.lease)?.ok_or_else(|| invalid("cycle publication lost funded lease"))?;
    let clock=if cycle.plan.listing_pair().is_some(){
        if raw_clock.0>=lease.lease.coverage_until_ms.min(cycle.expiry_ms(state)?){
            return Err(invalid("market publication outlives original service"));
        }
        supply::candidate_clock(state,&cycle.profile,raw_clock)?
    }else{raw_clock};
    // Use the same selected event and signed window as the holder/outbox.
    // Legacy market and review packets keep their original clock transforms.
    let initial = cycle.plan.version == CyclePlanV1::INDEPENDENT && lease.lease.initial_resident();
    let initial_window = if initial { Some(selected_window(state, &cycle, &freeze, &lease.lease)?) } else { None };
    let (from, through) = match initial_window {
        Some(window) => (window.release_from, window.through),
        None => release_window(state, &cycle, freeze.purpose)?,
    };
    if params.palw_fast_final600_at(point.daa_score) != Some(cycle.profile)
        || initial_window.is_some_and(|window| window.expired(point.daa_score, clock))
        || clock.0 > through
        || point.blue_score <= parent.blue_score
        || point.blue_score <= freeze.close.blue_score
        || point.daa_score < parent.daa_score
        || point.daa_score >= lease.lease.original_service_until_exclusive_daa
        || state.fast_vss_certificate(round)?.is_some()
    {
        return Err(invalid("cycle publication exceeds accepted branch, finite window or completed round"));
    }
    if !initial && cycle.plan.version == CyclePlanV1::INDEPENDENT && freeze.purpose == 1 {
        let original = review::independent_panel(state, &cycle, &freeze)?;
        if point.daa_score >= original.original_deadline_daa || clock.0 >= original.original_deadline_ms {
            return Err(invalid("reserved PANEL exceeds Original deadline"));
        }
    }
    let review_bounds = if cycle.plan.version == 2 {
        let scope = review::check_scope(state, &cycle)?;
        if point.daa_score >= scope.original_deadline_daa { return Err(invalid("review publication exceeds original deadline")); }
        Some(scope.bounds().map_err(invalid)?)
    } else { None };
    let keys = role_keys(state, cycle.plan.lease)?;
    let accepted = PhaseCutV1::at(point, clock);
    let packet = || FastPublicationPacketV1 { cycle: cycle.id(), round, accepted, payload: payload.to_vec() };
    let mutation = if payload.starts_with(wire::SHORT_TAG) {
        if state.fast_vss_short_freeze(round)?.is_some() || wire::short_header(payload)? != (round, freeze.close.block, freeze.freeze)
            || review_bounds.is_some_and(|b| clock.0 > b[6])
        {
            return Err(invalid("duplicate or substituted cycle short-freeze"));
        }
        let mask = wire::verify_short(&keys, payload)?;
        for seat in (0..4).filter(|s| mask & (1 << s) != 0) {
            if !state.fast_cycle_service_backed(cycle.plan.lease, seat, raw_clock, &mut unspent)? {
                return Err(invalid("short-freeze vote lacks its real native held collateral"));
            }
        }
        PublicationMutationV1::Short(packet())
    } else {
        let stable = state.fast_vss_short_freeze(round)?.ok_or_else(|| invalid("cycle shares lack prior accepted short-freeze"))?;
        if point.blue_score <= stable.accepted.blue_score || clock.0 < from {
            return Err(invalid("cycle publication precedes stable freeze or signed release start"));
        }
        if payload.starts_with(wire::RELEASE_TAG) {
            if review_bounds.is_some_and(|b| clock.0 > b[7]) { return Err(invalid("review share exceeds original release phase")); }
            let release = wire::verify_release(&keys, &qualified, freeze.freeze, payload)?;
            let k = [SHARE, round.as_byte_slice(), &[release.holder]].concat();
            if state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, k)))
                || !state.fast_cycle_service_backed(cycle.plan.lease, release.holder as usize, raw_clock, &mut unspent)?
            {
                return Err(invalid("cycle holder reused its release slot or lacks real funding"));
            }
            PublicationMutationV1::Share(packet(), release.holder)
        } else {
            if review_bounds.is_some_and(|b| clock.0 <= b[7]) { return Err(invalid("review certificate precedes complete release cut")); }
            let header = wire::certificate_header(payload)?;
            let releases = state.fast_vss_releases(round)?;
            if releases.iter().any(|r| r.accepted.blue_score >= point.blue_score) {
                return Err(invalid("certificate precedes accepted shares"));
            }
            let records: Vec<_> = releases.iter().map(|r| r.payload.as_slice()).collect();
            let result = wire::reconstruct(&qualified, freeze.freeze, &records)?;
            if header != (round, freeze.close.block, freeze.freeze, result) {
                return Err(invalid("cycle certificate differs from actual reconstructed releases"));
            }
            PublicationMutationV1::Certificate(FastCertificateReceiptV1 {
                cycle: cycle.id(),
                purpose: freeze.purpose,
                round,
                close: freeze.close.block,
                freeze: freeze.freeze,
                accepted,
                parent: parent.block,
                release_root: result.release_root,
                seed: result.seed,
            })
        }
    };
    Ok(VerifiedPublicationV1 { parent: parent.block, mutation })
}
pub(in crate::palw_state_v2) fn bind_publication(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    proof: &VerifiedPublicationV1,
) -> Result<(), PalwStateV2Error> {
    if builder.state.last_point().map(|p| p.block) != Some(proof.parent) {
        return Err(INVALID);
    }
    let round = proof.round();
    let (cycle, freeze, _) = scope(&builder.state, round,true).map_err(|_| INVALID)?;
    let (k, accepted) = match &proof.mutation {
        PublicationMutationV1::Short(r) => (key(SHORT, round), r.accepted),
        PublicationMutationV1::Share(r, seat) => ([SHARE, round.as_byte_slice(), &[*seat]].concat(), r.accepted),
        PublicationMutationV1::Certificate(r) => (key(CERT, round), r.accepted),
    };
    if accepted.block != point.block
        || accepted.blue_score != point.blue_score
        || accepted.daa_score != point.daa_score
        || builder.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE, k.clone()))
        || builder.state.fast_vss_certificate(round).map_err(|_| INVALID)?.is_some()
    {
        return Err(INVALID);
    }
    match &proof.mutation {
        PublicationMutationV1::Short(row) | PublicationMutationV1::Share(row, _) => {
            transition::write(builder, cycle.plan.lease, k, Some(row))
        }
        PublicationMutationV1::Certificate(row) => {
            if row.close != freeze.close.block || row.freeze != freeze.freeze {
                return Err(INVALID);
            }
            transition::write(builder, cycle.plan.lease, k, Some(row))
        }
    }
}
pub(super) fn owns(k: &[u8]) -> bool {
    [FREEZE, CLOSE, REVIEW_CLOSE, SHORT, SHARE, CERT].iter().any(|p| k.starts_with(p))
}
pub(super) fn owner(state: &PalwChainStateV2, k: &[u8], raw: &[u8]) -> io::Result<Hash64> {
    Ok(owner_cycle(state,k,raw)?.plan.lease)
}
fn owner_cycle(state: &PalwChainStateV2, k: &[u8], raw: &[u8]) -> io::Result<CycleVssStateV1> {
    let round = if let Some(v) = k.strip_prefix(FREEZE).or_else(|| k.strip_prefix(SHORT)).or_else(|| k.strip_prefix(CERT)) {
        Hash64::from_bytes(v.try_into().map_err(|_| invalid("bad cycle publication index"))?)
    } else if k.starts_with(CLOSE) || k.starts_with(REVIEW_CLOSE) {
        borsh::from_slice(raw)?
    } else if let Some(v) = k.strip_prefix(SHARE) {
        if v.len() != 65 || v[64] >= 4 {
            return Err(invalid("bad cycle share index"));
        }
        Hash64::from_bytes(v[..64].try_into().expect("checked share key"))
    } else {
        return Err(invalid("unknown cycle publication row"));
    };
    let freeze = state.fast_vss_freeze(round)?.ok_or_else(|| invalid("publication row lost native freeze"))?;
    let cycle = state.fast_vss_cycle(freeze.cycle)?.ok_or_else(|| invalid("publication row lost native cycle"))?;
    if (k.starts_with(CLOSE) || k.starts_with(REVIEW_CLOSE)) && k != close_index(&cycle, &freeze) {
        return Err(invalid("cycle close index substitutes its actual native block"));
    }
    Ok(cycle)
}
pub(super) fn scan<R: io::Read>(k: &[u8], r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
    if k.strip_prefix(FREEZE).is_some_and(|s| s.len() == 64) {
        return FastRoundFreezeReceiptV1::scan_native_wire_v1(r);
    }
    if k.strip_prefix(CLOSE).is_some_and(|s| s.len() == 64)
        || k.strip_prefix(REVIEW_CLOSE).is_some_and(|s| s.len() == 128) {
        return Hash64::scan_native_wire_v1(r);
    }
    if k.strip_prefix(CERT).is_some_and(|s| s.len() == 64) {
        return FastCertificateReceiptV1::scan_native_wire_v1(r);
    }
    if k.strip_prefix(SHORT).is_some_and(|s| s.len() == 64) || k.strip_prefix(SHARE).is_some_and(|s| s.len() == 65) {
        return FastPublicationPacketV1::scan_native_wire_v1(r);
    }
    Err(invalid("unknown native cycle publication key"))
}
crate::palw_native_resource_v1::native_struct!(FastRoundFreezeReceiptV1;cycle,purpose,round,close,selected_parent,preparation,qual_root,freeze,consumer_root,policy_root);
crate::palw_native_resource_v1::native_struct!(VerifiedFastFreezeV1;row);
crate::palw_native_resource_v1::native_struct!(FastPublicationPacketV1;cycle,round,accepted,payload);
crate::palw_native_resource_v1::native_struct!(FastCertificateReceiptV1;cycle,purpose,round,close,freeze,accepted,parent,release_root,seed);
crate::palw_native_resource_v1::native_struct!(VerifiedPublicationV1;parent,mutation);
impl crate::palw_native_resource_v1::NativeHeapV1 for PublicationMutationV1 {
    fn native_heap_v1(&self, c: &str) -> crate::palw_native_resource_v1::NativeCoverageV1 {
        use crate::palw_native_resource_v1::NativeHeapV1;
        match self {
            Self::Short(r) | Self::Share(r, _) => r.native_heap_v1(c),
            Self::Certificate(r) => r.native_heap_v1(c),
        }
    }
}
crate::palw_native_resource_v1::wire::wire_struct!(FastRoundFreezeReceiptV1;Hash64,u8,Hash64,PhaseCutV1,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64);
crate::palw_native_resource_v1::wire::wire_struct!(FastPublicationPacketV1;Hash64,Hash64,PhaseCutV1,Vec<u8>);
crate::palw_native_resource_v1::wire::wire_struct!(FastCertificateReceiptV1;Hash64,u8,Hash64,Hash64,Hash64,PhaseCutV1,Hash64,Hash64,[u8;32]);

pub(super) fn validate(state: &PalwChainStateV2, signatures: bool) -> io::Result<()> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    let Some(point) = state.last_point() else {
        if route.aux.keys().any(|(t, k)| *t == TABLE && owns(k)) {
            return Err(invalid("publication snapshot has no native point"));
        }
        return Ok(());
    };
    for ((table, k), raw) in route.aux.range((TABLE, FREEZE.to_vec())..) {
        if *table != TABLE || !k.starts_with(FREEZE) {
            break;
        }
        let round = Hash64::from_bytes(k[FREEZE.len()..].try_into().map_err(|_| invalid("bad freeze key"))?);
        let freeze = state.fast_vss_freeze(round)?.ok_or_else(|| invalid("missing freeze"))?;
        if raw != &borsh::to_vec(&freeze)? {
            return Err(invalid("noncanonical freeze row"));
        }
        let cycle = state.fast_vss_cycle(freeze.cycle)?.ok_or_else(|| invalid("freeze has no original cycle"))?;
        let ready = cycle.ready().ok_or_else(|| invalid("freeze has no original Ready"))?;
        resident_exec_job(state, &cycle, freeze.purpose, Some(&freeze))?;
        let q = ready.rounds[freeze.purpose as usize];
        let elapsed=state.selected_rate_clock_ms()?.ok_or_else(|| invalid("publication clock missing"))?;
        let now = if cycle.plan.listing_pair().is_some(){
            supply::selected_clock(state,&cycle.profile,elapsed)?
        }else{cycle.profile.consensus_time(elapsed).map_err(invalid)?.0};
        let start = cycle.profile.cycle_start(cycle.plan.cycle_sequence).map_err(invalid)?;
        let (_, through) = release_window(state, &cycle, freeze.purpose)?;
        let review_scope = if cycle.plan.version == 2 { Some(review::check_scope(state, &cycle)?) } else { None };
        let panel_scope = if cycle.plan.version == CyclePlanV1::INDEPENDENT && freeze.purpose == 1 {
            Some(review::independent_panel(state, &cycle, &freeze)?)
        } else { None };
        if cycle.plan.version == 2 && freeze.purpose == 0
            && state.fast_cycle_lease(cycle.plan.lease)?.is_none_or(|d| d.lease.independent()) {
            return Err(invalid("retained G14 substitutes independent PANEL"));
        }
        let service=if cycle.plan.listing_pair().is_some(){
            let lease=state.fast_cycle_lease(cycle.plan.lease)?.ok_or_else(||invalid("market publication lost lease"))?;
            Some((lease.lease.original_service_until_exclusive_daa,lease.lease.coverage_until_ms.min(cycle.expiry_ms(state)?)))
        }else{None};
        let in_time = |at: PhaseCutV1| panel_scope.is_none_or(|s|
            at.daa_score < s.original_deadline_daa && at.clock_ms < s.original_deadline_ms)
            && service.is_none_or(|(daa,ms)|at.daa_score<daa && at.clock_ms<ms);
        let review_bounds = review_scope.as_ref().map(|s| s.bounds().map_err(invalid)).transpose()?;
        let freeze_timing_valid = if cycle.plan.listing_pair().is_some(){supply::window(state,&freeze,false)?;true} else if let Some(bounds) = review_bounds {
            freeze.close.clock_ms > bounds[5] && freeze.close.clock_ms <= bounds[6]
        } else {
            freeze.close.clock_ms < if freeze.purpose == 0 { start } else { through }
                && (freeze.purpose == 0 || freeze.close.clock_ms >= start
                    .checked_add(crate::palw_fast_final600::ORIGINAL_WINDOW_MS[0])
                    .ok_or_else(|| invalid("PANEL intake overflow"))?)
        };
        if let Some(scope) = review_scope {
            let set = state.minimal_review_candidate_set(scope.claim)?.ok_or_else(|| invalid("review freeze lost original set"))?;
            if freeze.consumer_root != scope.candidate_set || freeze.policy_root != set.policy.id()
                || freeze.close.daa_score >= scope.original_deadline_daa
            { return Err(invalid("review freeze changes original candidate or deadline")); }
        }
        if q.round != round
            || q.qual_root != freeze.qual_root
            || ready.accepted.block != freeze.preparation
            || freeze.close.block == Hash64::default()
            || freeze.selected_parent == Hash64::default()
            || freeze.close.blue_score <= ready.accepted.blue_score
            || freeze.close.blue_score > point.blue_score
            || freeze.close.daa_score > point.daa_score
            || freeze.close.clock_ms > now
            || !freeze_timing_valid
            || freeze.consumer_root == Hash64::default()
            || freeze.policy_root == Hash64::default()
            || read::<Hash64>(state, close_index(&cycle, &freeze))? != Some(round)
        {
            return Err(invalid("freeze differs from actual independent Ready scope"));
        }
        let keys = role_keys(state, cycle.plan.lease)?;
        let stable = state.fast_vss_short_freeze(round)?;
        if let Some(stable) = &stable {
            packet_scope(&cycle, &freeze, stable, *point, now)?;
            if !in_time(stable.accepted) || stable.accepted.blue_score <= freeze.close.blue_score || stable.accepted.clock_ms > through
                || cycle.plan.listing_pair().is_some() && stable.accepted.clock_ms<freeze.close.clock_ms
                || review_bounds.is_some_and(|b| stable.accepted.clock_ms > b[6]) {
                return Err(invalid("short-freeze outside original publication window"));
            }
            if stable.payload.is_empty() {
                if cycle.reclaimed_at.is_none() {
                    return Err(invalid("short-freeze proof removed before payload reclamation"));
                }
            } else {
                if wire::short_header(&stable.payload)? != (round, freeze.close.block, freeze.freeze) {
                    return Err(invalid("retained short-freeze changes accepted close"));
                }
                if signatures {
                    wire::verify_short(&keys, &stable.payload)?;
                }
            }
        }
        let releases = state.fast_vss_releases(round)?;
        let (from, _) = release_window(state, &cycle, freeze.purpose)?;
        for (holder, packet) in (0..4u8)
            .filter_map(|holder| {
                read::<FastPublicationPacketV1>(state, [SHARE, round.as_byte_slice(), &[holder]].concat())
                    .transpose()
                    .map(|r| r.map(|p| (holder, p)))
            })
            .collect::<io::Result<Vec<_>>>()?
        {
            packet_scope(&cycle, &freeze, &packet, *point, now)?;
            let stable = stable.as_ref().ok_or_else(|| invalid("shares lost prior short-freeze"))?;
            if !in_time(packet.accepted) || packet.accepted.blue_score <= stable.accepted.blue_score || cycle.plan.listing_pair().is_some() && packet.accepted.clock_ms<stable.accepted.clock_ms || !(from..=through).contains(&packet.accepted.clock_ms)
                || review_bounds.is_some_and(|b| packet.accepted.clock_ms > b[7]) {
                return Err(invalid("shares precede stable freeze or differ from signed release interval"));
            }
            if packet.payload.is_empty() {
                if cycle.reclaimed_at.is_none() {
                    return Err(invalid("share proof removed before payload reclamation"));
                }
            } else {
                let share = if signatures {
                    wire::verify_release(&keys, &q, freeze.freeze, &packet.payload)?
                } else {
                    wire::decode_release(&packet.payload)?
                };
                if share.holder != holder
                    || share.round != round
                    || share.qualification != q.qual_root
                    || share.freeze != freeze.freeze
                {
                    return Err(invalid("retained share changed native holder or qualification"));
                }
            }
        }
        if let Some(cert) = state.fast_vss_certificate(round)? {
            let stable = stable.as_ref().ok_or_else(|| invalid("certificate lost short-freeze"))?;
            if !in_time(cert.accepted) || cert.cycle != cycle.id()
                || cert.round != round
                || cert.purpose != freeze.purpose
                || cert.close != freeze.close.block
                || cert.freeze != freeze.freeze
                || cert.parent == Hash64::default()
                || cert.accepted.block == Hash64::default()
                || cert.accepted.blue_score <= stable.accepted.blue_score
                || cert.accepted.blue_score > point.blue_score
                || cert.accepted.daa_score > point.daa_score
                || !(from..=through).contains(&cert.accepted.clock_ms)
                || cert.accepted.clock_ms > now
                || review_bounds.is_some_and(|b| cert.accepted.clock_ms <= b[7])
                || review_scope.is_some_and(|s| cert.accepted.daa_score >= s.original_deadline_daa)
                || releases.len() < 3
                || releases.iter().any(|r| r.accepted.blue_score >= cert.accepted.blue_score
                    || service.is_some() && (r.accepted.clock_ms>cert.accepted.clock_ms || r.accepted.daa_score>cert.accepted.daa_score))
            {
                return Err(invalid("certificate differs from actually preceding native releases"));
            }
            if signatures && cycle.reclaimed_at.is_none() {
                let payloads: Vec<_> = releases.iter().map(|r| r.payload.as_slice()).collect();
                let recovered = wire::reconstruct(&q, freeze.freeze, &payloads)?;
                if recovered.seed != cert.seed || recovered.release_root != cert.release_root {
                    return Err(invalid("certificate seed is not the native share reconstruction"));
                }
            }
        }
    }
    for ((table, k), raw) in route.aux.range((TABLE, PREFIX.to_vec())..) {
        if *table != TABLE || !k.starts_with(PREFIX) {
            break;
        }
        if owns(k) {
            owner(state, k, raw)?;
        }
    }
    Ok(())
}
fn packet_scope(
    cycle: &CycleVssStateV1,
    freeze: &FastRoundFreezeReceiptV1,
    packet: &FastPublicationPacketV1,
    point: PalwBlockContextV2,
    now: u64,
) -> io::Result<()> {
    if packet.cycle != cycle.id()
        || packet.round != freeze.round
        || packet.accepted.block == Hash64::default()
        || packet.accepted.blue_score > point.blue_score
        || packet.accepted.daa_score > point.daa_score
        || packet.accepted.clock_ms > now
    {
        return Err(invalid("publication packet changed accepted scope"));
    }
    Ok(())
}
pub(super) fn check_delta(state: &PalwChainStateV2, delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    for e in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = e else { continue };
        if !owns(k) {
            continue;
        }
        if k.starts_with(SHORT) || k.starts_with(SHARE) {
            let next: FastPublicationPacketV1 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            if let Some(old) = old {
                let mut prior: FastPublicationPacketV1 = borsh::from_slice(old).map_err(|_| INVALID)?;
                if prior.payload.is_empty() || !next.payload.is_empty() {
                    return Err(INVALID);
                }
                prior.payload.clear();
                if prior != next {
                    return Err(INVALID);
                }
            } else if next.payload.is_empty()
                || next.accepted.block != delta.point.block
                || next.accepted.blue_score != delta.point.blue_score
                || next.accepted.daa_score != delta.point.daa_score
            {
                return Err(INVALID);
            }
        } else {
            if old.is_some() || new.is_none() {
                return Err(INVALID);
            }
            if k.starts_with(FREEZE) {
                let row: FastRoundFreezeReceiptV1 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
                if row.close.block != delta.point.block
                    || row.close.blue_score != delta.point.blue_score
                    || row.close.daa_score != delta.point.daa_score
                {
                    return Err(INVALID);
                }
                let parent = delta
                    .entries
                    .iter()
                    .find_map(|e| match e {
                        PalwDeltaEntryV2::LastPoint { old: Some(p), .. } => Some(*p),
                        _ => None,
                    })
                    .ok_or(INVALID)?;
                if row.selected_parent != parent.block {
                    return Err(INVALID);
                }
            } else if k.starts_with(CERT) {
                let row: FastCertificateReceiptV1 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
                if row.accepted.block != delta.point.block
                    || row.accepted.blue_score != delta.point.blue_score
                    || row.accepted.daa_score != delta.point.daa_score
                {
                    return Err(INVALID);
                }
            }
        }
    }
    let _ = state;
    Ok(())
}
/// Reauthenticate only new publication entries, after the exact destination
/// snapshot and its independently checked native clock have been materialized.
pub(super) fn finish_delta(state: &PalwChainStateV2, delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    if state.last_point() != Some(&delta.point) {
        return Ok(());
    }
    if !delta.entries.iter().any(|e| {
        matches!(e,PalwDeltaEntryV2::KernelRouteRow{
        table:TABLE,key:k,old:None,new:Some(_)} if owns(k))
    }) {
        return Ok(());
    }
    let (parent, _, new_elapsed) = super::validation::delta_clock(delta)?;
    for e in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old: None, new: Some(raw) } = e else { continue };
        if !owns(k) {
            continue;
        }
        let cycle=owner_cycle(state,k,raw).map_err(|_|INVALID)?;
        let lease=cycle.plan.lease;
        let original = state.fast_cycle_lease(lease).map_err(|_| INVALID)?.ok_or(INVALID)?;
        let raw_clock=original.profile.consensus_time(new_elapsed).map_err(|_| INVALID)?.0;
        let expected_clock=if cycle.plan.listing_pair().is_some(){
            if (k.starts_with(SHORT)||k.starts_with(SHARE)||k.starts_with(CERT)) &&
                (raw_clock>=original.lease.coverage_until_ms.min(cycle.expiry_ms(state).map_err(|_|INVALID)?) ||
                 delta.point.daa_score>=original.lease.original_service_until_exclusive_daa){return Err(INVALID)}
            supply::replay_clock(state,&original.profile,&delta.entries,new_elapsed)?
        }else{raw_clock};
        if k.starts_with(FREEZE) {
            let row: FastRoundFreezeReceiptV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            if original.lease.version == crate::palw_fast_final600::cycle::CycleLeaseV1::CERTIFIED_SUCCESSOR {
                let cycle = state.fast_vss_cycle(row.cycle).map_err(|_| INVALID)?.ok_or(INVALID)?;
                resident_exec_job(state, &cycle, row.purpose, Some(&row)).map_err(|_| INVALID)?;
            }
            if row.selected_parent != parent.block || row.close != PhaseCutV1::at(delta.point, ConsensusTimeMs(expected_clock)) {
                return Err(INVALID);
            }
        } else if k.starts_with(SHORT) || k.starts_with(SHARE) {
            let packet: FastPublicationPacketV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            if packet.accepted != PhaseCutV1::at(delta.point, ConsensusTimeMs(expected_clock)) {
                return Err(INVALID);
            }
            let (_, freeze, qualified) = scope(state, packet.round,false).map_err(|_| INVALID)?;
            let keys = role_keys(state, lease).map_err(|_| INVALID)?;
            if k.starts_with(SHORT) {
                wire::verify_short(&keys, &packet.payload).map_err(|_| INVALID)?;
            } else {
                wire::verify_release(&keys, &qualified, freeze.freeze, &packet.payload).map_err(|_| INVALID)?;
            }
        } else if k.starts_with(CERT) {
            let row: FastCertificateReceiptV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            if row.parent != parent.block || row.accepted != PhaseCutV1::at(delta.point, ConsensusTimeMs(expected_clock)) {
                return Err(INVALID);
            }
            let (_, freeze, qualified) = scope(state, row.round,false).map_err(|_| INVALID)?;
            let releases = state.fast_vss_releases(row.round).map_err(|_| INVALID)?;
            let packets: Vec<_> = releases.iter().map(|r| r.payload.as_slice()).collect();
            let reconstructed = wire::reconstruct(&qualified, freeze.freeze, &packets).map_err(|_| INVALID)?;
            if reconstructed.seed != row.seed || reconstructed.release_root != row.release_root {
                return Err(INVALID);
            }
        }
    }
    Ok(())
}
pub(super) fn reclaim(builder: &mut TransitionBuilder<'_>, cycle: &CycleVssStateV1) -> Result<(), PalwStateV2Error> {
    for round in cycle.round_refs(&builder.state).map_err(|_| INVALID)? {
        let mut keys = vec![key(SHORT, round.id())];
        keys.extend((0..4u8).map(|seat| [SHARE, round.id().as_byte_slice(), &[seat]].concat()));
        for k in keys {
            if let Some(mut row) = read::<FastPublicationPacketV1>(&builder.state, k.clone()).map_err(|_| INVALID)? {
                if row.payload.is_empty() {
                    continue;
                }
                row.payload.clear();
                transition::write(builder, cycle.plan.lease, k, Some(&row))?;
            }
        }
    }
    Ok(())
}

pub fn certificate_from_route(
    route:&crate::palw_kernel_route_v1::PalwKernelRouteStateV1,round:Hash64,
)->io::Result<Option<FastCertificateReceiptV1>> {
    let Some(raw)=route.aux.get(&(TABLE,key(CERT,round))) else{return Ok(None)};
    let cert:FastCertificateReceiptV1=borsh::from_slice(raw)?;
    if cert.round!=round||cert.purpose>1||cert.accepted.block==Hash64::default(){
        return Err(invalid("native certificate row changes its scope"));
    }
    Ok(Some(cert))
}

type ListingRoute = crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
pub(in crate::palw_state_v2) fn listing_freeze_from_route(r:&ListingRoute,id:Hash64)->io::Result<Option<FastRoundFreezeReceiptV1>> {
    let Some(raw)=r.aux.get(&(TABLE,key(FREEZE,id))) else{return Ok(None)};
    let f:FastRoundFreezeReceiptV1=borsh::from_slice(raw)?;
    if f.round!=id || f.purpose>1 || f.freeze!=f.commitment(){return Err(invalid("listing freeze commitment mismatch"))}
    Ok(Some(f))
}
pub(in crate::palw_state_v2) fn listing_shares_from_route(r:&ListingRoute,id:Hash64)->io::Result<Vec<FastPublicationPacketV1>>{
    (0..4u8).filter_map(|i|r.aux.get(&(TABLE,[SHARE,id.as_byte_slice(),&[i]].concat())).map(|v|borsh::from_slice(v))).collect()
}
pub(in crate::palw_state_v2) fn listing_publication_keys(s:&PalwChainStateV2,id:Hash64)->io::Result<Vec<Vec<u8>>>{
    let mut keys=vec![key(FREEZE,id),key(SHORT,id),key(CERT,id)];
    if let Some(f)=s.fast_vss_freeze(id)? {
        keys.push([REVIEW_CLOSE,f.close.block.as_byte_slice(),id.as_byte_slice()].concat());
    }
    keys.extend((0..4u8).map(|i|[SHARE,id.as_byte_slice(),&[i]].concat()));
    Ok(keys)
}
pub(in crate::palw_state_v2) fn freeze_listing(b:&mut TransitionBuilder<'_>,point:&PalwBlockContextV2,
    round:Hash64,policy_root:Hash64,consumer_root:Hash64,now:u64)->Result<(),PalwStateV2Error>{
    let (cycle,purpose)=b.state.fast_vss_round(round).map_err(|_|INVALID)?.ok_or(INVALID)?;
    let ready=cycle.ready().ok_or(INVALID)?;
    if cycle.plan.listing_pair().is_none() || cycle.reclaimed_at.is_some() || point.blue_score<=ready.accepted.blue_score
        || b.state.fast_vss_freeze(round).map_err(|_|INVALID)?.is_some()
        || consumer_root==Hash64::default() || policy_root==Hash64::default() {return Err(INVALID)}
    let mut f=FastRoundFreezeReceiptV1 {
        cycle:cycle.id(),purpose,round,close:PhaseCutV1::at(*point,ConsensusTimeMs(now)),
        selected_parent:b.state.last_point().ok_or(INVALID)?.block,
        preparation:ready.accepted.block,qual_root:ready.rounds[usize::from(purpose)].qual_root,
        freeze:Hash64::default(),consumer_root,policy_root,
    };
    f.freeze=f.commitment();
    supply::window(&b.state,&f,true).map_err(|_|INVALID)?;
    let idx=close_index(&cycle,&f);
    if b.state.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE,idx.clone())){return Err(INVALID)}
    transition::write(b,cycle.plan.lease,key(FREEZE,round),Some(&f))?;
    transition::write(b,cycle.plan.lease,idx,Some(&round))
}
