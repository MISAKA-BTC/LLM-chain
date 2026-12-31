//! Actual accepted replay sources for the two minimal-review roles.
use crate::{
    Hash64,
    block::Block,
    palw_gc2::{CertificationSubject, WorkContext},
    palw_minimal_review_v1::ReviewRoleV1,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::qf1_terminal_carrier::HistoryWork,
};
use std::io;
fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn history_error(error: crate::palw_native_resource_v1::NativeDecodeErrorV1<&'static str>) -> io::Error {
    match error {
        crate::palw_native_resource_v1::NativeDecodeErrorV1::Decode(reason) => invalid(reason),
        crate::palw_native_resource_v1::NativeDecodeErrorV1::Resource(reason) => {
            io::Error::new(io::ErrorKind::WouldBlock, reason.to_string())
        }
    }
}
/// Parent and prospective inclusion use the same upper bounds. The DAA
/// limit is inclusive. Both millisecond cutoffs are exclusive.
pub fn replay_window_open(
    assigned: &crate::palw_minimal_review_v1::MinimalAllocationV1,
    allocated_ms: u64,
    response_timeout_ms: u64,
    daa: u64,
    now_ms: u64,
) -> io::Result<bool> {
    let end = allocated_ms.checked_add(response_timeout_ms).ok_or_else(|| invalid("role timeout overflows"))?;
    Ok(daa <= assigned.original_deadline_daa && now_ms < assigned.original_deadline_ms && now_ms < end)
}

pub fn replay_locator(
    state: &PalwChainStateV2,
    claim: Hash64,
    role: ReviewRoleV1,
    allocation: Hash64,
) -> io::Result<Option<(Hash64, Hash64)>> {
    let Some(set) = state.minimal_review_candidate_set(claim)? else { return Ok(None) };
    let Some((assigned, allocated_ms)) = state.minimal_review_allocation_with_clock(claim, role)? else { return Ok(None) };
    let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
    let clock = state.minimal_review_frozen_clock(claim)?.ok_or_else(|| invalid("minimal replay lost frozen clock"))?;
    let elapsed = state.selected_rate_clock_ms()?.ok_or(io::ErrorKind::WouldBlock)?;
    let offer = state.minimal_review_original_offer(claim)?.ok_or_else(|| invalid("minimal replay lost original offer"))?;
    let lease = state.fast_cycle_lease(offer.offer.lease)?.ok_or_else(|| invalid("minimal replay lost original lease"))?;
    let now = lease.profile.origin_ms.checked_add(elapsed).ok_or_else(|| invalid("minimal replay native clock overflow"))?;
    if assigned.id() != allocation
        || assigned.role != role
        || assigned.candidate_set != set.id()
        || assigned.original_deadline_ms != set.original_deadline_ms
        || assigned.original_deadline_daa != set.original_deadline_daa
    {
        return Err(invalid("minimal replay changes its actual original role allocation"));
    }
    // A child can advance Blue at the same DAA. Do not discard this seat
    // at equality or turn an expired seat into a new replay reservation.
    if now < clock
        || !replay_window_open(&assigned, allocated_ms, set.policy.response_timeout_ms, point.daa_score, now)?
        || state.minimal_work_fault(claim)?.is_some()
    {
        return Ok(None);
    }
    let source = state.gc2_original_source(claim)?.ok_or_else(|| invalid("minimal replay lost authenticated Original"))?;
    if source.subject.original_id != claim
        || source.original_block != set.source.original_block
        || source.work.registration_id != set.source.registration_id
        || source.subject.work_key != set.source.work_key
        || source.subject.roots != set.source.four_roots
        || source.subject.original_id != set.source.result_commitment
    {
        return Err(invalid("minimal replay changes original committed result or numerical job"));
    }
    Ok(Some((source.original_block, source.work.execution_anchor)))
}
pub struct ReplayWorkV1 {
    pub history: HistoryWork,
    pub meter: crate::palw_canonical_ccu_v1::CanonicalMeterPolicyV1,
    pub context: WorkContext,
    pub subject: CertificationSubject,
    pub original_block: Hash64,
    pub claim: Hash64,
    pub role: ReviewRoleV1,
    pub allocation: Hash64,
}
impl ReplayWorkV1 {
    pub fn read(
        state: &PalwChainStateV2,
        claim: Hash64,
        role: ReviewRoleV1,
        allocation: Hash64,
        original: &Block,
        close: &Block,
    ) -> io::Result<Option<Self>> {
        let Some((origin, exec)) = replay_locator(state, claim, role, allocation)? else { return Ok(None) };
        if original.hash() != origin || close.hash() != exec {
            return Err(invalid("minimal replay historical body changed native locator"));
        }
        let Some(history) =
            HistoryWork::for_minimal_review_v2(state, claim, role, allocation, original, close).map_err(|error| match error {
                crate::palw_native_resource_v1::NativeDecodeErrorV1::Decode(reason) => invalid(reason),
                crate::palw_native_resource_v1::NativeDecodeErrorV1::Resource(reason) => {
                    io::Error::new(io::ErrorKind::WouldBlock, reason.to_string())
                }
            })?
        else {
            return Ok(None);
        };
        let source = state.gc2_original_source(claim)?.ok_or_else(|| invalid("minimal replay source changed"))?;
        let offer = state.minimal_review_original_offer(claim)?.ok_or_else(|| invalid("minimal replay offer changed"))?;
        let lease = state.fast_cycle_lease(offer.offer.lease)?.ok_or_else(|| invalid("minimal replay profile changed"))?;
        let meter = lease
            .profile
            .meter
            .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "minimal replay has no adopted canonical meter"))?;
        Ok(Some(Self {
            history,
            meter,
            context: source.work,
            subject: source.subject,
            original_block: origin,
            claim,
            role,
            allocation,
        }))
    }
}

