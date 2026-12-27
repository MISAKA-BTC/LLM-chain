//! New one-term proposal, evaluated on a disposable transition builder.
//! The old assignment, certified successor slot and initial recovery are immutable.
use super::{Incident, TABLE, invalid, selected};
use crate::{
    Hash64,
    config::params::Params,
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{
        PalwBlockContextV2, PalwChainStateV2, PalwTransitionExtrasV1, TransitionBuilder, bmr1::common_tb1,
        qf1_terminal_court::commit_stage_allocation,
    },
    palw_tb1::{
        common_keys::{BODY_LEN, CHANNEL_ROW},
        common_rebootstrap::CommonRecovery,
        common_role::funded_common_candidates,
        stage_capacity::Allocation,
    },
    tx::TransactionOutpoint,
};
use borsh::BorshSerialize;
use sha3::{Digest, Sha3_512};
use std::io;

pub(super) fn anchor() -> Hash64 {
    "283e69a9ea932c7d93868300a22eff51ba33e33d5377b414e45e6b630438dc7caac9bf9b77dd6d0755e0db87ad07e6e8fc075b3fc8daa16e8637ac32740dee77"
        .parse()
        .expect("fixed DAA 36536 block")
}

pub(super) const OWNER: &[u8] = b"MISAKA/T12/expired-keys/owner/v1";
const ID: &[u8] = b"MISAKA/T12/expired-keys/contract/v1";
pub(super) const RECORD: &[u8] = b"TB1/T12/expired-keys/review/v1/";
pub(super) const SIG: usize = 4627;
pub(super) const PACKET: usize = BODY_LEN + 2 * SIG + 3 * CHANNEL_ROW;

/// The candidate rule digest is externally pinned in a future versioned
/// profile, never inferred from a proposal by its submitter.
#[derive(Clone, BorshSerialize, borsh::BorshDeserialize)]
pub struct Draft {
    pub incident: Hash64,
    pub rules: Hash64,
    pub fence: u64,
    pub enrollment_end: u64,
    pub terms: CommonRecovery,
    pub keys: [Hash64; 4],
}
// The calendar is public source data, not evidence of custody or of a
// selected branch. No authority or owner credentials can be built from it.
#[derive(Clone, Copy)]
pub(super) struct Calendar<'a> {
    pub id: Hash64,
    pub initial: &'a CommonRecovery,
    pub generation_rule: Hash64,
}
impl<'a> From<&'a Incident> for Calendar<'a> {
    fn from(incident: &'a Incident) -> Self {
        Self { id: incident.id, initial: &incident.initial, generation_rule: incident.generation_rule }
    }
}

impl Draft {
    /// Fix the new calendar before any signatures. A later inclusion cannot
    /// slide a deadline. No owner, role order, or credential is caller-selected.
    pub fn derive(
        incident: &Incident,
        rule: Hash64,
        fence: u64,
        origin: u64,
        blue: u64,
        anchor: Hash64,
        keys: [Hash64; 4],
    ) -> io::Result<Self> {
        Self::derive_calendar(incident.into(), rule, fence, origin, blue, anchor, keys)
    }

