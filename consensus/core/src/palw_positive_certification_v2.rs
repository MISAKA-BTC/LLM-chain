//! Native P-subject data and bounded codec. Only selected-verifier approval
//! under the adopted honest-stake premise (f<=0.25) authenticates Gate C. Neither
//! signatures, hashes, stored status nor matching local replay prove computation
//! or authorize a payment. Old S/K/V/PublicCheck/Reproduced are never decoded here.
use crate::{
    palw_kernel_route_v1::palw_kernel_bond_id_v1,
    palw_security_certification_v1::PalwSecurityCertificationPolicyV1,
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2},
};
use borsh::{BorshDeserialize, BorshSerialize};
use misaka_palw_positive_contract::{
    ContractError, assignment::AssignmentId, certification::*, identity::*, messages::MinerResultCommit, rows::*,
};
pub const POSITIVE_CERTIFICATION_TABLE_V2: u8 = 136;
pub const POSITIVE_CERTIFICATION_PREFIX_V2: u8 = b'P';
pub const MAX_POSITIVE_DRAW_POSITIONS_V2: u16 = 75;
pub const MAX_POSITIVE_CERTIFICATION_ROW_BYTES_V2: usize = 1 << 20;
pub(crate) fn p_hash<T: BorshSerialize>(domain: &[u8], value: &T) -> Digest {
    struct Writer(blake2b_simd::State);
    impl std::io::Write for Writer {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.update(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut w = Writer(blake2b_simd::Params::new().hash_length(64).key(domain).to_state());
    value.serialize(&mut w).expect("canonical P data serializes");
    Digest(w.0.finalize().as_bytes().try_into().expect("64"))
}
pub fn positive_certification_key_v2(subject: Digest) -> Vec<u8> {
    positive_subject_key_v2(subject).to_vec()
}
pub(crate) fn positive_subject_key_v2(subject: Digest) -> [u8; 65] {
    let mut key = [POSITIVE_CERTIFICATION_PREFIX_V2; 65];
    key[1..].copy_from_slice(&subject.0);
    key
}
/// Point lookup in the shared S/K/V/N/P table. Own the temporary key
/// before allocation; the returned bytes remain borrowed from rooted state.
pub(crate) fn positive_certification_row_bytes_v2(
    state: &PalwChainStateV2,
    subject: Digest,
) -> Result<Option<&[u8]>, crate::palw_native_resource_v1::NativeCoverageV1> {
    use crate::palw_native_resource_v1::{NativeCoverageV1, TirNativeRequestsV1, reserve_native_pending_requests_v1};

    let Some(route) = state.kernel_route_state_v1() else {
        return Ok(None);
    };
    let mut requests = TirNativeRequestsV1::new();
    requests.exact_v1::<u8>(65)?;
    let key_lease = reserve_native_pending_requests_v1(requests.bytes_v1())?
        .ok_or_else(|| NativeCoverageV1::unsupported::<Vec<u8>>("P row lookup", "actual checker is not armed"))?;
    let key = (POSITIVE_CERTIFICATION_TABLE_V2, positive_certification_key_v2(subject));
    key_lease.materialized_v1();
    Ok(route.aux.get(&key).map(Vec::as_slice))
}
/// Live Result commits with a protected draw slot on this branch.
pub fn undrawn_positive_certification_subjects_v2(state: &PalwChainStateV2, now: u64) -> impl Iterator<Item = Digest> + '_ {
    state
        .kernel_route_state_v1()
        .into_iter()
        .flat_map(move |route| route.undrawn_positive_certification_subjects_v2(now))
        .map(|subject| Digest(subject.as_bytes()))
}

/// Subjects whose selected-parent history is needed for a possible decision.
pub fn ready_positive_certification_subjects_v2(state: &PalwChainStateV2, now: u64) -> impl Iterator<Item = Digest> + '_ {
    state
        .kernel_route_state_v1()
        .into_iter()
        .flat_map(move |route| route.ready_positive_certification_subjects_v2(now))
        .map(|subject| Digest(subject.as_bytes()))
}

pub fn ready_positive_certification_case_v2(
    state: &PalwChainStateV2,
    subject: Digest,
    now: u64,
) -> Result<Option<(CaseId, ResultId)>, crate::palw_state_v2::PalwStateV2Error> {
    use crate::palw_state_v2::PalwStateV2Error as Error;
    let Some(header) = live_positive_certification_header_v2(state, subject, true)? else { return Ok(None) };
    let bundle = crate::palw_positive_rows_v2::PositiveRowsV2::new(state)
        .bundle(header.claim)
        .map_err(|_| Error::DeltaMismatch("scheduled Positive certification Case missing"))?;
    check_positive_certification_result_links_v2(&header, &bundle.result, &bundle.case)
        .map_err(|_| Error::DeltaMismatch("scheduled Positive certification Case differs"))?;
    Ok((bundle.case.maturity_daa <= now).then_some((header.case, header.result)))
}

pub fn undrawn_positive_certification_case_v2(
    state: &PalwChainStateV2,
    subject: Digest,
) -> Result<Option<(CaseId, ResultId)>, crate::palw_state_v2::PalwStateV2Error> {
    Ok(live_positive_certification_header_v2(state, subject, false)?.map(|header| (header.case, header.result)))
}

pub(crate) fn live_positive_certification_header_v2(
    state: &PalwChainStateV2,
    subject: Digest,
    needs_finish: bool,
) -> Result<Option<PositiveCertificationHeaderV2>, crate::palw_state_v2::PalwStateV2Error> {
    use crate::palw_state_v2::PalwStateV2Error as Error;
    let bytes = positive_certification_row_bytes_v2(state, subject)
        .map_err(Error::NativeResource)?
        .ok_or(Error::DeltaMismatch("scheduled Positive certification row missing"))?;
    let fixed = checked_positive_projection_v2(&positive_subject_key_v2(subject), bytes, None)
        .map_err(|_| Error::DeltaMismatch("scheduled Positive certification row malformed"))?
        .fixed;
    if fixed.outcome.is_some() || (needs_finish && fixed.finality.is_none()) {
        return Ok(None);
    }
    Ok(Some(fixed.header))
}