/// Locator for an actually accepted v2 Original. This is a read-only source;
/// the owner's accounting signature and both review approvals remain separate.
pub fn original_locator(state: &PalwChainStateV2, claim: Hash64) -> io::Result<Option<(Hash64, Hash64)>> {
    let Some(offer) = state.minimal_review_original_offer(claim)? else { return Ok(None) };
    let Some(terms) = offer.offer.review.as_ref() else { return Ok(None) };
    terms.validate()?;
    let source = state.gc2_original_source(claim)?.ok_or_else(|| invalid("minimal Original lost actual native source"))?;
    if source.subject.original_id != claim || source.work.registration_id == Hash64::default() {
        return Err(invalid("minimal Original source identity differs"));
    }
    Ok(Some((source.original_block, source.work.execution_anchor)))
}
/// Read-only scalar projection of the existing checked Original source.
/// This display has no decoder, public constructor, or admission authority.
pub struct OriginalObservationV1 {
    original_block: Hash64,
    work_key: Hash64,
    execution_anchor: Hash64,
    exec_slot: u64,
    reservation: Hash64,
    open_daa: u64,
}
impl OriginalObservationV1 {
    pub fn original_block(&self) -> Hash64 {
        self.original_block
    }
    pub fn work_key(&self) -> Hash64 {
        self.work_key
    }
    pub fn execution_anchor(&self) -> Hash64 {
        self.execution_anchor
    }
    pub fn exec_slot(&self) -> u64 {
        self.exec_slot
    }
    pub fn reservation(&self) -> Hash64 {
        self.reservation
    }
    pub fn open_daa(&self) -> u64 {
        self.open_daa
    }
}
/// Remains available before owner work-facts admission and after its deadline;
/// only the retained Original and its exact accepted v2 offer are read.
pub fn original_observation(state: &PalwChainStateV2, claim: Hash64) -> io::Result<Option<OriginalObservationV1>> {
    let Some((original_block, execution_anchor)) = original_locator(state, claim)? else {
        return Ok(None);
    };
    let source = state.gc2_original_source(claim)?.ok_or_else(|| invalid("minimal observation lost actual native source"))?;
    Ok(Some(OriginalObservationV1 {
        original_block,
        work_key: source.subject.work_key,
        execution_anchor,
        exec_slot: source.work.exec_slot,
        reservation: source.reservation,
        open_daa: source.open_daa,
    }))
}
pub struct OriginalReplayWorkV1 {
    pub history: HistoryWork,
    pub meter: crate::palw_canonical_ccu_v1::CanonicalMeterPolicyV1,
    pub context: WorkContext,
    pub subject: CertificationSubject,
    pub original_block: Hash64,
    pub claim: Hash64,
    pub offer: Hash64,
    pub lease: Hash64,
    pub owner: [u8; 2592],
    pub miner_operator: Hash64,
}
impl OriginalReplayWorkV1 {
    pub fn read(state: &PalwChainStateV2, claim: Hash64, original: &Block, close: &Block) -> io::Result<Option<Self>> {
        let Some((origin, exec)) = original_locator(state, claim)? else { return Ok(None) };
        if original.hash() != origin || close.hash() != exec {
            return Err(invalid("minimal owner replay changed native history"));
        }
        let offer = state.minimal_review_original_offer(claim)?.ok_or_else(|| invalid("minimal Original offer disappeared"))?;
        let terms = offer.offer.review.as_ref().ok_or_else(|| invalid("minimal Original terms disappeared"))?;
        let lease = state.fast_cycle_lease(offer.offer.lease)?.ok_or_else(|| invalid("minimal Original lease disappeared"))?;
        let now = lease
            .profile
            .origin_ms
            .checked_add(state.selected_rate_clock_ms()?.ok_or(io::ErrorKind::WouldBlock)?)
            .ok_or_else(|| invalid("minimal Original clock overflow"))?;
        if now >= terms.original_deadline_ms
            || state.last_point().ok_or(io::ErrorKind::WouldBlock)?.daa_score >= terms.original_deadline_daa
        {
            return Ok(None);
        }
        let snapshot = state
            .minimal_review_candidate_snapshot(terms.candidate_snapshot)?
            .ok_or_else(|| invalid("minimal Original lost its pre-EXEC candidate source"))?;
        let Some(history) = HistoryWork::for_minimal_original_v2(state, claim, original, close).map_err(history_error)? else {
            return Ok(None);
        };
        let source = state.gc2_original_source(claim)?.ok_or_else(|| invalid("minimal Original source changed"))?;
        let meter = lease.profile.meter.ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "canonical meter unavailable"))?;
        Ok(Some(Self {
            history,
            meter,
            context: source.work,
            subject: source.subject,
            original_block: origin,
            claim,
            offer: offer.id(),
            lease: offer.offer.lease,
            owner: offer.offer.job.owner,
            miner_operator: snapshot.miner_operator,
        }))
    }
}
pub struct FinalWorkV1 {
    pub claim: Hash64,
    pub offer: Hash64,
    pub lease: Hash64,
    pub parent: Hash64,
    pub candidate_daa: u64,
    pub terms: crate::palw_tb1::qf1_work_carrier::FinalPacketTerms,
    pub payloads: [Vec<u8>; 3],
}
impl FinalWorkV1 {
    pub fn read(
        params: &crate::config::params::Params,
        state: &PalwChainStateV2,
        claim: Hash64,
        candidate_daa: u64,
        original: &Block,
        close: &Block,
    ) -> io::Result<Option<Self>> {
        Self::read_with_history(params, state, claim, candidate_daa, |_, _| Ok((original.clone(), close.clone())))
    }