    fn derive_calendar(
        incident: Calendar<'_>,
        rule: Hash64,
        fence: u64,
        origin: u64,
        blue: u64,
        anchor: Hash64,
        keys: [Hash64; 4],
    ) -> io::Result<Self> {
        let mut t = incident.initial.clone();
        let plus = |d| origin.checked_add(d).ok_or_else(invalid);
        let first_blue = t.plan.rounds[0].vss_and_freeze_blue[0].checked_sub(135).ok_or_else(invalid)?;
        let old = t.valid_from_daa;
        if rule == Hash64::default()
            || fence < 36852
            || origin < fence
            || blue <= first_blue
            || anchor != self::anchor()
            || anchor == t.stable_anchor
            || plus(776).is_err()
        {
            return Err(invalid());
        }
        t.predecessor = incident.id;
        t.generation = 3;
        t.valid_from_daa = origin;
        t.deadline_exclusive_daa = plus(16)?;
        t.stable_anchor = anchor;
        for r in &mut t.plan.rounds {
            for cut in &mut r.vss_and_freeze_blue {
                *cut = blue.checked_add(cut.checked_sub(first_blue).ok_or_else(invalid)?).ok_or_else(invalid)?;
            }
            r.release_from_daa = plus(r.release_from_daa.checked_sub(old).ok_or_else(invalid)?)?;
            r.deadline_exclusive_daa = plus(r.deadline_exclusive_daa.checked_sub(old).ok_or_else(invalid)?)?;
        }
        let mut following = t.terms.clone();
        following.service_from_daa = plus(316)?;
        following.service_until_exclusive = plus(632)?;
        following.evidence_until_exclusive = plus(776)?;
        // G1 commits to a template, the next ROLE to the generation rule.
        following.next_schedule = incident.generation_rule;
        t.plan.rounds[2].freeze_policy = following.policy_root();
        t.terms.service_from_daa = plus(16)?;
        t.terms.service_until_exclusive = plus(316)?;
        t.terms.evidence_until_exclusive = plus(460)?;
        t.terms.next_schedule = CommonRecovery::schedule(&t.plan);
        Ok(Self { incident: incident.id, rules: rule, fence, enrollment_end: plus(16)?, terms: t, keys })
    }

    pub fn id(&self) -> io::Result<Hash64> {
        Ok(Hash64::from_bytes(Sha3_512::new().chain_update(ID).chain_update(borsh::to_vec(self)?).finalize().into()))
    }

    pub(super) fn check(&self, incident: &Incident, rule: Hash64, at: &PalwBlockContextV2) -> io::Result<Hash64> {
        self.check_calendar(incident.into(), rule, at)
    }

    pub(super) fn check_calendar(&self, incident: Calendar<'_>, rule: Hash64, at: &PalwBlockContextV2) -> io::Result<Hash64> {
        let t = &self.terms;
        let a = t.valid_from_daa;
        let plus = |offset| a.checked_add(offset).ok_or_else(invalid);
        // The failed G2 service is never displaced. Its evidence tail may
        // overlap and must remain fully backed throughout its original life.
        if rule == Hash64::default()
            || self.rules != rule
            || self.incident != incident.id
            || self.fence < 36852
            || self.fence >= self.enrollment_end
            || self.enrollment_end != plus(16)?
            || self.fence > a
            || !(a..self.enrollment_end).contains(&at.daa_score)
            || plus(776).is_err()
            || t.deadline_exclusive_daa != self.enrollment_end
            || t.generation != 3
            || t.predecessor != incident.id
            || t.seats != incident.initial.seats
            || t.genesis != incident.initial.genesis
            || t.ruleset != incident.initial.ruleset
            || t.stable_anchor != anchor()
            || t.stable_anchor == incident.initial.stable_anchor
            || t.plan.suite != incident.initial.plan.suite
            || t.plan.roster != CommonRecovery::roster(&t.seats)
            || t.terms.next_suite != t.plan.suite
            || t.terms.next_schedule != CommonRecovery::schedule(&t.plan)
            || t.terms.exposure_sompi != incident.initial.terms.exposure_sompi
            || t.terms.max_candidates != incident.initial.terms.max_candidates
            || t.terms.service_from_daa != self.enrollment_end
            || t.terms.service_until_exclusive != plus(316)?
            || t.terms.evidence_until_exclusive != plus(460)?
            || self.keys.iter().enumerate().any(|(i, k)| *k == Hash64::default() || self.keys[..i].contains(k))
            || t.plan.rounds.iter().any(|r| r.vss_and_freeze_blue[0].saturating_sub(at.blue_score) < 2)
        {
            return Err(invalid());
        }
        // A recomputed schedule hash alone does not require the approved
        // spacing of all three rounds or the downstream ROLE policy.
        let blue = t.plan.rounds[0].vss_and_freeze_blue[0].checked_sub(135).ok_or_else(invalid)?;
        let canonical = Self::derive_calendar(incident, rule, self.fence, a, blue, anchor(), self.keys)?;
        if borsh::to_vec(&canonical)? != borsh::to_vec(self)? {
            return Err(invalid());
        }
        t.plan.commitments().map_err(io::Error::other)?;
        self.id()
    }
}