pub fn positive_certification_policy_id_v2(policy: &PalwSecurityCertificationPolicyV1) -> Digest {
    p_hash(b"misaka/positive/certification-policy/v2/r1", policy)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum PositiveCertificationOutcomeV2 {
    Certified,
    NoPopulation,
    Expired,
    NotCertified,
    Vetoed,
    Withdrawn,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PositiveCertificationHeaderV2 {
    pub version: u16,
    pub revision: u16,
    pub assignment: AssignmentId,
    pub subject: Digest,
    pub claim: ClaimId,
    pub result: ResultId,
    pub case: CaseId,
    pub scope: ChainScope,
    pub policy: PalwSecurityCertificationPolicyV1,
    pub policy_id: Digest,
    pub commit_origin: AcceptedOrigin,
    pub committed_span: Option<u64>,
    pub worker: NativeOutpoint,
    pub worker_operator: Digest,
    pub worker_key: [u8; PUBKEY_BYTES],
    pub worker_gain: u64,
    pub liability: AcceptedMaterial,
}
impl PositiveCertificationHeaderV2 {
    pub fn validate(&self) -> Result<(), ContractError> {
        if self.version != 2 || self.revision != 1 {
            return Err(ContractError::Version);
        }
        self.policy.validate().map_err(|_| ContractError::Range)?;
        if self.policy.m > MAX_POSITIVE_DRAW_POSITIONS_V2
            || self.policy_id != positive_certification_policy_id_v2(&self.policy)
            || self
                .commit_origin
                .accepted_daa
                .checked_add(self.policy.certify_by_daa)
                .and_then(|n| n.checked_add(self.policy.attest_window_daa))
                .and_then(|n| n.checked_add(1))
                .is_none()
        {
            return Err(ContractError::Range);
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PositiveCertificationFinalV2 {
    pub origin: AcceptedOrigin,
    pub witness: WitnessId,
    pub material: AcceptedMaterial,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PositiveCertificationDrawOriginV2 {
    pub block: NativeHash64,
    pub daa: u64,
    pub blue_score: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PositiveCertificationLiabilityReleaseV2 {
    pub point: PositiveCertificationDrawOriginV2,
    pub closed_material: AcceptedMaterial,
    pub latest_decision_daa: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PositiveCertificationFixedV2 {
    pub header: PositiveCertificationHeaderV2,
    pub finality: Option<PositiveCertificationFinalV2>,
    pub outcome: Option<(PositiveCertificationOutcomeV2, u64)>,
    /// Only a concrete native closed-liability owner may install this receipt.
    /// A failed/no-population verdict alone never releases attestor collateral.
    pub liability_release: Option<PositiveCertificationLiabilityReleaseV2>,
}
impl PositiveCertificationFixedV2 {
    /// A lower bound only. The selected native Case, maturity, accepted
    /// material and absence of unresolved fraud must be checked on replay.
    pub(crate) fn liability_due_at_v2(&self) -> Option<u64> {
        use PositiveCertificationOutcomeV2 as O;
        let (O::Certified | O::NotCertified | O::Vetoed, at) = self.outcome? else { return None };
        let finish = self.finality?;
        let last = finish.origin.accepted_daa.checked_add(self.header.policy.prosecution_window_daa)?;
        if finish.origin != finish.material.origin || at < finish.origin.accepted_daa {
            return None;
        }
        Some(last.checked_add(1)?.max(at))
    }

    /// The positive decision may be at the final prosecution boundary;
    /// the original A payment and P collateral release must be later.
    pub(crate) fn permits_worker_success_v2(&self, maturity: u64, now: u64) -> bool {
        let Some((PositiveCertificationOutcomeV2::Certified, decided)) = self.outcome else { return false };
        let Some(finish) = self.finality else { return false };
        let Some(last) = finish.origin.accepted_daa.checked_add(self.header.policy.prosecution_window_daa) else { return false };
        decided >= maturity && decided >= last && decided <= now && now > last
    }

    /// Ending the Case withdraws P once. Later source payments only move
    /// Case.last_event, never the withdrawal or the verifier liabilities.
    pub(crate) fn check_case_withdrawal_v2(&self, case: &CaseRow) -> Result<(), ContractError> {
        use PositiveCertificationOutcomeV2::Withdrawn;
        let withdrawn = matches!(self.outcome, Some((Withdrawn, _)));
        if withdrawn != positive_case_ends_certification_v2(case)
            || (withdrawn && self.outcome.is_some_and(|(_, at)| at > case.last_event.accepted_daa))
            || (case.status == misaka_palw_positive_contract::messages::ClaimStatus::EndedUnverified && self.finality.is_some())
        {
            return Err(ContractError::Identity);
        }
        Ok(())
    }

    /// Apply the same original Case constraints to a recorded release at
    /// payment, online inspection, archive replay and snapshot import.
    pub(crate) fn check_case_release_v2(&self, case: &CaseRow) -> Result<(), ContractError> {
        use misaka_palw_positive_contract::messages::{ClaimStatus, WitnessStatus};
        let Some(release) = self.liability_release else { return Ok(()) };
        self.check_liability_release_v2()?;
        if self.header.case != case.case
            || case.status != ClaimStatus::PositivePassed
            || case.unresolved_fraud != 0
            || case.witness_status != WitnessStatus::Complete
            || case.positive_witness != self.finality.map(|f| f.witness)
            || release.point.daa < case.maturity_daa
            || self.outcome.is_some_and(|(o, at)| o == PositiveCertificationOutcomeV2::Certified && at < case.maturity_daa)
        {
            return Err(ContractError::Identity);
        }
        Ok(())
    }

    /// An outcome alone never cancels collateral. This check also runs in
    /// the allocation-free liability reader and the derived index restore.
    pub(crate) fn check_liability_release_v2(&self) -> Result<(), ContractError> {
        let Some(release) = self.liability_release else { return Ok(()) };
        let finish = self.finality.ok_or(ContractError::Identity)?;
        if release.closed_material != finish.material
            || release.point.blue_score <= finish.origin.accepted_blue_score
            || release.point.daa < self.liability_due_at_v2().ok_or(ContractError::Identity)?
            || release.point.daa < self.header.commit_origin.accepted_daa
            || finish.origin.accepted_daa.checked_add(self.header.policy.prosecution_window_daa) != Some(release.latest_decision_daa)
        {
            return Err(ContractError::Identity);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PositiveCertificationDrawMetaV2 {
    pub roster: Digest,
    pub roster_count: u64,
    pub roster_stake: u128,
    pub seed: Digest,
    pub anchor_span: u64,
    pub anchor_block: NativeHash64,
    pub execution_key: NativeHash64,
    pub origin: PositiveCertificationDrawOriginV2,
    pub deadline_daa: u64,
    pub id: Digest,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PositiveCertificationDrawV2 {
    pub meta: PositiveCertificationDrawMetaV2,
    pub positions: Vec<Digest>,
}
impl PositiveCertificationDrawV2 {
    pub fn expected_id(&self, header: &PositiveCertificationHeaderV2) -> Digest {
        self.meta.id_for_positions(header, &self.positions)
    }
}
impl PositiveCertificationDrawMetaV2 {
    fn id_for_positions(&self, header: &PositiveCertificationHeaderV2, positions: &[Digest]) -> Digest {
        p_hash(
            b"misaka/positive/certification-draw/v2/r1",
            &(
                header,
                self.roster,
                self.roster_count,
                self.roster_stake,
                self.seed,
                self.anchor_span,
                self.anchor_block,
                self.execution_key,
                self.origin,
                self.deadline_daa,
                positions,
            ),
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PositiveCertificationVoteV2 {
    pub bond: NativeOutpoint,
    pub key: [u8; PUBKEY_BYTES],
    pub statement: PositiveCourtAttestationV2,
    pub signature: [u8; SIGNATURE_BYTES],
    pub origin: AcceptedOrigin,
    pub liability_amount: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PositiveCertificationRowV2 {
    pub fixed: PositiveCertificationFixedV2,
    pub draw: Option<PositiveCertificationDrawV2>,
    pub votes: Vec<PositiveCertificationVoteV2>,
}
impl PositiveCertificationVoteV2 {
    fn authenticate_at(
        &self,
        fixed: &PositiveCertificationFixedV2,
        draw: &PositiveCertificationDrawMetaV2,
        result: &MinerResultCommit,
    ) -> Result<(), ContractError> {
        let finality = fixed.finality.ok_or(ContractError::Identity)?;
        let h = &fixed.header;
        self.statement.authenticate(
            result,
            &PositiveAttestationExpectationsV2 {
                scope: h.scope,
                policy: h.policy_id,
                draw_anchor: draw.id,
                witness: finality.witness,
                verifier_bond: self.statement.verifier_bond,
                verifier: principal(&self.key),
                checked_material: finality.material.digest,
            },
            &self.key,
            &self.signature,
        )
    }
}

impl PositiveCertificationRowV2 {
    pub fn positive_positions(&self) -> u32 {
        self.positions_with(PositiveCourtVerdictV2::PositiveChecked)
    }
    pub fn negative_positions(&self) -> u32 {
        self.positions_with(PositiveCourtVerdictV2::NotReproducible)
    }
    fn positions_with(&self, verdict: PositiveCourtVerdictV2) -> u32 {
        self.draw.as_ref().map_or(0, |d| {
            d.positions
                .iter()
                .filter(|bond| self.votes.iter().any(|v| v.statement.verifier_bond == **bond && v.statement.verdict == verdict))
                .count() as u32
        })
    }
    pub fn validate_shape(&self) -> Result<(), ContractError> {
        check_shape(&self.fixed, self.draw.as_ref().map(|d| (&d.meta, d.positions.as_slice())), self.votes.iter().map(Ok), None)?;
        Ok(())
    }
    /// Literal signature/Result binding diagnostics; accepted ancestry, native
    /// registry/pool provenance and complete current Session remain required.
    pub fn authenticate_votes(
        &self,
        result: &misaka_palw_positive_contract::messages::MinerResultCommit,
    ) -> Result<(), ContractError> {
        self.validate_shape()?;
        let h = &self.fixed.header;
        if h.subject != misaka_palw_positive_contract::native::certification_subject(result)
            || h.result != result.id()
            || h.case != result.case_id()
            || h.claim != result.claim_id()
            || h.scope != result.scope
        {
            return Err(ContractError::Identity);
        }
        for vote in &self.votes {
            let draw = self.draw.as_ref().ok_or(ContractError::Identity)?;
            vote.authenticate_at(&self.fixed, &draw.meta, result)?;
        }
        Ok(())
    }
    pub fn decode(key: &[u8], raw: &[u8]) -> Result<Self, ContractError> {
        if key.len() != 65 || key[0] != b'P' || raw.len() > MAX_POSITIVE_CERTIFICATION_ROW_BYTES_V2 {
            return Err(ContractError::Budget);
        }
        crate::palw_native_resource_v1::preflight_native_value_v1::<Self>(raw, raw.len() as u64)
            .map_err(|_| ContractError::NonCanonical)?;
        let row = borsh::from_slice::<Self>(raw).map_err(|_| ContractError::NonCanonical)?;
        row.validate_shape()?;
        if key[1..] != row.fixed.header.subject.0 {
            return Err(ContractError::Identity);
        }
        Ok(row)
    }
}
#[derive(Default)]
pub(crate) struct VoteTally {
    /// One physical authentication per vote, independent of the number
    /// of draw positions represented or the verdict.
    pub physical_votes: u32,
    pub positive: u32,
    pub negative: u32,
    pub liable: bool,
    pub last_negative: u64,
    last_vote_daa: u64,
    last_vote_blue: u64,
    pub reserved: u64,
}

fn check_shape<V: std::borrow::Borrow<PositiveCertificationVoteV2>>(
    fixed: &PositiveCertificationFixedV2,
    draw: Option<(&PositiveCertificationDrawMetaV2, &[Digest])>,
    votes: impl ExactSizeIterator<Item = Result<V, ContractError>>,
    wanted: Option<Digest>,
) -> Result<VoteTally, ContractError> {
    const _: () = assert!(MAX_POSITIVE_DRAW_POSITIONS_V2 <= u128::BITS as u16);
    let h = &fixed.header;
    h.validate()?;
    if votes.len() > usize::from(h.policy.m) {
        return Err(ContractError::Budget);
    }
    if let Some(finality) = fixed.finality
        && (finality.origin.accepted_daa < h.commit_origin.accepted_daa || finality.material.origin != finality.origin)
    {
        return Err(ContractError::Identity);
    }
    let mut tally = VoteTally { physical_votes: u32::try_from(votes.len()).map_err(|_| ContractError::Budget)?, ..Default::default() };
    match draw {
        None => {
            if votes.len() != 0 {
                return Err(ContractError::Identity);
            }
        }
        Some((meta, positions)) => {
            tally.last_negative = meta.origin.daa;
            if positions.len() > usize::from(h.policy.m)
                || meta.id != meta.id_for_positions(h, positions)
                || meta.origin.daa < h.commit_origin.accepted_daa
                || meta.origin.daa > h.commit_origin.accepted_daa.checked_add(h.policy.certify_by_daa).ok_or(ContractError::Range)?
                || meta.deadline_daa != meta.origin.daa.checked_add(h.policy.attest_window_daa).ok_or(ContractError::Range)?
                || meta.anchor_span
                    < h.committed_span.unwrap_or(0).checked_add(h.policy.anchor_delay_spans.max(1)).ok_or(ContractError::Range)?
                || (meta.roster_count == 0) != (positions.is_empty())
                || (meta.roster_count == 0) != (meta.roster_stake == 0)
                || meta.seed
                    != Digest(crate::palw_security_certification_v1::palw_certification_seed_v1(
                        &h.subject.0,
                        meta.anchor_span,
                        &meta.execution_key.0,
                    ))
                || (!positions.is_empty() && positions.len() != usize::from(h.policy.m))
            {
                return Err(ContractError::Identity);
            }
            let mut seen = 0u128;
            for record in votes {
                let record = record?;
                let vote = record.borrow();
                let id = Digest(palw_kernel_bond_id_v1(&PalwBondKeyV2(crate::tx::TransactionOutpoint::new(
                    crate::TransactionId::from_bytes(vote.bond.transaction.0),
                    vote.bond.index,
                ))));
                let mut mask = 0u128;
                for (i, position) in positions.iter().enumerate() {
                    if *position == id {
                        mask |= 1u128 << i;
                    }
                }
                if id != vote.statement.verifier_bond
                    || mask == 0
                    || seen & mask != 0
                    || principal(&vote.key) != vote.statement.verifier
                    || vote.statement.scope != h.scope
                    || vote.statement.subject != h.subject
                    || vote.statement.result != h.result
                    || vote.statement.case != h.case
                    || vote.statement.claim != h.claim
                    || vote.statement.policy != h.policy_id
                    || vote.statement.draw_anchor != meta.id
                    || vote.origin.accepted_daa < meta.origin.daa
                    || vote.origin.accepted_daa > meta.deadline_daa
                    || (vote.statement.verdict != PositiveCourtVerdictV2::PositiveChecked && vote.liability_amount != 0)
                {
                    return Err(ContractError::Identity);
                }
                if vote.statement.verdict == PositiveCourtVerdictV2::PositiveChecked
                    && vote.liability_amount
                        != crate::palw_g14_lane_closure_v1::palw_kernel_signer_lock_amount_v1(h.worker_gain, h.policy.k as u8)
                {
                    return Err(ContractError::Identity);
                }
                vote.statement.validate_shape()?;
                // A repeated seat counts once per position, a bond may vote only once,
                // including Unavailable, and liability is per bond, not per seat.
                seen |= mask;
                tally.last_vote_daa = tally.last_vote_daa.max(vote.origin.accepted_daa);
                tally.last_vote_blue = tally.last_vote_blue.max(vote.origin.accepted_blue_score);
                if fixed.outcome.is_some_and(|(_, at)| vote.origin.accepted_daa > at)
                    || fixed.liability_release.is_some_and(|r| vote.origin.accepted_blue_score >= r.point.blue_score)
                {
                    return Err(ContractError::Identity);
                }
                match vote.statement.verdict {
                    PositiveCourtVerdictV2::PositiveChecked => {
                        tally.positive += mask.count_ones();
                        tally.liable |= vote.liability_amount > 0;
                        if wanted == Some(id) && fixed.liability_release.is_none() {
                            tally.reserved = vote.liability_amount;
                        }
                    }
                    PositiveCourtVerdictV2::NotReproducible => {
                        tally.negative += mask.count_ones();
                        tally.last_negative = tally.last_negative.max(vote.origin.accepted_daa);
                    }
                    PositiveCourtVerdictV2::Unavailable => {}
                }
                if let Some(finality) = fixed.finality {
                    if vote.statement.witness != finality.witness || vote.statement.checked_material != finality.material.digest {
                        return Err(ContractError::Identity);
                    }
                } else {
                    return Err(ContractError::Identity);
                }
            }
        }
    }
    let veto = h.policy.veto > 0 && tally.negative >= u32::from(h.policy.veto);
    if fixed.outcome.is_some_and(|(o, _)| o == PositiveCertificationOutcomeV2::Certified)
        && (veto || fixed.finality.is_none() || tally.positive < u32::from(h.policy.k))
    {
        return Err(ContractError::Identity);
    }
    fixed.check_liability_release_v2()?;
    if fixed.liability_release.is_some() && !tally.liable {
        return Err(ContractError::Identity);
    }
    if let Some((outcome, at)) = fixed.outcome {
        if at < h.commit_origin.accepted_daa || draw.is_some_and(|(d, _)| d.origin.daa > at) {
            return Err(ContractError::Identity);
        }
        match outcome {
            PositiveCertificationOutcomeV2::Certified => {
                let finality = fixed.finality.ok_or(ContractError::Identity)?;
                if at < finality.origin.accepted_daa.checked_add(h.policy.prosecution_window_daa).ok_or(ContractError::Range)? {
                    return Err(ContractError::Range);
                }
            }
            PositiveCertificationOutcomeV2::NoPopulation => {
                if draw.is_none_or(|(d, _)| d.roster_count != 0) {
                    return Err(ContractError::Identity);
                }
            }
            PositiveCertificationOutcomeV2::Expired => {
                if draw.is_some()
                    || at <= h.commit_origin.accepted_daa.checked_add(h.policy.certify_by_daa).ok_or(ContractError::Range)?
                {
                    return Err(ContractError::Identity);
                }
            }
            PositiveCertificationOutcomeV2::NotCertified => {
                if tally.positive >= u32::from(h.policy.k)
                    || veto
                    || draw.is_none_or(|(d, _)| d.roster_count == 0 || at <= d.deadline_daa)
                {
                    return Err(ContractError::Identity);
                }
            }
            PositiveCertificationOutcomeV2::Vetoed => {
                if !veto {
                    return Err(ContractError::Identity);
                }
            }
            PositiveCertificationOutcomeV2::Withdrawn => {}
        }
    }
    Ok(tally)
}

pub(crate) struct CheckedPositiveProjection {
    pub fixed: PositiveCertificationFixedV2,
    pub draw: Option<PositiveCertificationDrawMetaV2>,
    pub tally: VoteTally,
}

impl CheckedPositiveProjection {
    /// The two upper bounds can be attained by different votes. A pending
    /// projection must also be local to the observed prefix. This check
    /// alone does not authenticate a carrier or its ancestry.
    pub(crate) fn within_point(&self, daa: u64, blue: u64) -> bool {
        let accepted = |a: AcceptedOrigin| a.accepted_daa <= daa && a.accepted_blue_score <= blue;
        let visible = |p: PositiveCertificationDrawOriginV2| p.daa <= daa && p.blue_score <= blue;
        accepted(self.fixed.header.commit_origin)
            && self.fixed.finality.is_none_or(|f| accepted(f.origin))
            && self.draw.as_ref().is_none_or(|d| visible(d.origin))
            && self.tally.last_vote_daa <= daa
            && self.tally.last_vote_blue <= blue
            && self.fixed.outcome.is_none_or(|(_, at)| at <= daa)
            && self.fixed.liability_release.is_none_or(|r| visible(r.point))
    }
}

/// Same shape checks as the owned row. Never allocate a roster or vote Vec
/// to restore the derived schedule, project collateral or inspect a debit.
/// Signatures and accepted ancestry still require the selected Case replay.
#[inline(never)]
pub(crate) fn checked_positive_projection_v2(
    key: &[u8],
    raw: &[u8],
    wanted: Option<Digest>,
) -> Result<CheckedPositiveProjection, ContractError> {
    project_positive_row(key, raw, wanted, None, None).map(|(row, ..)| row)
}

/// A later liability release may be visible in the restored image.
/// Only evidence used by the decision must precede the original debit.
pub(crate) fn worker_projection_at_debit_v2(
    key: &[u8],
    raw: &[u8],
    debit: AcceptedOrigin,
) -> Result<CheckedPositiveProjection, ContractError> {
    let tip = PositiveCertificationDrawOriginV2 {
        block: debit.accepting_block,
        daa: debit.accepted_daa,
        blue_score: debit.accepted_blue_score,
    };
    project_positive_row(key, raw, None, Some(debit), Some(tip)).map(|(row, ..)| row)
}

impl PositiveCertificationDrawOriginV2 {
    pub(crate) fn visible_at_v2(self, block: NativeHash64, daa: u64, blue: u64) -> bool {
        if self.block == block { self.daa == daa && self.blue_score == blue } else { self.daa <= daa && self.blue_score < blue }
    }
}

#[inline(never)]
fn project_positive_row<'a>(
    key: &[u8],
    mut raw: &'a [u8],
    wanted: Option<Digest>,
    debit: Option<AcceptedOrigin>,
    retained: Option<PositiveCertificationDrawOriginV2>,
) -> Result<(CheckedPositiveProjection, &'a [u8], &'a [u8]), ContractError> {
    use ContractError as E;
    if key.len() != 65 || key[0] != b'P' || raw.len() > MAX_POSITIVE_CERTIFICATION_ROW_BYTES_V2 {
        return Err(E::Budget);
    }
    let fixed = PositiveCertificationFixedV2::deserialize(&mut raw).map_err(|_| E::NonCanonical)?;
    if key[1..] != fixed.header.subject.0 {
        return Err(E::Identity);
    }
    let mut positions = [Digest([0; 64]); MAX_POSITIVE_DRAW_POSITIONS_V2 as usize];
    let mut n = 0;
    let mut drawn: &[u8] = &[];
    let draw = match u8::deserialize(&mut raw).map_err(|_| E::NonCanonical)? {
        0 => None,
        1 => {
            let meta = PositiveCertificationDrawMetaV2::deserialize(&mut raw).map_err(|_| E::NonCanonical)?;
            if debit.is_some_and(|d| !meta.origin.visible_at_v2(d.accepting_block, d.accepted_daa, d.accepted_blue_score)) {
                return Err(E::Identity);
            }
            n = u32::deserialize(&mut raw).map_err(|_| E::NonCanonical)? as usize;
            if n > usize::from(fixed.header.policy.m) {
                return Err(E::Budget);
            }
            // Borrow the same fixed-width Digest sequence for op3 membership.
            drawn = raw.get(..n * 64).ok_or(E::NonCanonical)?;
            for id in positions.get_mut(..n).ok_or(E::Budget)? {
                *id = Digest::deserialize(&mut raw).map_err(|_| E::NonCanonical)?;
            }
            Some(meta)
        }
        _ => return Err(E::NonCanonical),
    };
    let count = u32::deserialize(&mut raw).map_err(|_| E::NonCanonical)? as usize;
    let vote_bytes = raw;
    // Physical votes are appended by the selected writer, one carrier per vote.
    let mut prior = fixed.finality.map(|f| f.origin);
    let votes = (0..count).map(|_| {
        let vote = PositiveCertificationVoteV2::deserialize(&mut raw).map_err(|_| E::NonCanonical)?;
        if let Some(tip) = retained {
            let meta = draw.as_ref().ok_or(E::Identity)?;
            check_positive_vote_position_v2(prior.ok_or(E::Identity)?, meta.origin, vote.origin, tip, debit)?;
            prior = Some(vote.origin);
        }
        Ok(vote)
    });
    let tally = check_shape(&fixed, draw.as_ref().map(|d| (d, &positions[..n])), votes, wanted)?;
    if !raw.is_empty() {
        return Err(E::NonCanonical);
    }
    Ok((CheckedPositiveProjection { fixed, draw, tally }, vote_bytes, drawn))
}
/// Finish, each physical vote and the debit have separate carriers. The
/// optional debit bounds only this evidence, never a later liability release.
pub(crate) fn check_positive_vote_position_v2(
    prior: AcceptedOrigin,
    draw: PositiveCertificationDrawOriginV2,
    vote: AcceptedOrigin,
    tip: PositiveCertificationDrawOriginV2,
    debit: Option<AcceptedOrigin>,
) -> Result<(), ContractError> {
    use crate::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2 as before;
    let at = PositiveCertificationDrawOriginV2 {
        block: vote.accepting_block,
        daa: vote.accepted_daa,
        blue_score: vote.accepted_blue_score,
    };
    if !before(prior, vote)
        || debit.is_some_and(|d| !before(vote, d))
        || !draw.visible_at_v2(at.block, at.daa, at.blue_score)
        || !at.visible_at_v2(tip.block, tip.daa, tip.blue_score)
    {
        return Err(ContractError::Identity);
    }
    Ok(())
}

/// The retained P row is separate from the Case journal. Reuse the bounded
/// projection without materializing the vote list. Keep the exact checked
/// bytes borrowed until the caller has reserved work for the physical votes.
pub(crate) fn retained_positive_projection_v2<'a>(
    key: &[u8],
    raw: &'a [u8],
    selected: &crate::palw_state_v2::PalwBlockContextV2,
) -> Result<(CheckedPositiveProjection, &'a [u8], &'a [u8]), ContractError> {
    let tip = PositiveCertificationDrawOriginV2 {
        block: NativeHash64(selected.block.as_bytes()),
        daa: selected.daa_score,
        blue_score: selected.blue_score,
    };
    retained_projection_at_v2(key, raw, tip)
}

fn retained_projection_at_v2<'a>(
    key: &[u8],
    raw: &'a [u8],
    tip: PositiveCertificationDrawOriginV2,
) -> Result<(CheckedPositiveProjection, &'a [u8], &'a [u8]), ContractError> {
    let (row, votes, drawn) = project_positive_row(key, raw, None, None, Some(tip))?;
    let visible = |p: PositiveCertificationDrawOriginV2| p.visible_at_v2(tip.block, tip.daa, tip.blue_score);
    let accepted = |a: AcceptedOrigin| {
        visible(PositiveCertificationDrawOriginV2 { block: a.accepting_block, daa: a.accepted_daa, blue_score: a.accepted_blue_score })
    };
    if !row.within_point(tip.daa, tip.blue_score)
        || !accepted(row.fixed.header.commit_origin)
        || row.fixed.finality.is_some_and(|f| !accepted(f.origin))
        || row.draw.as_ref().is_some_and(|d| !visible(d.origin))
        || row.fixed.liability_release.is_some_and(|r| !visible(r.point))
    {
        return Err(ContractError::Identity);
    }
    Ok((row, votes, drawn))
}

impl CheckedPositiveProjection {
    // One check per physical signature, including dissent and unavailable.
    // The projected row already tied every vote to its canonical bond ID.
    // Require the selected registration for that exact ID as well.
    pub(crate) fn authenticate_retained_votes<'a>(
        &self,
        mut bytes: &[u8],
        result: &MinerResultCommit,
        registered: impl Fn(Digest) -> Option<&'a [u8]>,
    ) -> Result<(), ContractError> {
        for _ in 0..self.tally.physical_votes {
            let vote = PositiveCertificationVoteV2::deserialize(&mut bytes).map_err(|_| ContractError::NonCanonical)?;
            if registered(vote.statement.verifier_bond) != Some(vote.key.as_slice()) {
                return Err(ContractError::Identity);
            }
            vote.authenticate_at(&self.fixed, self.draw.as_ref().ok_or(ContractError::Identity)?, result)?;
        }
        if !bytes.is_empty() {
            return Err(ContractError::NonCanonical);
        }
        Ok(())
    }
}

pub(crate) fn check_assigned_certification_links_v2(
    fixed: &PositiveCertificationFixedV2,
    result: &ResultRow,
    case: &CaseRow,
    assignment: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    policy: &PalwSecurityCertificationPolicyV1,
) -> Result<(), ContractError> {
    let h = &fixed.header;
    check_positive_certification_result_links_v2(h, result, case)?;
    fixed.check_case_withdrawal_v2(case)?;
    fixed.check_case_release_v2(case)?;
    if h.assignment != assignment.id()
        || h.worker != assignment.bundle.terms.worker
        || h.worker_key != assignment.worker_key
        || h.worker_gain != assignment.bundle.terms.worker_reward
        || &h.policy != policy
        || fixed.finality.is_some_and(|f| case.positive_witness != Some(f.witness))
    {
        return Err(ContractError::Identity);
    }
    Ok(())
}

/// Only an exact Case can terminate its P subject. A different Result can
/// share the CaseId, since CaseId does not bind output.
pub(crate) fn positive_certification_case_live_v2(
    header: &PositiveCertificationHeaderV2,
    case: &CaseRow,
) -> Result<bool, ContractError> {
    if case.case != header.case
        || case.result != header.result
        || case.coverage.scope != header.scope
        || case.liability != header.liability
    {
        return Err(ContractError::Identity);
    }
    Ok(!positive_case_ends_certification_v2(case))
}

pub(crate) fn positive_case_ends_certification_v2(case: &CaseRow) -> bool {
    use misaka_palw_positive_contract::messages::ClaimStatus;
    matches!(case.status, ClaimStatus::ClaimRefuted | ClaimStatus::Revoked | ClaimStatus::EndedUnverified)
}

/// No standalone P writer can create or replace a withdrawal.
pub(crate) fn check_nonterminal_p_change_v2(mut raw: &[u8]) -> Result<(), ContractError> {
    let fixed = PositiveCertificationFixedV2::deserialize(&mut raw).map_err(|_| ContractError::NonCanonical)?;
    if matches!(fixed.outcome, Some((PositiveCertificationOutcomeV2::Withdrawn, _))) {
        return Err(ContractError::Identity);
    }
    Ok(())
}

/// Validate the writer's atomic withdrawal in its original forward order,
/// including on detach. Only the decision may change. The complete draw,
/// signatures and collateral stay byte-identical without allocating a vote list.
pub(crate) fn check_withdrawal_change_v2(
    prior: &CaseRow,
    case: &CaseRow,
    key: &[u8],
    old: &[u8],
    new: &[u8],
) -> Result<(), ContractError> {
    use ContractError as E;
    use PositiveCertificationOutcomeV2::Withdrawn;
    let at = case.last_event;
    let mut expected = worker_projection_at_debit_v2(key, old, at)?.fixed;
    if !positive_certification_case_live_v2(&expected.header, prior)?
        || positive_certification_case_live_v2(&expected.header, case)?
        || !crate::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2(expected.header.commit_origin, at)
        || expected.outcome.is_some_and(|(_, decided)| decided > at.accepted_daa)
        || expected.liability_release.is_some()
        || new.len() > MAX_POSITIVE_CERTIFICATION_ROW_BYTES_V2
    {
        return Err(E::Identity);
    }
    expected.check_case_withdrawal_v2(prior)?;
    let prefix = borsh::object_length(&expected).map_err(|_| E::NonCanonical)?;
    let mut tail = new;
    let after = PositiveCertificationFixedV2::deserialize(&mut tail).map_err(|_| E::NonCanonical)?;
    expected.outcome = Some((Withdrawn, at.accepted_daa));
    expected.check_case_withdrawal_v2(case)?;
    if after != expected || old.get(prefix..) != Some(tail) {
        return Err(E::Identity);
    }
    Ok(())
}

/// Bind the certification header to the original accepted Result row and
/// its current Case. The Case status is independent of identity here.
pub(crate) fn check_positive_certification_result_links_v2(
    header: &PositiveCertificationHeaderV2,
    result: &ResultRow,
    case: &CaseRow,
) -> Result<(), ContractError> {
    positive_certification_case_live_v2(header, case)?;
    let commit = &result.result;
    if header.commit_origin != result.origin
        || header.assignment.0 != result.role_assignment.digest
        || header.worker_key != result.miner_key
        || header.subject != misaka_palw_positive_contract::native::certification_subject(commit)
        || header.claim != commit.claim_id()
        || header.result != commit.id()
        || header.case != commit.case_id()
        || header.scope != commit.scope
    {
        return Err(ContractError::Identity);
    }
    Ok(())
}

/// The existing A success leg and its first return both refer to a
/// particular Case terminal. A later P outcome or C payment cannot justify
/// an earlier A debit. This structural check neither awards nor pays anyone.
pub(crate) fn check_worker_debit_decision_v2(
    fixed: &PositiveCertificationFixedV2,
    result: &ResultRow,
    case: &CaseRow,
    finish: AcceptedMaterial,
    debit: AcceptedOrigin,
    success: bool,
) -> Result<(), ContractError> {
    use crate::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2 as before;
    if !before(finish.origin, debit) {
        return Err(ContractError::Identity);
    }
    check_worker_terminal_v2(fixed, result, case, finish, debit.accepted_daa, success)
}

/// Common to tentative qualification, the accepting writer and a historical
/// debit. A candidate without an assigned transaction ordinal cannot assert
/// same-block ordering. The writer and replay check that separately.
pub(crate) fn check_worker_terminal_v2(
    fixed: &PositiveCertificationFixedV2,
    result: &ResultRow,
    case: &CaseRow,
    finish: AcceptedMaterial,
    now: u64,
    success: bool,
) -> Result<(), ContractError> {
    use crate::palw_positive_assignment_funds_v2::relay_origin_precedes_v2 as before;
    use PositiveCertificationOutcomeV2 as O;
    use misaka_palw_positive_contract::messages::ClaimStatus;

    let h = &fixed.header;
    h.validate()?;
    check_positive_certification_result_links_v2(h, result, case)?;
    fixed.check_case_withdrawal_v2(case)?;
    fixed.check_case_release_v2(case)?;
    let (outcome, decided) = fixed.outcome.ok_or(ContractError::Identity)?;
    if decided < h.commit_origin.accepted_daa
        || decided > now
        || !before(result.origin, finish.origin)
        || finish.origin.accepted_daa > now
        || (finish.origin != case.last_event && !before(finish.origin, case.last_event))
        || fixed
            .finality
            .is_some_and(|f| f.origin != finish.origin || f.material != finish || Some(f.witness) != case.positive_witness)
        || case.unresolved_fraud != 0
    {
        return Err(ContractError::Identity);
    }
    let valid = match (success, case.status, outcome) {
        (true, ClaimStatus::PositivePassed, O::Certified) => fixed.permits_worker_success_v2(case.maturity_daa, now),
        // A draw can expire before Finish. No such failure, even with a
        // positive vote, substitutes for release of that voter's collateral.
        (false, ClaimStatus::PositivePassed, O::Expired | O::NoPopulation | O::NotCertified | O::Vetoed) => true,
        (false, ClaimStatus::EndedUnverified, O::Withdrawn) => fixed.finality.is_none() && decided == finish.origin.accepted_daa,
        _ => false,
    };
    valid.then_some(()).ok_or(ContractError::Identity)
}

/// Failure-only pure projection. Positive certification requires the concrete
/// current native checked/closed-fraud session and is never returned here.
pub fn positive_certification_failure_v2(
    row: &PositiveCertificationRowV2,
    now: u64,
    current_case_live: bool,
) -> Option<PositiveCertificationOutcomeV2> {
    use PositiveCertificationOutcomeV2 as O;
    if !current_case_live {
        return (!row.fixed.outcome.is_some_and(|(o, _)| o == O::Withdrawn)).then_some(O::Withdrawn);
    }
    if row.fixed.outcome.is_some() {
        return None;
    }
    let h = &row.fixed.header;
    if row.draw.is_none() {
        return h
            .commit_origin
            .accepted_daa
            .checked_add(h.policy.certify_by_daa)
            .filter(|deadline| now > *deadline)
            .map(|_| O::Expired);
    }
    let draw = row.draw.as_ref()?;
    if draw.meta.roster_count == 0 {
        return Some(O::NoPopulation);
    }
    if h.policy.veto > 0 && row.negative_positions() >= u32::from(h.policy.veto) {
        return Some(O::Vetoed);
    }
    // Preserve actual existing k-positive semantics: pending native fraud or a
    // not-yet-known Final does not become deadline failure once k is present.
    if row.positive_positions() >= u32::from(h.policy.k) {
        return None;
    }
    (now > draw.meta.deadline_daa).then_some(O::NotCertified)
}

/// A released or withdrawn P survives a snapshot only alongside its original
/// Case and Result. This check cannot create a release: the selected fold
/// additionally needs the actual authenticated archive, votes and topology.
pub(crate) fn check_released_p_snapshot_v2(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    selected: Option<Option<&crate::palw_state_v2::PalwBlockContextV2>>,
) -> std::io::Result<()> {
    use misaka_palw_positive_contract::native::{KERNEL_AUX_TABLE, NativeRowKey};
    let invalid = || std::io::Error::new(std::io::ErrorKind::InvalidData, "unbound Positive P release or withdrawal");
    let read = |key: NativeRowKey| {
        let key = (KERNEL_AUX_TABLE, key.encode());
        let raw = route.aux.get(&key).ok_or_else(invalid)?;
        NativeRowValue::decode(&key.1, raw).map(|r| r.body).map_err(|_| invalid())
    };
    let table = POSITIVE_CERTIFICATION_TABLE_V2;
    for ((_, key), raw) in route.aux.range((table, vec![b'P'])..(table, vec![b'Q'])) {
        let fixed = PositiveCertificationFixedV2::deserialize(&mut raw.as_slice()).map_err(|_| invalid())?;
        let h = &fixed.header;
        let case_key = NativeRowKey::Case(h.case);
        let terminal =
            fixed.liability_release.is_some() || matches!(fixed.outcome, Some((PositiveCertificationOutcomeV2::Withdrawn, _)));
        // A standalone schedule without any Case grants no authority. If the
        // Case is present, reject a missing withdrawal as well as a spurious one.
        if !terminal && !route.aux.contains_key(&(KERNEL_AUX_TABLE, case_key.encode())) {
            continue;
        }
        let NativeRowBody::Case(case) = read(case_key)? else { return Err(invalid()) };
        fixed.check_case_withdrawal_v2(&case).map_err(|_| invalid())?;
        if !terminal {
            continue;
        }
        let NativeRowBody::Result(result) = read(NativeRowKey::Result(h.result))? else { return Err(invalid()) };
        check_positive_certification_result_links_v2(h, &result, &case).map_err(|_| invalid())?;
        fixed.check_case_release_v2(&case).map_err(|_| invalid())?;
        // Later source payments can advance last_event. Use it only as an
        // upper bound here. The journal pins the exact withdrawal position.
        let at = case.last_event;
        let bound = fixed.liability_release.map(|r| r.point).unwrap_or(PositiveCertificationDrawOriginV2 {
            block: at.accepting_block,
            daa: at.accepted_daa,
            blue_score: at.accepted_blue_score,
        });
        retained_projection_at_v2(key, raw, bound).map_err(|_| invalid())?;
        if selected.is_some_and(|tip| {
            tip.is_none_or(|tip| !bound.visible_at_v2(NativeHash64(tip.block.as_bytes()), tip.daa_score, tip.blue_score))
        }) {
            return Err(invalid());
        }
    }
    Ok(())
}

/// Allocation-free collateral projection. Malformed P state is maximally
/// restrictive, never an empty permissive lock map; normal ingress rejects it.
/// Borsh fixed pieces are lent one at a time, and both Vec extents are bounded
/// BEFORE traversal. No public saved-status query authorizes computation credit.
pub fn positive_verifier_liability_reserved_v2(state: &PalwChainStateV2, bond: &PalwBondKeyV2) -> u128 {
    let Some(route) = state.kernel_route_state_v1() else {
        return 0;
    };
    let wanted = palw_kernel_bond_id_v1(bond);
    let mut total = 0u128;
    for ((_, key), raw) in route.aux.range((136, Vec::new())..(137, Vec::new())) {
        if key.first() != Some(&b'P') {
            continue;
        }
        let Ok(row) = checked_positive_projection_v2(key, raw, Some(Digest(wanted))) else {
            return u128::MAX;
        };
        total = total.saturating_add(u128::from(row.tally.reserved));
    }
    total
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PositivePSourceErrorV2 {
    Unavailable,
    Binding,
    NotDrawn,
    Closed,
    Deadline,
    Native(crate::palw_native_resource_v1::NativeCoverageV1),
}
/// New-request entitlement data only. The actual native source session owns its
/// generation/accepted-prefix check and aggregate C ledger. Existing responses
/// keep the ORIGINAL source-service cutoff even after a P failure decision.
pub struct PositivePSourceEntitlementV2 {
    bond: NativeOutpoint,
    draw: Digest,
    request_before: u64,
    service_before: u64,
}
impl PositivePSourceEntitlementV2 {
    pub fn verifier_bond(&self) -> NativeOutpoint {
        self.bond
    }
    pub fn draw(&self) -> Digest {
        self.draw
    }
    pub fn request_before_daa(&self) -> u64 {
        self.request_before
    }
    pub fn service_before_daa(&self) -> u64 {
        self.service_before
    }
}
pub fn authorize_assigned_p_source_request_v2(
    state: &PalwChainStateV2,
    ctx: &crate::palw_state_v2::PalwBlockContextV2,
    historical_origin: AcceptedOrigin,
    result: &misaka_palw_positive_contract::messages::MinerResultCommit,
    requester: PrincipalId,
    key: &[u8; PUBKEY_BYTES],
) -> Result<PositivePSourceEntitlementV2, PositivePSourceErrorV2> {
    use crate::palw_positive_rows_v2::PositiveRowsV2;
    use misaka_palw_positive_contract::native::certification_subject;
    if historical_origin.accepting_block.0 != ctx.block.as_bytes()
        || historical_origin.accepted_daa != ctx.daa_score
        || historical_origin.accepted_blue_score != ctx.blue_score
        || principal(key) != requester
    {
        return Err(PositivePSourceErrorV2::Binding);
    }
    let subject = certification_subject(result);
    let bytes = positive_certification_row_bytes_v2(state, subject)
        .map_err(PositivePSourceErrorV2::Native)?
        .ok_or(PositivePSourceErrorV2::Unavailable)?;
    let shape = crate::palw_native_resource_v1::preflight_native_value_v1::<PositiveCertificationRowV2>(bytes, bytes.len() as u64)
        .map_err(|_| PositivePSourceErrorV2::Binding)?;
    let scratch = (8 * std::mem::size_of::<NativeRowValue>() + 8 * MAX_NATIVE_KEY_BYTES * 2) as u64;
    let requests = shape.logical_requests_v1().checked_add(scratch).ok_or_else(|| {
        PositivePSourceErrorV2::Native(crate::palw_native_resource_v1::NativeCoverageV1::overflow::<NativeRowValue>(
            "P source native row workspace",
        ))
    })?;
    let owner = crate::palw_native_resource_v1::reserve_native_pending_requests_v1(requests)
        .map_err(PositivePSourceErrorV2::Native)?
        .ok_or(PositivePSourceErrorV2::Unavailable)?;
    let rowkey = positive_certification_key_v2(subject);
    let row = PositiveCertificationRowV2::decode(&rowkey, bytes).map_err(|_| PositivePSourceErrorV2::Binding)?;
    owner.materialized_v1();
    let h = &row.fixed.header;
    if h.result != result.id() || h.claim != result.claim_id() || h.case != result.case_id() || h.scope != result.scope {
        return Err(PositivePSourceErrorV2::Binding);
    }
    if row.fixed.outcome.is_some() {
        return Err(PositivePSourceErrorV2::Closed);
    }
    let draw = row.draw.as_ref().ok_or(PositivePSourceErrorV2::NotDrawn)?;
    let bundle = PositiveRowsV2::new(state).bundle(h.claim).map_err(|_| PositivePSourceErrorV2::Unavailable)?;
    if &bundle.result.result != result || bundle.result.origin != h.commit_origin {
        return Err(PositivePSourceErrorV2::Binding);
    }
    if !positive_certification_case_live_v2(h, &bundle.case).map_err(|_| PositivePSourceErrorV2::Binding)? {
        return Err(PositivePSourceErrorV2::Closed);
    }
    let Some(native_bond) = state.bonds_for_positive_p_source_v2().find_map(|(bond, record)| {
        let point = Digest(palw_kernel_bond_id_v1(bond));
        (draw.positions.contains(&point) && record.pubkey.as_slice() == key.as_slice()).then_some(*bond)
    }) else {
        return Err(PositivePSourceErrorV2::NotDrawn);
    };
    let request_before =
        draw.meta.deadline_daa.checked_add(1).ok_or(PositivePSourceErrorV2::Deadline)?.min(bundle.case.service.deadline);
    if ctx.daa_score < draw.meta.origin.daa || ctx.daa_score >= request_before {
        return Err(PositivePSourceErrorV2::Deadline);
    }
    Ok(PositivePSourceEntitlementV2 {
        bond: NativeOutpoint { transaction: NativeHash64(native_bond.0.transaction_id.as_bytes()), index: native_bond.0.index },
        draw: draw.meta.id,
        request_before,
        service_before: bundle.case.service.deadline,
    })
}

#[cfg(test)]
mod worker_point_tests {
    use super::*;

    #[test]
    fn worker_draw_must_be_visible_on_both_clocks_and_the_same_selected_block_at_a_tie() {
        let block = NativeHash64([1; 64]);
        let next = NativeHash64([2; 64]);
        let point = PositiveCertificationDrawOriginV2 { block, daa: 40, blue_score: 7 };
        assert!(point.visible_at_v2(block, 40, 7));
        assert!(point.visible_at_v2(next, 40, 8));
        assert!(!point.visible_at_v2(next, 40, 7));
        assert!(!point.visible_at_v2(next, 39, 8));
        assert!(!point.visible_at_v2(block, 41, 7));
        assert!(!point.visible_at_v2(block, 40, 8));
    }

    #[test]
    fn worker_payment_requires_a_separate_carrier_after_the_physical_vote() {
        let block = NativeHash64([1; 64]);
        let tip = PositiveCertificationDrawOriginV2 { block, daa: 40, blue_score: 7 };
        let finish = AcceptedOrigin {
            accepting_block: block,
            carrier_block: block,
            carrier_transaction: NativeHash64([2; 64]),
            accepted_tx_ordinal: 1,
            event_ordinal: 0,
            accepted_daa: tip.daa,
            accepted_blue_score: tip.blue_score,
        };
        let vote = AcceptedOrigin { carrier_transaction: NativeHash64([3; 64]), accepted_tx_ordinal: 2, ..finish };
        let debit = AcceptedOrigin { carrier_transaction: NativeHash64([4; 64]), accepted_tx_ordinal: 3, ..finish };
        let check = |d| check_positive_vote_position_v2(finish, tip, vote, tip, Some(d));
        check(debit).unwrap();
        assert!(check(AcceptedOrigin { event_ordinal: 1, ..vote }).is_err());
        assert!(check(AcceptedOrigin { accepted_tx_ordinal: 2, event_ordinal: 1, ..debit }).is_err());
        assert!(check(AcceptedOrigin { carrier_transaction: vote.carrier_transaction, ..debit }).is_err());
    }

    #[test]
    fn retained_votes_follow_finish_draw_and_previous_carrier_within_selected_tip() {
        let block = NativeHash64([1; 64]);
        let tip = PositiveCertificationDrawOriginV2 { block, daa: 40, blue_score: 7 };
        let carrier = |n: u8| AcceptedOrigin {
            accepting_block: block,
            carrier_block: block,
            carrier_transaction: NativeHash64([n; 64]),
            accepted_tx_ordinal: n.into(),
            event_ordinal: 0,
            accepted_daa: tip.daa,
            accepted_blue_score: tip.blue_score,
        };
        let other = PositiveCertificationDrawOriginV2 { block: NativeHash64([2; 64]), ..tip };
        check_positive_vote_position_v2(carrier(1), tip, carrier(2), tip, None).unwrap();
        assert!(check_positive_vote_position_v2(carrier(2), tip, carrier(2), tip, None).is_err());
        assert!(check_positive_vote_position_v2(carrier(2), tip, carrier(1), tip, None).is_err());
        assert!(check_positive_vote_position_v2(carrier(1), other, carrier(2), tip, None).is_err());
        assert!(check_positive_vote_position_v2(carrier(1), tip, carrier(2), other, None).is_err());
    }
}