    /// Check the selected approval once before fetching either retained body.
    /// A live Original still awaiting review needs no historical I/O on a Final turn.
    pub fn read_with_history(
        params: &crate::config::params::Params,
        state: &PalwChainStateV2,
        claim: Hash64,
        candidate_daa: u64,
        load: impl FnOnce(Hash64, Hash64) -> io::Result<(Block, Block)>,
    ) -> io::Result<Option<Self>> {
        use crate::palw_tb1::qf1_work_carrier::{FINAL_TAG, FinalPacketTerms, TAG, resolve_final_work};
        if state.verified_minimal_approval(claim)?.is_none() {
            return Ok(None);
        }
        let Some((origin, exec)) = original_locator(state, claim)? else { return Ok(None) };
        let source = state.gc2_original_source(claim)?.ok_or_else(|| invalid("minimal Final source missing"))?;
        // The selected full-width owner suppresses all payers. Re-read on
        // every turn so a disconnected Final can resume its original group.
        if state.gc2_final_attempt_owner(source.subject.attempt)?.is_some() {
            return Ok(None);
        }
        let (original, close) = load(origin, exec)?;
        let (original, close) = (&original, &close);
        if origin != original.hash() || exec != close.hash() {
            return Err(invalid("minimal Final history locator differs"));
        }
        let Some(history) = HistoryWork::for_minimal_original_v2(state, claim, original, close).map_err(history_error)? else {
            return Ok(None);
        };
        let tokens = history.selected_gc2_replay_tokens(source.subject.attempt, source.subject.work_key)?;
        let job = tokens
            .get(crate::palw_gc2::runtime::SEED_TOKENS as usize..)
            .ok_or_else(|| invalid("minimal Final job opening missing"))?;
        let mut disclosure = TAG.to_vec();
        for token in job {
            disclosure.extend_from_slice(&token.to_le_bytes());
        }
        let job_source =
            crate::palw_model_market_v1::moe2::award_reference::Moe2AwardSource::from_transactions(original.transactions.iter())
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.reason()))?;
        let parent = state.last_point().ok_or(io::ErrorKind::WouldBlock)?.block;
        let work =
            resolve_final_work(&source.work.network_id.as_bytes(), state, job_source, close, original, &disclosure[TAG.len()..])
                .map_err(|e| io::Error::other(format!("minimal Final disclosure: {e:?}")))?;
        let Some(marker) = crate::palw_state_v2::Qf1TerminalUpdate::fow1_final_marker(
            state,
            parent,
            candidate_daa,
            &work,
            params.palw_current_protocol_cut(),
        ) else {
            return Ok(None);
        };
        let terms = FinalPacketTerms::from_review(state, job_source.reference, candidate_daa, marker)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let offer = state.minimal_review_original_offer(claim)?.ok_or_else(|| invalid("minimal Final original offer missing"))?;
        Ok(Some(Self {
            claim,
            offer: offer.id(),
            lease: offer.offer.lease,
            parent,
            candidate_daa,
            terms,
            payloads: [FINAL_TAG.to_vec(), job_source.reference.encode().to_vec(), disclosure],
        }))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize)]