/// Local result only. It cannot be decoded as a transaction, a signed
/// handover, or an enabled role. No delta escapes the review.
#[derive(Debug, Eq, PartialEq)]
pub struct Review {
    pub contract: Hash64,
    pub parent: Hash64,
    pub candidate: Hash64,
    pub reserved_until: u64,
    pub reference: [Hash64; 5],
    /// Only a separate close with all four selected originals can populate this.
    pub service: Option<super::ServiceReview>,
}

/// One complete proof per seat in canonical order. No fallback to a
/// previous owner authorization, a worker signature or a BFT decision.
pub(super) fn verify_keys(
    incident: &Incident,
    draft: &Draft,
    id: Hash64,
    owners: [&[u8]; 4],
    packets: [&[u8]; 4],
) -> io::Result<[Hash64; 5]> {
    let mut parts = super::Parts::new(incident, draft, id, owners)?;
    for (i, packet) in packets.into_iter().enumerate() {
        parts.insert(i, packet)?;
    }
    parts.reference()
}

/// Separate from all public admission paths. Check a complete T12 proposal
/// using the native funds and capacity writers on an isolated state copy.
/// Refuse a tip change or import in progress even if the sink returns to its
/// original value. Only the native DAG may decide whether the expiry is stable.
pub fn review(
    native: &dyn crate::api::ConsensusApi,
    params: &Params,
    state: &PalwChainStateV2,
    at: &PalwBlockContextV2,
    extras: &PalwTransitionExtrasV1,
    rule: Hash64,
    draft: &Draft,
    packets: [&[u8]; 4],
    unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> io::Result<Review> {
    pinned(native, state, || review_inner(params, state, at, extras, rule, draft, packets, None, unspent))
}

pub(super) fn pinned<T>(
    native: &dyn crate::api::ConsensusApi,
    state: &PalwChainStateV2,
    check: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let parent = state.last_point().ok_or_else(invalid)?.block;
    pinned_tip(native, parent, check)
}

pub(super) fn pinned_tip<T>(
    native: &dyn crate::api::ConsensusApi,
    parent: Hash64,
    check: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let pin = || -> io::Result<_> {
        let (status, good) = native.pruning_import_status().map_err(io::Error::other)?;
        if !good
            || status.active.is_some()
            || status.utxos_started
            || status.utxos_imported
            || native.is_consensus_in_transitional_ibd_state()
            || native.get_checked_sink_v1().map_err(io::Error::other)? != parent
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let (finality, stable) = native.palw_tb1_recovery_anchor(parent, anchor())?;
        if !stable || finality == Hash64::default() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok((status.epoch, finality))
    };
    let before = pin()?;
    let answer = check()?;
    if pin()? != before {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(answer)
}
pub(super) fn review_inner(
    params: &Params,
    state: &PalwChainStateV2,
    at: &PalwBlockContextV2,
    extras: &PalwTransitionExtrasV1,
    rule: Hash64,
    draft: &Draft,
    packets: [&[u8]; 4],
    close: Option<super::enrollment::Opening>,
    mut unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> io::Result<Review> {
    let incident = selected(params, state)?.ok_or_else(invalid)?;
    let prepared = prepare(params, state, at, extras, &incident, rule, draft, &mut unspent)?;
    let (result, _) = prepared.apply(packets, close)?;
    Ok(result)
}

/// Diagnostic results only. Possession of this value cannot authorize
/// a service, reserve a UTXO or replace an owner's consent.
#[derive(Debug, Eq, PartialEq)]
pub struct FundingReview {
    pub contract: Hash64,
    pub parent: Hash64,
    pub eligible_candidates: usize,
    pub exposure_per_bond: u64,
    pub already_held: [u64; 4],
    pub held_after: [u64; 4],
    pub evidence_until_exclusive: u64,
    pub reservation: Hash64,
}

// Never expose the trial ledger to a caller. Any error drops all four lots,
// the reservation and all changes to the release index together.
pub(super) struct Prepared<'a> {
    builder: TransitionBuilder<'a>,
    params: &'a Params,
    incident: &'a Incident,
    draft: &'a Draft,
    at: &'a PalwBlockContextV2,
    owners: [&'a [u8]; 4],
    result: FundingReview,
    pub(super) allocation: Allocation,
}

pub(super) fn reserve(
    b: &mut TransitionBuilder<'_>,
    at: &PalwBlockContextV2,
    id: Hash64,
    draft: &Draft,
    allocation: &Allocation,
) -> Result<(), crate::palw_state_v2::PalwStateV2Error> {
    let t = &draft.terms;
    common_tb1::bind(
        b,
        at,
        id,
        &t.seats.map(|s| (s.operator, s.bond)),
        t.terms.service_until_exclusive,
        t.terms.evidence_until_exclusive,
        t.terms.exposure_sompi,
    )?;
    commit_stage_allocation(b, at, id, allocation)
}

pub(super) fn prepare<'a>(
    params: &'a Params,
    state: &'a PalwChainStateV2,
    at: &'a PalwBlockContextV2,
    extras: &'a PalwTransitionExtrasV1,
    incident: &'a Incident,
    rule: Hash64,
    draft: &'a Draft,
    mut unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> io::Result<Prepared<'a>> {
    let p = state.last_point().ok_or_else(invalid)?;
    let id = draft.check(incident, rule, at)?;
    let t = &draft.terms;
    if at.block == Hash64::default()
        || at.block == p.block
        || p.daa_score < draft.fence
        || at.blue_score <= p.blue_score
        || at.daa_score < p.daa_score
        || extras.common_role_release_v2 != params.palw_common_role_release_v2_active_at(at.daa_score)
        || state.tb1_common_joint_ready(id)?.is_some()
        || t.seats.iter().enumerate().any(|(i, s)| t.seats[..i].iter().any(|old| old.bond == s.bond || old.operator == s.operator))
        || !params.palw_tb1_generation.is_some_and(|r| r.public_edge_contract(params))
        || state.tb1_common_service_duty(id).map_err(io::Error::other)?.is_some()
        || state.tb1_cohort_authority(id)?.is_some()
        || state.tb1_stage_reservation(id)?.is_some()
    {
        return Err(invalid());
    }
    crate::palw_tb1::common_rebootstrap::review_edge_calendar(t, params, at.blue_score).map_err(io::Error::other)?;
    t.terms.check_release_storage_at(params, at.daa_score).map_err(io::Error::other)?;
    let allocation = Allocation::check(params, state, id, &t.plan, at.blue_score, at.daa_score, t.terms.evidence_until_exclusive)?
        .ok_or_else(invalid)?;
    super::enrollment::capacity::opening(params, state, at, &allocation.reservation)?;
    let eligible = funded_common_candidates(params, state, t.terms.exposure_sompi, t.terms.max_candidates, &mut unspent)
        .map_err(io::Error::other)?;
    let mut owners: [&[u8]; 4] = [&[]; 4];
    for (i, seat) in t.seats.iter().enumerate() {
        if !eligible.contains(seat) {
            return Err(invalid());
        }
        let bond = state.bond(&seat.bond).ok_or_else(invalid)?;
        if bond.operator_id != seat.operator {
            return Err(invalid());
        }
        owners[i] = &bond.pubkey;
    }
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err(invalid()) };
    let mut b = TransitionBuilder::try_new(state, &bundle.state, false, false, false, false, extras).map_err(io::Error::other)?;
    reserve(&mut b, at, id, draft, &allocation).map_err(io::Error::other)?;
    for i in 0..4 {
        if !b.state.tb1_mining_duty_backed(id, i, at.daa_score, &mut unspent).map_err(io::Error::other)? {
            return Err(invalid());
        }
    }
    let already_held = t.seats.map(|seat| state.bmr1_source(seat.bond).map_or(0, |s| s.reserved));
    let mut held_after = [0; 4];
    for (i, seat) in t.seats.iter().enumerate() {
        let source = b.state.bmr1_source(seat.bond).ok_or_else(invalid)?;
        if Some(source.reserved) != already_held[i].checked_add(t.terms.exposure_sompi) {
            return Err(invalid());
        }
        held_after[i] = source.reserved;
    }
    let reservation = b.state.tb1_stage_reservation(id)?.ok_or_else(invalid)?;
    if reservation.assignment != id || reservation.accepted_blue != at.blue_score || reservation.accepted_daa != at.daa_score {
        return Err(invalid());
    }
    reservation.check_plan_intervals(&t.plan, t.terms.evidence_until_exclusive)?;
    let result = FundingReview {
        contract: id,
        parent: p.block,
        eligible_candidates: eligible.len(),
        exposure_per_bond: t.terms.exposure_sompi,
        already_held,
        held_after,
        evidence_until_exclusive: t.terms.evidence_until_exclusive,
        reservation: reservation.id(),
    };
    Ok(Prepared { allocation, builder: b, params, incident, draft, at, owners, result })
}

impl<'a> Prepared<'a> {
    pub(super) fn apply(
        self,
        packets: [&[u8]; 4],
        close: Option<super::enrollment::Opening>,
    ) -> io::Result<(Review, TransitionBuilder<'a>)> {
        let Self { allocation: _, builder: mut b, params, incident, draft, at, owners, result } = self;
        let id = result.contract;
        let reference = verify_keys(incident, draft, id, owners, packets)?;
        record(&mut b, incident, reference, at.block)?;
        let service = close
            .map(|opening| super::origin::connect(&mut b, params, incident, draft, at, reference, opening, packets))
            .transpose()?;
        Ok((
            Review {
                contract: id,
                parent: result.parent,
                candidate: at.block,
                reserved_until: result.evidence_until_exclusive,
                reference,
                service,
            },
            b,
        ))
    }
}

/// Pre-signature preflight. The parent and all balances are read directly
/// from the node. Repeat on the accepting branch even after a positive result.
impl super::ReviewContract {
    pub fn review_funding(
        &self,
        native: &dyn crate::api::ConsensusApi,
        params: &Params,
        parent: Hash64,
        at: &PalwBlockContextV2,
        extras: &PalwTransitionExtrasV1,
    ) -> io::Result<FundingReview> {
        use crate::palw_tb1::common_role::handover::generation::edge_contract::anchor::initial;
        pinned_tip(native, parent, || {
            let state = initial::at(native, parent, parent, |s| Ok(s.clone()))?;
            let incident = selected(params, &state)?.ok_or_else(invalid)?;
            let trial = prepare(params, &state, at, extras, &incident, self.rule, &self.draft, |out| {
                native.get_virtual_utxo_entry(*out).map(|e| e.amount)
            })?;
            Ok(trial.result)
        })
    }
}

pub(super) fn record(b: &mut TransitionBuilder<'_>, incident: &Incident, reference: [Hash64; 5], block: Hash64) -> io::Result<()> {
    let id = reference[0];
    if reference.iter().enumerate().any(|(i, k)| *k == Hash64::default() || reference[..i].contains(k)) {
        return Err(invalid());
    }
    let key = incident.consumption_key();
    let record = [RECORD, id.as_byte_slice()].concat();
    let rows = &b.state.kernel_route.as_ref().ok_or_else(invalid)?.aux;
    if id == Hash64::default()
        || block == Hash64::default()
        || rows.contains_key(&(TABLE, key.clone()))
        || rows.contains_key(&(TABLE, record.clone()))
        || b.state.tb1_cohort_successor(incident.authority)?.is_some()
    {
        return Err(invalid());
    }
    b.write_kernel_row_encoded_v1(TABLE, &record, Some(&(incident.id, incident.authority, block, reference)))
        .map_err(io::Error::other)?;
    b.write_kernel_row_encoded_v1(TABLE, &key, Some(&id)).map_err(io::Error::other)
}

#[cfg(test)]
mod funding_tests;