pub struct OwnerScopeV1 {
    pub claim: Hash64,
    pub original_block: Hash64,
    pub offer: Hash64,
    pub lease: Hash64,
    pub owner: [u8; 2592],
    pub registration_id: Hash64,
    pub network: Hash64,
    pub profile: Hash64,
    pub miner_operator: Hash64,
}
pub fn owner_scope(state: &PalwChainStateV2, claim: Hash64) -> io::Result<Option<OwnerScopeV1>> {
    let Some((original_block, _)) = original_locator(state, claim)? else { return Ok(None) };
    let offer = state.minimal_review_original_offer(claim)?.ok_or_else(|| invalid("owner scope lost actual offer"))?;
    let terms = offer.offer.review.as_ref().ok_or_else(|| invalid("owner scope lost v2 terms"))?;
    let lease = state.fast_cycle_lease(offer.offer.lease)?.ok_or_else(|| invalid("owner scope lost actual lease"))?;
    let now = lease
        .profile
        .origin_ms
        .checked_add(state.selected_rate_clock_ms()?.ok_or(io::ErrorKind::WouldBlock)?)
        .ok_or_else(|| invalid("owner scope clock overflow"))?;
    if now >= terms.original_deadline_ms
        || state.last_point().ok_or(io::ErrorKind::WouldBlock)?.daa_score >= terms.original_deadline_daa
    {
        return Ok(None);
    }
    let snapshot = state
        .minimal_review_candidate_snapshot(terms.candidate_snapshot)?
        .ok_or_else(|| invalid("owner scope lost historical candidate snapshot"))?;
    let source = state.gc2_original_source(claim)?.ok_or_else(|| invalid("owner scope lost Original source"))?;
    Ok(Some(OwnerScopeV1 {
        claim,
        original_block,
        offer: offer.id(),
        lease: offer.offer.lease,
        owner: offer.offer.job.owner,
        registration_id: source.work.registration_id,
        network: offer.offer.network,
        profile: offer.offer.profile,
        miner_operator: snapshot.miner_operator,
    }))
}

/// Initial supply retains the actual replay geometry after approval. It does
/// not synthesize a public-window receipt; both ordinary paid carriers must land.
pub struct SupplyWorkV1 {
    pub claim: Hash64,
    pub offer: Hash64,
    pub lease: Hash64,
    pub parent: Hash64,
    pub candidate_daa: u64,
    pub deadline_exclusive: u64,
    pub maximum_probe_bytes: u64,
    pub maximum_pair_fee_sompi: u64,
    pub coordinates: Vec<crate::palw_tb1::panel_material::PublicOpening>,
    pub history: HistoryWork,
    pub reference: crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
}
impl SupplyWorkV1 {
    pub fn read(
        params: &crate::config::params::Params,
        state: &PalwChainStateV2,
        claim: Hash64,
        candidate_daa: u64,
        original: &Block,
        close: &Block,
    ) -> io::Result<Option<Self>> {
        let coordinates = state.minimal_supply_probe_coordinates(claim)?;
        if coordinates.is_empty() {
            return Ok(None);
        }
        let Some((origin, exec)) = original_locator(state, claim)? else { return Ok(None) };
        if original.hash() != origin || close.hash() != exec {
            return Err(invalid("startup supply changed actual historical source"));
        }
        let set = state.minimal_review_candidate_set(claim)?.ok_or_else(|| invalid("startup supply lost independent review"))?;
        if state.verified_minimal_approval(claim)?.is_none() {
            return Err(invalid("startup supply precedes native dual approval"));
        }
        let offer = state.minimal_review_original_offer(claim)?.ok_or_else(|| invalid("startup supply lost original offer"))?;
        if params.palw_fast_final600_at(candidate_daa).is_none_or(|p| p.id() != offer.offer.profile) {
            return Ok(None);
        }
        let Some(history) = HistoryWork::for_minimal_original_v2(state, claim, original, close).map_err(history_error)? else {
            return Ok(None);
        };
        let reference =
            crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference::from_transactions(original.transactions.iter())
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.reason()))?;
        let deadline = state.qf1_hard_end(claim).ok_or_else(|| invalid("startup supply lost original finite evidence deadline"))?;
        if candidate_daa >= deadline || reference.claim != claim {
            return Ok(None);
        }
        Ok(Some(Self {
            claim,
            offer: offer.id(),
            lease: offer.offer.lease,
            parent: state.last_point().ok_or(io::ErrorKind::WouldBlock)?.block,
            candidate_daa,
            deadline_exclusive: deadline,
            maximum_probe_bytes: set.policy.supply.max_probe_bytes,
            maximum_pair_fee_sompi: set.policy.supply.max_probe_fee_sompi,
            coordinates,
            history,
            reference,
        }))
    }
    pub fn payloads(&self, coordinate: crate::palw_tb1::panel_material::PublicOpening, opening: &[u8]) -> io::Result<[Vec<u8>; 2]> {
        if !self.coordinates.contains(&coordinate)
            || coordinate.tile.is_some()
            || opening.len() as u64 > self.maximum_probe_bytes
            || crate::palw_tb1::panel_material::authenticate_direct_opening(&self.history, coordinate, None, opening).is_none()
        {
            return Err(invalid("startup supply is not the selected actual committed root opening"));
        }
        let packet =
            coordinate.supplied_packet(self.claim, opening).ok_or_else(|| invalid("startup opening exceeds carrier bounds"))?;
        Ok([packet, self.reference.encode().to_vec()])
    }
}

/// Local objective evidence discovery remains open under the actual six-hour
/// window or a timely unresolved filing, without reopening owner signing.
pub struct FactsWorkV1 {
    pub claim: Hash64,
    pub offer: Hash64,
    pub lease: Hash64,
    pub parent: Hash64,
    pub candidate_daa: u64,
    pub deadline_exclusive: u64,
    pub history: HistoryWork,
    pub facts: crate::palw_canonical_ccu_v1::CanonicalExecutionFactsV1,
    pub program: std::sync::Arc<Vec<u8>>,
}
impl FactsWorkV1 {
    pub fn read(
        params: &crate::config::params::Params,
        state: &PalwChainStateV2,
        claim: Hash64,
        candidate_daa: u64,
        original: &Block,
        close: &Block,
    ) -> io::Result<Option<Self>> {
        if state.minimal_work_fault(claim)?.is_some()
            || state.minimal_failed_review(claim)?.is_some()
            || state.fast_final_payload_release(claim)?.is_some()
        {
            return Ok(None);
        }
        let Some(set) = state.minimal_review_candidate_set(claim)? else { return Ok(None) };
        let Some((origin, exec)) = original_locator(state, claim)? else { return Ok(None) };
        if original.hash() != origin || close.hash() != exec {
            return Err(invalid("CCU evidence changes actual historical source"));
        }
        let offer = state.minimal_review_original_offer(claim)?.ok_or_else(|| invalid("CCU evidence lost original offer"))?;
        let lease = state.fast_cycle_lease(offer.offer.lease)?.ok_or_else(|| invalid("CCU evidence lost original lease"))?;
        if params.palw_fast_final600_at(candidate_daa).is_none_or(|p| p.id() != offer.offer.profile) {
            return Ok(None);
        }
        let now = lease
            .profile
            .origin_ms
            .checked_add(state.selected_rate_clock_ms()?.ok_or(io::ErrorKind::WouldBlock)?)
            .ok_or_else(|| invalid("CCU evidence selected clock overflow"))?;
        let allowed = match state.fast_public_window(claim)? {
            Some(window) => window.contains(now) || state.fast_court_window(claim)?.is_some_and(|w| w.noticed && w.filing_open()),
            None => now < set.original_deadline_ms && candidate_daa <= set.original_deadline_daa,
        };
        if !allowed || candidate_daa >= lease.lease.original_evidence_until_exclusive_daa {
            return Ok(None);
        }
        let facts = state.minimal_review_facts(claim)?.ok_or_else(|| invalid("CCU evidence lost original signed facts"))?;
        let checked = state.verify_retained_canonical_job_work(claim, &facts)?;
        if checked.binding() != set.source.work {
            return Err(invalid("CCU evidence source accounting changed"));
        }
        let Some(history) = HistoryWork::for_minimal_original_v2(state, claim, original, close).map_err(history_error)? else {
            return Ok(None);
        };
        let record = state
            .tir_class_v1(&set.source.model)
            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "CCU evidence retained TIR unavailable"))?;
        record.check_program_v1().map_err(invalid)?;
        Ok(Some(Self {
            claim,
            offer: offer.id(),
            lease: offer.offer.lease,
            parent: state.last_point().ok_or(io::ErrorKind::WouldBlock)?.block,
            candidate_daa,
            deadline_exclusive: lease.lease.original_evidence_until_exclusive_daa,
            history,
            facts,
            program: record.program.clone(),
        }))
    }
}

#[test]
fn selected_review_allows_same_daa_and_closes_at_the_first_ms_boundary() {
    let (_, seats, _) = crate::palw_minimal_review_v1::test_candidate_fixture([[1; 2592], [2; 2592]]);
    for seat in seats {
        let daa = seat.original_deadline_daa;
        let end = seat.original_deadline_ms;
        assert!(replay_window_open(&seat, end - 20, 30, daa, end - 1).unwrap());
        assert!(!replay_window_open(&seat, end - 20, 30, daa + 1, end - 1).unwrap());
        assert!(!replay_window_open(&seat, end - 20, 30, daa, end).unwrap());
        assert!(replay_window_open(&seat, 200, 30, daa, 229).unwrap());
        assert!(!replay_window_open(&seat, 200, 30, daa, 230).unwrap());
        assert!(replay_window_open(&seat, u64::MAX, 30, daa, 230).is_err());
    }
}
