//! RFC-0006 §9.2. No preset enables this contract. The signed ROLE policy
//! commits to the rule, not to a sequence of future Blue scores.
use super::super::{CommonRoleAssignment, CommonRoleFreeze};
use super::{CommonRoleSeat, CommonRoleTerms, RecoveryPlan, RecoveryRound, RoleSource, ScheduleOpening, digest};
use crate::{
    Hash, Hash64,
    config::params::Params,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::stage_capacity::{Allocation, AllocationRefusal},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

mod clock;
mod fresh_intake;
pub mod key_intake;
pub mod receipt;
pub mod selected_edges;
pub mod edge_contract;
mod plan_wire;
mod public_edges;
pub use plan_wire::FollowPlan;

pub(crate) const ROW: &[u8; 8] = b"TB1GEN01";
pub(crate) const BYTES: usize = 3 * 64 + 1 + super::authorization::OPENING_BYTES;
const MAX_SHIFT: u8 = 15;
// Successful opt-in decisions must remain distinguishable in a snapshot
// without consulting the operator's current Params. Refusal codes stay 1..8.
const RESTART_SELECTED: u8 = 0x80;

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, BorshSerialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub prior_params: Hash,
    pub prior_schedule: Hash,
    pub genesis: Hash64,
    pub activation_daa: u64,
    pub blue_after_result: [[u64; 6]; 3],
    pub daa_after_start: [[u64; 2]; 3],
    pub max_shift: u8,
    // The historical Borsh tuple is the input to calendar_id. The domain
    // selects its semantics and rules_id separately commits to the windows.
    #[serde(default, skip_serializing_if = "disabled")]
    #[borsh(skip)]
    pub receipt_calendar: bool,
    /// Require selected pre-draw consent for the next common committee.
    #[serde(default, skip_serializing_if = "disabled")]
    #[borsh(skip)]
    pub candidate_intent: bool,
    /// Funded registration, withdrawal and selected key carrier envelope.
    #[serde(default, skip_serializing_if = "disabled")]
    #[borsh(skip)]
    pub bounded_role_controls: bool,
    /// Protect selected key positions before admitting new demand.
    #[serde(default, skip_serializing_if = "disabled")]
    #[borsh(skip)]
    pub protected_key_intake: bool,
    /// Charge new FastJob candidates against shared supply at admission only.
    #[serde(default, skip_serializing_if = "disabled")]
    #[borsh(skip)]
    pub shared_job_capacity: bool,
    /// New contracts only. Never infer edge semantics from receipt_calendar.
    /// EXEC, PANEL, ROLE are separately bound so a paid refusal cannot stall ROLE.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[borsh(skip)]
    pub edge_commitments: Option<[Hash64; 3]>,
    /// Explicit opt-in. Public use requires the exact release approval. No policy is inferred for historical jobs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[borsh(skip)]
    pub follow_plan: Option<FollowPlan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[borsh(skip)]
    pub restart: Option<super::restart::RestartWindows>,
}

/// Use the candidate's consensus params and DAA. Existing obligations retain
/// their admission contract, even when the selected branch crosses this cut.
pub fn shared_job_capacity_at(params: &Params, daa: u64) -> bool {
    params.palw_tb1_generation.is_some_and(|rules| {
        rules.shared_job_capacity
            && key_intake::enabled(params, daa)
            && rules.activation_daa != u64::MAX
            && rules.genesis == params.genesis.hash
            && rules.ordered()
    })
}

fn disabled(value: &bool) -> bool {
    !*value
}

#[cfg(feature = "private-integration-config")]
impl Params {
    /// The same pinned descriptor must be loaded by all isolated readers,
    /// after manifest assembly. Failure leaves the complete predecessor intact.
    pub fn install_isolated_tb1_generation_file(&mut self, path: &std::path::Path, pin: &str) -> Result<(), String> {
        if !self.is_paid_devnet() || self.palw_tb1_generation.is_some() {
            return Err("TB1 generation input requires a fresh paid devnet predecessor".into());
        }
        let bytes = crate::config::gc2_input::read_pinned_bytes(path, pin, 4096)?;
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct PaidV4 {
            tb1: Rules,
            first_exec_v4_daa: u64,
        }
        let (rules, exec) = match serde_json::from_slice::<Rules>(&bytes) {
            Ok(r) => (r, None),
            Err(_) => {
                let input: PaidV4 = serde_json::from_slice(&bytes).map_err(|e| format!("invalid isolated TB1 generation rules: {e}"))?;
                (input.tb1, Some(input.first_exec_v4_daa))
            }
        };
        if self.palw_tb1_direct.is_some() && exec.is_some() {
            return Err("direct Genesis cannot install the fixed first EXEC calendar".into());
        }
        if !rules.valid(self) {
            return Err("isolated TB1 generation differs from its exact predecessor or capacity contract".into());
        }
        let mut next = self.clone();
        next.palw_tb1_generation = Some(rules);
        if let Some(config) = next.palw_tb1_direct.as_deref() {
            config.successor_terms(&next).map_err(|e|e.to_string())?;
        }
        if let Some(at) = exec {
            use crate::palw_bond_budget_v1::first_lead::Testnet12Fence;
            let fence = Testnet12Fence::isolated(&next).filter(|f| f.activation_daa == at)
                .ok_or("first EXEC requires the ordinary pinned paid devnet calendar")?;
            next.palw_first_lead_t12 = Some(fence);
            next.sync_palw_bond_budget_v1();
        }
        next.validate_palw_v2().map_err(|error| error.to_string())?;
        *self = next;
        Ok(())
    }
}

impl Rules {
    /// Pre-Genesis descriptor. Only the three identities produced by
    /// Genesis and its pinned predecessors are omitted. The registered
    /// assignment binds the full rule ID after predecessor validation.
    pub fn direct_descriptor(&self) -> Hash64 {
        Self {genesis:Hash64::default(),prior_params:Hash::default(),prior_schedule:Hash::default(),..*self}.id()
    }

    pub fn id(&self) -> Hash64 {
        let base = self.calendar_id();
        self.restart.map_or(base, |w| w.rules_id(base))
    }

    pub(crate) fn calendar_id(&self) -> Hash64 {
        let domain = if self.receipt_calendar {
            b"MISAKA/TB1/selected-generation/rules/v2"
        } else {
            b"MISAKA/TB1/selected-generation/rules/v1"
        };
        let original = digest(domain, &borsh::to_vec(self).expect("fixed generation rules"));
        let edges = match self.edge_commitments {
            None => original,
            Some(terms) => digest(b"MISAKA/TB1/selected-generation/edges/v1",
                &borsh::to_vec(&(original, terms)).expect("fixed service commitments")),
        };
        let calendar = self.follow_plan.map_or(edges, |plan| plan.commit(edges));
        let intent = if self.candidate_intent {
            digest(b"MISAKA/TB1/selected-generation/intent/v1", calendar.as_byte_slice())
        } else { calendar };
        let funded = if self.bounded_role_controls {
            digest(b"MISAKA/TB1/selected-generation/funded-controls/v1", intent.as_byte_slice())
        } else { intent };
        let protected = if self.protected_key_intake {
            digest(b"MISAKA/TB1/selected-generation/protected-key-intake/v1", funded.as_byte_slice())
        } else { funded };
        if self.shared_job_capacity {
            digest(b"MISAKA/TB1/selected-generation/shared-job-capacity/v1", protected.as_byte_slice())
        } else { protected }
    }

    pub(crate) fn intent_bytes(&self, max: u32) -> u64 {
        if self.candidate_intent { super::super::intent::charge(max) } else { 0 }
    }

    /// A future profile must not reinterpret a commitment made before its Fence.
    /// This also applies to a retained freeze that publishes after the cut.
    pub(crate) fn selected(
        params: &Params,
        state: &PalwChainStateV2,
        source: &RoleSource,
        terms: &CommonRoleTerms,
        daa: u64,
    ) -> io::Result<Option<Self>> {
        let Some(rule) = params.palw_tb1_generation.filter(|r| daa >= r.activation_daa) else {
            return Ok(None);
        };
        if !matches!(source, RoleSource::Common(_)) {
            return Ok(None);
        }
        let public_edges = params.uses_genesis_contract() && rule.edge_commitments.is_some();
        let matches = rule.id() == terms.next_schedule;
        if !matches && !public_edges { return Ok(None); }
        if let Some(first) = state.tb1_common_direct_start()? {
            let config = crate::palw_tb1::direct::Config::selected(params)?;
            first.validate(config, params)?;
            if !matches || first.daa < rule.activation_daa || params.uses_genesis_contract()
                || !rule.candidate_intent || !rule.receipt_calendar || rule.restart.is_none()
                || rule.edge_commitments.is_none() || !rule.ordered() {
                return Err(io::Error::other("unapproved direct ROLE origin or generation windows"));
            }
            return Ok(Some(rule));
        }
        let origin = state.tb1_common_initial_recovery()?.ok_or_else(|| io::Error::other("missing generation origin"))?;
        if origin.terms.valid_from_daa < rule.activation_daa { return Ok(None); }
        if !matches { return Err(io::Error::other("public successor changed its approved ROLE schedule")); }
        rule.check_public_origin(params, &origin.terms).map_err(io::Error::other)?;
        Ok(Some(rule))
    }

    /// RFC-0006 §§9.4.2, 9.6. The new public Genesis contract must bind
    /// candidacy and the two start windows before the first ROLE selection.
    /// Keep this out of historical readers: retained fixed-Blue assignments
    /// and their liabilities continue under the opening they actually signed.
    fn check_public_windows(&self) -> Result<(), &'static str> {
        if !self.candidate_intent || !self.receipt_calendar {
            return Err("public ROLE successor requires signed candidate intents and the receipt calendar");
        }
        if self.restart.is_none() || !self.ordered() {
            return Err("public ROLE successor requires ordered, disjoint normal and recovery start windows");
        }
        Ok(())
    }

    pub(crate) fn valid(&self, prior: &Params) -> bool {
        let testnet = prior.is_palw_testnet12_genesis()
            && prior.palw_mad2_first.is_some_and(|s| s.activation_daa < self.activation_daa);
        let public = testnet || prior.mainnet_tb1_generation_predecessor(self.activation_daa).is_some();
        #[cfg(feature = "private-integration-config")]
        let network = public || self.isolated_predecessor(prior);
        #[cfg(not(feature = "private-integration-config"))]
        let network = public;
        // An isolated edge descriptor is never a public approval.
        network
            && (self.edge_commitments.is_none() || !public || self.check_public_successor(prior).is_ok())
            && prior.genesis.hash == self.genesis
            && prior.palw_public_gc2.is_none()
            && prior.palw_public_court.is_none()
            && prior.t12_pq_rules.is_none()
            && prior.palw_tb1_generation.is_none()
            && prior.palw_tb1_stage_capacity_policy().is_some_and(|p| {
                p.authenticated_handover && p.short_freeze && p.fits_generation_vss(prior, &self.blue_after_result)
            })
            && (!self.bounded_role_controls || super::super::funded::fits_profile(prior))
            && self.prior_params == prior.consensus_params_id()
            && self.prior_schedule == prior.consensus_schedule_id()
            && self.activation_daa != u64::MAX
            && !prior.fence_schedule_v1().contains(&self.activation_daa)
            && !prior.palw_annual_catalog_activations_v1().contains(&self.activation_daa)
            && prior.palw_common_role_release_v2.is_none_or(|v| v.activation_daa < self.activation_daa)
            && self.ordered()
    }

    // A paid devnet has its own genesis, predecessor and MAD2 manifest.
    // Never synthesize a public FirstEnrollmentV1 adoption there. Only the
    // ordinary funded stage table can exercise this isolated contract.
    #[cfg(feature = "private-integration-config")]
    fn isolated_predecessor(&self, prior: &Params) -> bool {
        prior.is_paid_devnet()
            && prior.genesis.hash != crate::config::genesis::PALW_T12_GENESIS.hash
            && prior.palw_mad2_first.is_none()
            && if let Some(config) = prior.palw_tb1_direct.as_deref() {
                prior.isolated_gc2_profile().is_some_and(|profile|profile.minimal_activation().is_some())
                    && prior.resident_service_v3_active_at(self.activation_daa)
                    && prior.palw_fast_final600_at(self.activation_daa).is_some_and(|p| p.uses_admitted_classes())
                    && self.direct_descriptor()==config.rounds[2].freeze_policy
                    && self.bounded_role_controls && self.protected_key_intake && self.shared_job_capacity
            } else {
                prior.isolated_gc2_profile().is_none() && prior.palw_fast_final600.is_none()
            }
            && prior.palw_common_recovery_cut().is_some_and(|cut| cut < self.activation_daa)
            && prior.palw_common_admission_active_at(self.activation_daa)
            && (crate::palw_tb1::common_rebootstrap::authorized_ruleset(prior).is_some()
                || (crate::palw_tb1::direct::Config::selected(prior).is_ok_and(|c| self.activation_daa < c.start_until_exclusive)
                    && self.check_public_windows().is_ok() && self.edge_commitments.is_some()))
            && prior.palw_tb1_stage_capacity_policy().is_some_and(|p| p.id() == crate::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY.id())
    }

    /// Ordinary paid devnets deliberately have no GC2 profile. Use the
    /// predecessor's fixed ordinary supply only for a valid, active, opt-in
    /// generation on that same private genesis. Never enable GC2 here.
    pub(crate) fn ordinary_edge_supply_at(params: &Params, daa: u64) -> bool {
        #[cfg(feature = "private-integration-config")]
        {
            params.palw_tb1_generation.is_some_and(|rules| {
                rules.edge_commitments.is_some()
                    && rules.activation_daa <= daa
                    && rules.activation_daa != u64::MAX
                    && rules.genesis == params.genesis.hash
                    && params.palw_public_gc2.is_none()
                    && params.palw_public_court.is_none()
                    && params.t12_pq_rules.is_none()
                    && params.palw_tb1_direct.is_none()
                    && rules.isolated_predecessor(params)
                    && rules.ordered()
            })
        }
        #[cfg(not(feature = "private-integration-config"))]
        {
            let _ = (params, daa);
            false
        }
    }

    pub(crate) fn fits(&self, terms: &CommonRoleTerms) -> bool {
        next_terms(terms).is_some()
            && self.ordered()
            && self.daa_after_start[2][1] <= terms.service_until_exclusive.saturating_sub(terms.service_from_daa)
    }

    fn ordered(&self) -> bool {
        let [exec, panel, role] = self.blue_after_result;
        let [e, p, r] = self.daa_after_start;
        let before_close = if self.receipt_calendar { 3 } else { 2 };
        (!self.shared_job_capacity || self.protected_key_intake)
            && (!self.protected_key_intake || self.bounded_role_controls)
            && (!self.bounded_role_controls || self.candidate_intent)
            && (!self.candidate_intent || (self.receipt_calendar && self.restart.is_some()))
            && (self.follow_plan.is_none() || self.edge_commitments.is_some())
            && self.edge_commitments.is_none_or(|ids| {
            self.receipt_calendar && self.restart.is_some() && !ids.contains(&Hash64::default())
                && ids[0] != ids[1] && ids[0] != ids[2] && ids[1] != ids[2]
        })
            && self.max_shift <= MAX_SHIFT
            && (!self.protected_key_intake
                || self.blue_after_result.iter().all(|cuts| cuts[0].checked_add(u64::from(self.max_shift)).is_some_and(|cut| cut >= 11)))
            && self.restart.is_none_or(|w| w.valid() && w.until_offset <= e[0])
            && self.blue_after_result.iter().all(|v| v[0] >= 8 && v.windows(2).all(|w| w[0] < w[1]))
            && exec[5].saturating_sub(panel[4].max(exec[4])) >= before_close
            && panel[5].saturating_sub(exec[5]) >= 9
            && role[5] > panel[5]
            && self.daa_after_start.iter().all(|v| 0 < v[0] && v[0] < v[1])
            && e[1] <= p[0]
            && p[1] <= r[0]
    }

    fn candidate(&self, terms: &CommonRoleTerms, policies: [Hash64; 2], blue: u64, shift: u8) -> Option<ScheduleOpening> {
        let start = terms.service_from_daa;
        let span = terms.service_until_exclusive.checked_sub(start)?;
        if !self.ordered() || shift > self.max_shift || self.daa_after_start[2][1] > span {
            return None;
        }
        let round = |i: usize, freeze_policy| {
            let mut cuts = self.blue_after_result[i];
            for cut in &mut cuts {
                *cut = blue.checked_add(*cut)?.checked_add(u64::from(shift))?;
            }
            let [lo, hi] = self.daa_after_start[i];
            Some(RecoveryRound {
                vss_and_freeze_blue: cuts,
                release_from_daa: start.checked_add(lo)?,
                deadline_exclusive_daa: start.checked_add(hi)?,
                freeze_policy,
            })
        };
        Some(ScheduleOpening {
            rounds: [round(0, policies[0])?, round(1, policies[1])?, round(2, Hash64::default())?],
            blue_stride: 0,
            daa_stride: span,
        })
    }
}

/// Persist even a refusal. Later capacity changes cannot reopen the search.
/// The authenticated ROLE result and the parent state already bind seats and reservations.
#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct Decision {
    pub(crate) source: Hash64,
    pub(crate) predecessor: Hash64,
    pub(crate) rules: Hash64,
    refusal: u8,
    opening: ScheduleOpening,
}

impl Decision {
    /// A finite local key mandate cannot authorize a fixed historical opening,
    /// a refused allocation, or the result of another cohort on a different fork.
    pub fn authorizes_successor(&self, rules: &Rules, predecessor: Hash64, result_block: Hash64) -> bool {
        self.rules == rules.id() && self.predecessor == predecessor && self.source == result_block
            && self.restart_enabled() == rules.restart.is_some() && self.opening().is_ok()
    }

    pub fn restart_enabled(&self) -> bool {
        self.refusal == RESTART_SELECTED
    }

    pub fn opening(&self) -> io::Result<&ScheduleOpening> {
        use AllocationRefusal::*;
        let reason = match self.refusal {
            0 | RESTART_SELECTED if self.opening.blue_stride == 0 => return Ok(&self.opening),
            1 => PolicyUnavailable,
            2 => InvalidPolicy,
            3 => AlreadyReserved,
            4 => ScheduleInfeasible,
            5 => CarrierCapacity,
            6 => CourtMarkerConflict,
            7 => SharedResources,
            8 => OpenAssignmentLimit,
            _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid generation decision")),
        };
        Err(io::Error::new(io::ErrorKind::InvalidData, reason.reason()))
    }

    pub(super) fn result(&self, selected: &CommonRoleAssignment) -> io::Result<Hash64> {
        self.opening()?;
        if self.source != selected.block {
            return Err(io::Error::other("different selected ROLE edge"));
        }
        Ok(digest(b"MISAKA/TB1/selected-generation/authorization/v1", &borsh::to_vec(&(selected.marker(), self))?))
    }
}

pub(super) fn next_terms(terms: &CommonRoleTerms) -> Option<CommonRoleTerms> {
    let span = terms.service_until_exclusive.checked_sub(terms.service_from_daa)?;
    if span == 0 {
        return None;
    }
    Some(CommonRoleTerms {
        service_from_daa: terms.service_until_exclusive,
        service_until_exclusive: terms.service_until_exclusive.checked_add(span)?,
        evidence_until_exclusive: terms.evidence_until_exclusive.checked_add(span)?,
        ..terms.clone()
    })
}

pub(crate) fn plan(opening: &ScheduleOpening, terms: &CommonRoleTerms, seats: &[CommonRoleSeat; 4]) -> Option<RecoveryPlan> {
    let next = next_terms(terms)?;
    if opening.blue_stride != 0
        || opening.daa_stride != terms.service_until_exclusive.checked_sub(terms.service_from_daa)?
        || opening.rounds[2].freeze_policy != Hash64::default()
        || opening
            .rounds
            .iter()
            .any(|r| r.release_from_daa <= terms.service_from_daa || r.deadline_exclusive_daa > terms.service_until_exclusive)
    {
        return None;
    }
    let mut rounds = opening.rounds.clone();
    rounds[2].freeze_policy = next.policy_root();
    let roster = digest(b"MISAKA/TB1/common-role/selected-roster/v1", &borsh::to_vec(seats).ok()?);
    let plan = RecoveryPlan { suite: terms.next_suite, roster, rounds };
    plan.commitments().ok()?;
    Some(plan)
}

fn search(
    rules: &Rules,
    terms: &CommonRoleTerms,
    policies: [Hash64; 2],
    blue: u64,
    seats: &[CommonRoleSeat; 4],
    mut review: impl FnMut(&RecoveryPlan) -> io::Result<Option<AllocationRefusal>>,
) -> io::Result<Option<(ScheduleOpening, u8)>> {
    use AllocationRefusal::*;
    let mut last = None;
    for shift in 0..=rules.max_shift.min(MAX_SHIFT) {
        let Some(opening) = rules.candidate(terms, policies, blue, shift) else { break };
        let Some(candidate) = plan(&opening, terms, seats) else { break };
        let refusal = match review(&candidate)? {
            None => return Ok(Some((opening, 0))),
            Some(PolicyUnavailable) => 1,
            Some(InvalidPolicy) => 2,
            Some(AlreadyReserved) => 3,
            Some(ScheduleInfeasible) => 4,
            Some(CarrierCapacity) => 5,
            Some(CourtMarkerConflict) => 6,
            Some(SharedResources) => 7,
            Some(OpenAssignmentLimit) => 8,
        };
        last = Some((opening, refusal));
    }
    Ok(last)
}

/// Called during native ROLE publication only, never from the signer's moving tip.
pub fn derive(
    params: &Params,
    state: &PalwChainStateV2,
    source: &RoleSource,
    freeze: &CommonRoleFreeze,
    selected: &CommonRoleAssignment,
    blue: u64,
    daa: u64,
) -> io::Result<Option<Decision>> {
    let terms = &freeze.terms;
    let Some(rules) = Rules::selected(params, state, source, terms, daa)? else { return Ok(None) };
    if selected.round != source.round()
        || selected.freeze != freeze.id()
        || freeze.round != selected.round
        || state.last_point().is_none_or(|p| p.block != selected.parent)
        || terms.next_suite != source.plan().suite
    {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "generation origin mismatch"));
    }
    let [e, p, role] = &source.plan().rounds;
    let anchor = clock::Point { blue, daa };
    if rules.receipt_calendar {
        let parent = state.last_point().ok_or(io::ErrorKind::InvalidData)?;
        if !anchor.follows(clock::Point { blue: parent.blue_score, daa: parent.daa_score })
            || !(role.release_from_daa..role.deadline_exclusive_daa).contains(&daa)
            || state.tb1_common_role_freeze(selected.round)?.is_none_or(|r| r.block != freeze.block || r.id() != selected.freeze)
            || state.tb1_short_freeze(selected.round)?.is_none_or(|[cert, block, id]| cert == block || block != freeze.block || id != selected.freeze)
            || state.tb1_common_role_assignment(selected.round)?.is_some()
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "missing selected ROLE prerequisite"));
        }
    }
    let (opening, refusal) = search(&rules, terms, [e.freeze_policy, p.freeze_policy], blue, &selected.seats, |candidate| {
        if rules.receipt_calendar {
            let previous_end = source.plan().rounds.iter().map(|r| r.deadline_exclusive_daa).max().unwrap();
            let first = candidate.rounds.iter().map(|r| r.vss_and_freeze_blue[0]).min().unwrap();
            if !anchor.can_open(
                previous_end.max(terms.service_from_daa),
                candidate.rounds[0].release_from_daa,
                first,
                params.mergeset_size_limit_history().upper_bound(),
                rules.protected_key_intake,
            ) {
                return Ok(Some(AllocationRefusal::ScheduleInfeasible));
            }
        }
        Ok(Allocation::review(params, state, selected.freeze, candidate, blue, daa, terms.evidence_until_exclusive)?.err())
    })?
    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid generation envelope"))?;
    let refusal = if refusal == 0 && rules.restart.is_some() { RESTART_SELECTED } else { refusal };
    Ok(Some(Decision { source: selected.block, predecessor: source.plan_id(), rules: rules.id(), refusal, opening }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
    fn id(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }
    #[test]
    fn direct_descriptor_binds_every_window_before_the_genesis_is_known() {
        let original = rules();
        let changed = Rules { genesis: id(777), ..original };
        assert_eq!(original.direct_descriptor(), changed.direct_descriptor());
        assert_ne!(original.id(), changed.id());
        for altered in [
            Rules { candidate_intent: true, ..original },
            Rules { activation_daa: original.activation_daa + 1, ..original },
            Rules { shared_job_capacity: true, ..original },
        ] {
            assert_ne!(original.direct_descriptor(), altered.direct_descriptor());
        }
    }

    fn rules() -> Rules {
        Rules {
            prior_params: Hash::default(),
            prior_schedule: Hash::default(),
            genesis: id(9),
            activation_daa: 500,
            candidate_intent: false,
            bounded_role_controls: false,
            protected_key_intake: false,
            shared_job_capacity: false,
            edge_commitments: None,
            follow_plan: None,
            receipt_calendar: false,
            restart: None,
            blue_after_result: [[110, 130, 150, 170, 190, 210], [60, 80, 100, 120, 140, 230], [240, 260, 280, 300, 320, 340]],
            daa_after_start: [[100, 110], [112, 120], [160, 185]],
            max_shift: 3,
        }
    }
    #[test]
    fn public_successor_requires_intents_and_both_signed_windows_without_rewriting_legacy() {
        use super::super::restart::RestartWindows;
        let legacy = rules();
        assert!(legacy.ordered());
        assert!(legacy.check_public_windows().is_err());
        let windows = RestartWindows { normal_until_offset: 4, from_offset: 4, until_offset: 100 };
        let successor = Rules { candidate_intent: true, receipt_calendar: true, restart: Some(windows), ..legacy };
        assert!(successor.check_public_windows().is_ok());
        let restored: Rules = serde_json::from_slice(&serde_json::to_vec(&successor).unwrap()).unwrap();
        assert_eq!(successor.id(), restored.id());
        assert!(restored.check_public_windows().is_ok());
        for rejected in [
            Rules { candidate_intent: false, ..successor },
            Rules { receipt_calendar: false, ..successor },
            Rules { restart: None, ..successor },
            Rules { restart: Some(RestartWindows { from_offset: 3, ..windows }), ..successor },
            Rules { restart: Some(RestartWindows { until_offset: 4, ..windows }), ..successor },
            Rules { restart: Some(RestartWindows { until_offset: 101, ..windows }), ..successor },
        ] {
            assert!(rejected.check_public_windows().is_err());
        }
        assert!(legacy.ordered());
    }

    #[test]
    fn receipt_calendar_is_a_separate_commitment_with_legacy_default() {
        let r = rules();
        let old = (r.prior_params, r.prior_schedule, r.genesis, r.activation_daa, r.blue_after_result, r.daa_after_start, r.max_shift);
        let bytes = borsh::to_vec(&old).unwrap();
        assert_eq!(borsh::to_vec(&r).unwrap(), bytes);
        assert_eq!(r.id(), digest(b"MISAKA/TB1/selected-generation/rules/v1", &bytes));
        let legacy = serde_json::to_value(r).unwrap();
        assert!(legacy.get("receipt_calendar").is_none() && legacy.get("restart").is_none());
        assert_eq!(serde_json::from_value::<Rules>(legacy).unwrap(), r);
        let v2 = Rules { receipt_calendar: true, ..r };
        assert_ne!(v2.id(), r.id());
        assert_eq!(serde_json::from_value::<Rules>(serde_json::to_value(v2).unwrap()).unwrap(), v2);
        let restart = super::super::restart::RestartWindows { normal_until_offset: 4, from_offset: 8, until_offset: 100 };
        let combined = Rules { restart: Some(restart), ..v2 };
        assert!(combined.fits(&terms()));
        assert_ne!(combined.id(), v2.id());
        assert_eq!(combined.calendar_id(), v2.id());
        assert_eq!(serde_json::from_value::<Rules>(serde_json::to_value(combined).unwrap()).unwrap(), combined);
        let enrolled = Rules { candidate_intent: true, ..combined };
        assert!(enrolled.fits(&terms()));
        let bounded = Rules { bounded_role_controls: true, ..enrolled };
        assert!(bounded.fits(&terms()));
        assert!(!Rules { bounded_role_controls: true, ..combined }.ordered());
        assert_ne!(enrolled.id(), bounded.id());
        assert_eq!(bounded.calendar_id(),digest(b"MISAKA/TB1/selected-generation/funded-controls/v1", enrolled.calendar_id().as_byte_slice()));
        assert_eq!(borsh::to_vec(&bounded).unwrap(),borsh::to_vec(&enrolled).unwrap());
        assert!(serde_json::to_value(enrolled).unwrap().get("bounded_role_controls").is_none());
        assert_eq!(serde_json::from_value::<Rules>(serde_json::to_value(bounded).unwrap()).unwrap(), bounded);
        assert!(!Rules { candidate_intent: true, ..v2 }.ordered());
        assert_ne!(enrolled.id(), combined.id());
        assert_ne!(enrolled.calendar_id(), combined.calendar_id());
        assert_eq!(serde_json::from_value::<Rules>(serde_json::to_value(enrolled).unwrap()).unwrap(), enrolled);
        let edge = Rules { edge_commitments: Some([id(1), id(2), id(3)]), ..combined };
        assert_ne!(edge.id(), combined.id());
        assert_ne!(edge.id(), Rules { edge_commitments: Some([id(2), id(1), id(3)]), ..edge }.id());
        assert_eq!(serde_json::from_value::<Rules>(serde_json::to_value(edge).unwrap()).unwrap(), edge);
        assert_eq!(borsh::to_vec(&edge).unwrap(), bytes);
        let late = super::super::restart::RestartWindows { until_offset: 101, ..restart };
        assert!(!Rules { restart: Some(late), ..combined }.fits(&terms()));
        let mut narrow = r;
        narrow.blue_after_result[0][4] = narrow.blue_after_result[0][5] - 2;
        assert!(narrow.ordered());
        assert!(!Rules { receipt_calendar: true, ..narrow }.ordered());
    }

    #[test]
    fn shared_job_capacity_requires_protected_intake_and_the_candidate_fence() {
        use crate::config::params::{ForkActivation, palw_t12_shipped_params};
        let mut params = palw_t12_shipped_params();
        params.palw_tb1_common_roles_v1 = Some(ForkActivation::new(400));
        let restart = super::super::restart::RestartWindows { normal_until_offset: 4, from_offset: 8, until_offset: 100 };
        let protected = Rules {
            genesis: params.genesis.hash,
            receipt_calendar: true,
            candidate_intent: true,
            bounded_role_controls: true,
            protected_key_intake: true,
            restart: Some(restart),
            ..rules()
        };
        let shared = Rules { shared_job_capacity: true, ..protected };
        assert!(shared.fits(&terms()));
        let mut old = serde_json::to_value(protected).unwrap();
        assert!(old.get("shared_job_capacity").is_none());
        assert_eq!(serde_json::from_value::<Rules>(old.clone()).unwrap(), protected);
        old["shared_job_capacity"] = false.into();
        assert_eq!(serde_json::from_value::<Rules>(old).unwrap().id(), protected.id());
        assert_eq!(serde_json::from_value::<Rules>(serde_json::to_value(shared).unwrap()).unwrap(), shared);
        assert_eq!(borsh::to_vec(&shared).unwrap(), borsh::to_vec(&protected).unwrap());
        let expected = digest(b"MISAKA/TB1/selected-generation/shared-job-capacity/v1", protected.calendar_id().as_byte_slice());
        assert_eq!(shared.calendar_id(), expected);
        assert_eq!(shared.id(), restart.rules_id(expected));
        assert_ne!(shared.id(), protected.id());

        params.palw_tb1_generation = Some(protected);
        assert!(key_intake::enabled(&params, 500));
        assert!(!shared_job_capacity_at(&params, 500));
        let missing = Rules { protected_key_intake: false, ..shared };
        assert!(!missing.ordered());
        params.palw_tb1_generation = Some(missing);
        assert!(!shared_job_capacity_at(&params, 500));
        params.palw_tb1_generation = Some(shared);
        assert!(!shared_job_capacity_at(&params, 499));
        assert!(shared_job_capacity_at(&params, 500));
        assert!(shared_job_capacity_at(&params, 501));
        params.palw_tb1_common_roles_v1 = None;
        assert!(!shared_job_capacity_at(&params, 501));
    }

    #[test]
    fn protected_key_intake_commits_after_funding_and_before_restart() {
        let restart = super::super::restart::RestartWindows { normal_until_offset: 4, from_offset: 8, until_offset: 100 };
        let funded = Rules {
            receipt_calendar: true,
            candidate_intent: true,
            bounded_role_controls: true,
            restart: Some(restart),
            ..rules()
        };
        let legacy = serde_json::to_value(funded).unwrap();
        assert!(legacy.get("protected_key_intake").is_none());
        assert_eq!(serde_json::from_value::<Rules>(legacy).unwrap(), funded);
        let protected = Rules { protected_key_intake: true, ..funded };
        assert!(protected.fits(&terms()));
        assert!(!Rules { bounded_role_controls: false, ..protected }.ordered());
        let expected = digest(b"MISAKA/TB1/selected-generation/protected-key-intake/v1", funded.calendar_id().as_byte_slice());
        assert_eq!(protected.calendar_id(), expected);
        assert_eq!(protected.id(), restart.rules_id(expected));
        assert_ne!(protected.id(), funded.id());
        assert_eq!(borsh::to_vec(&protected).unwrap(), borsh::to_vec(&funded).unwrap());
        assert_eq!(serde_json::from_value::<Rules>(serde_json::to_value(protected).unwrap()).unwrap(), protected);

        for round in 0..3 {
            let mut at_limit = protected;
            at_limit.blue_after_result[round][0] = 8;
            assert!(at_limit.ordered()); // 8 + 3
            let too_early = Rules { max_shift: 2, ..at_limit };
            assert!(!too_early.ordered()); // 8 + 2
            assert!(Rules { protected_key_intake: false, ..too_early }.ordered());
        }
    }

    fn carrier_rules() -> Rules {
        Rules {
            blue_after_result: [[240, 304, 328, 352, 376, 400], [64, 128, 152, 176, 200, 418], [460, 524, 548, 572, 596, 620]],
            ..rules()
        }
    }
    fn seats() -> [CommonRoleSeat; 4] {
        std::array::from_fn(|i| CommonRoleSeat {
            operator: id(i as u64 + 2),
            bond: PalwBondKeyV2(TransactionOutpoint::new(id(11), i as u32)),
        })
    }
    fn terms() -> CommonRoleTerms {
        CommonRoleTerms {
            next_suite: id(2),
            next_schedule: rules().id(),
            service_from_daa: 600,
            service_until_exclusive: 800,
            evidence_until_exclusive: 840,
            exposure_sompi: 1,
            max_candidates: 4,
        }
    }
    fn policies() -> [Hash64; 2] {
        [id(8), crate::palw_tb1::panel_reply_carrier::replay_policy_id(1)]
    }

    #[test]
    fn unsigned_316_schedule_fits_native_vss_and_six_successor_plans() {
        // Unsigned calendar fixture only. No selected result or public G1 authority is assumed.
        let params = crate::config::params::palw_t12_shipped_params();
        let policy = crate::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY;
        let initial = [[135, 189, 206, 224, 240, 269], [36, 85, 101, 119, 135, 286], [287, 341, 358, 375, 391, 564]];
        let rule = Rules {
            blue_after_result: [[172, 224, 244, 262, 278, 331], [71, 120, 139, 155, 172, 347], [350, 404, 422, 438, 454, 625]],
            daa_after_start: [[136, 143], [144, 152], [284, 316]],
            max_shift: MAX_SHIFT,
            ..rules()
        };
        let split_initial = [[135, 189, 206, 224, 240, 267], [36, 85, 101, 119, 135, 284], [285, 339, 355, 373, 389, 564]];
        assert!(policy.fits_generation_vss(&params, &initial));
        assert!(policy.fits_generation_vss(&params, &split_initial));
        assert!(policy.fits_generation_vss(&params, &rule.blue_after_result));
        let mut current = CommonRoleTerms {
            next_schedule: rule.id(),
            service_until_exclusive: 916,
            evidence_until_exclusive: 1_060,
            max_candidates: 3_300,
            ..terms()
        };
        for generation in 0..6 {
            assert!(rule.fits(&current));
            let next = next_terms(&current).unwrap();
            for shift in 0..=rule.max_shift {
                let opening = rule.candidate(&current, policies(), 150_000 + generation * 632, shift).unwrap();
                let handover = plan(&opening, &current, &seats()).unwrap();
                assert_eq!(handover.rounds[2].freeze_policy, next.policy_root());
                assert_eq!(handover.rounds[2].deadline_exclusive_daa, next.service_from_daa);
            }
            current = next;
        }
        assert_eq!(current.service_from_daa, 600 + 6 * 316);
        assert_eq!(current.evidence_until_exclusive, 1_060 + 6 * 316);
    }

    #[test]
    fn restart_marker_preserves_row_size_and_cannot_reopen_a_refusal() {
        let opening = rules().candidate(&terms(), policies(), 500, 0).unwrap();
        let mut decision = Decision { source: id(1), predecessor: id(2), rules: rules().id(), refusal: 0, opening };
        assert!(!decision.restart_enabled());
        assert!(decision.authorizes_successor(&rules(), id(2), id(1)));
        assert!(!decision.authorizes_successor(&rules(), id(1), id(2)));
        assert!(!decision.authorizes_successor(&carrier_rules(), id(2), id(1)));
        let legacy = borsh::to_vec(&decision).unwrap();
        decision.refusal = RESTART_SELECTED;
        assert!(!decision.authorizes_successor(&rules(), id(2), id(1)));
        let wire = borsh::to_vec(&decision).unwrap();
        assert_eq!(wire.len(), BYTES);
        assert_eq!(legacy.iter().zip(&wire).filter(|(a, b)| a != b).count(), 1);
        let restored: Decision = borsh::from_slice(&wire).unwrap();
        assert!(restored.restart_enabled() && restored.opening().is_ok());
        decision.refusal |= 1;
        assert!(!decision.restart_enabled() && decision.opening().is_err());
    }

    #[test]
    fn operations_and_consensus_use_identical_rules_and_storage() {
        let rule = Rules {
            prior_params: Hash::from_bytes([1; 32]),
            prior_schedule: Hash::from_bytes([2; 32]),
            genesis: Hash64::from_bytes([3; 64]),
            ..rules()
        };
        assert_eq!(
            rule.id().to_string(),
            "f844288746a56235b9a47680852cafe37c6d0d8ab463f371156a82e1a92a461ad93f2f49dd0c1aeeb9cd021bbbc7e9c329beaf39b1ffcd9cba44c5d3fbcfe53b"
        );
        let policy = crate::palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY;
        assert!(policy.reserves_generation(3347, false));
        assert!(!policy.reserves_generation(3348, false));
        assert!(!policy.reserves_generation(3347, true));
        assert!(policy.reserves_generation_booking(3300, true, true, 5634));
        assert!(!policy.reserves_generation_booking(3300, true, true, 5635));
        assert!(!policy.reserves_generation_booking(3300, true, true, u64::MAX));
    }

    #[test]
    fn selected_receipts_are_reloaded_after_parent_replacement() {
        use crate::{
            palw_state_v2::{PalwBlockContextV2, qf1_terminal_court::TABLE},
            palw_tb1::{
                common_role::handover::{Handover, RECORD, authorization::AUTHORITY},
                rebootstrap::RecoveryPurpose::Role, short_freeze, split_windows::Service,
                stage_capacity, vss_public::successor_ready::common_round_ref,
            },
        };
        let (mut params, activation) = crate::palw_tb1::mad2_first::fixture();
        params.install_mad2_first_activation(activation).unwrap();
        let now = activation.activation_daa + 1000;
        let rules = Rules { receipt_calendar: true, activation_daa: now - 100, ..carrier_rules() };
        params.palw_tb1_generation = Some(rules);
        let mut state = PalwChainStateV2::genesis();
        let terms = CommonRoleTerms {
            next_schedule: rules.id(), service_from_daa: now, service_until_exclusive: now + 200,
            evidence_until_exclusive: now + 240, ..terms()
        };
        let assignment = id(111);
        let opening = rules.candidate(&terms, policies(), 1100, 0).unwrap();
        let decision = Decision { source: id(112), predecessor: id(113), rules: rules.id(), refusal: 0, opening: opening.clone() };
        let receipt = Handover {
            epoch_number: 2, block: id(114), parent: id(115), source_round: common_round_ref(decision.predecessor, Role),
            assignment, plan: plan(&opening, &terms, &seats()).unwrap(), seats: seats(), opening,
        };
        let allocation = Allocation::review(&params, &state, assignment, &receipt.plan, 1110, now, terms.evidence_until_exclusive)
            .unwrap().ok().unwrap();
        let result = CommonRoleAssignment {
            block: decision.source, parent: id(110), round: receipt.source_round, freeze: assignment, seats: receipt.seats,
        };
        let role = receipt.round();
        let round = &receipt.plan.rounds[2];
        let blue = round.vss_and_freeze_blue[5] + 5;
        let daa = round.release_from_daa;
        let freeze = CommonRoleFreeze {
            block: id(116), parent: id(117), round: role, ready_cut: id(118), qual_root: id(119),
            qualified_dealer_mask: 15, terms: next_terms(&terms).unwrap(), candidates: seats().to_vec(),
        };
        let key = |prefix: &[u8], value: Hash64| [prefix, value.as_byte_slice()].concat();
        for (k, bytes) in [
            (key(ROW, assignment), borsh::to_vec(&decision).unwrap()),
            (key(b"TB1CRA01", receipt.source_round), borsh::to_vec(&result).unwrap()),
            (key(RECORD, role), borsh::to_vec(&receipt).unwrap()),
            (key(AUTHORITY, assignment), borsh::to_vec(&id(120)).unwrap()),
            (key(stage_capacity::RECORD, assignment), borsh::to_vec(&allocation.reservation).unwrap()),
            (key(b"TB1CRF01", role), borsh::to_vec(&freeze).unwrap()),
        ] {
            state.set_kernel_aux_row_for_tests(TABLE, k, Some(bytes));
        }
        let allowed = |state: &PalwChainStateV2, service, at| receipt::permits(&params, state, assignment, Role, service, blue, at).unwrap();
        state.set_last_point_for_tests(Some(PalwBlockContextV2 { block: id(121), blue_score: blue - 1, daa_score: daa, subsidy: 0 }));
        assert!(allowed(&state, Service::ShortFreeze, daa));
        assert!(!allowed(&state, Service::Release, daa));
        let cert_key = key(short_freeze::TAG, role);
        let cert = [id(121), freeze.block, freeze.id()];
        state.set_kernel_aux_row_for_tests(TABLE, cert_key.clone(), Some(borsh::to_vec(&cert).unwrap()));
        assert!(!allowed(&state, Service::ShortFreeze, daa));
        assert!(allowed(&state, Service::Release, daa));
        assert!(!allowed(&state, Service::Release, round.deadline_exclusive_daa));
        state.set_last_point_for_tests(Some(PalwBlockContextV2 { block: id(122), blue_score: blue - 1, daa_score: daa, subsidy: 0 }));
        state.set_kernel_aux_row_for_tests(TABLE, cert_key, None);
        assert!(!allowed(&state, Service::Release, daa));
    }

    #[test]
    fn native_calendar_is_rechecked_at_successor_start() {
        let (mut params, activation) = crate::palw_tb1::mad2_first::fixture();
        params.install_mad2_first_activation(activation).unwrap();
        let state = PalwChainStateV2::genesis();
        let now = activation.activation_daa + 1000;
        let mut next = CommonRoleTerms {
            next_schedule: carrier_rules().id(),
            service_from_daa: now,
            service_until_exclusive: now + 200,
            evidence_until_exclusive: now + 240,
            ..terms()
        };
        for (i, blue) in [1100, 1510, 1901, 2312, 2719, 3122, 3537].into_iter().enumerate() {
            let assignment = id(100 + i as u64);
            let review = |candidate: &RecoveryPlan, b, d| {
                Allocation::review(&params, &state, assignment, candidate, b, d, next.evidence_until_exclusive)
                    .map(|result| result.err())
            };
            let short = rules().candidate(&next, policies(), blue, 0).unwrap();
            let crowded = plan(&short, &next, &seats()).unwrap();
            assert_eq!(review(&crowded, blue, next.service_from_daa - 10).unwrap(), Some(AllocationRefusal::CarrierCapacity));
            let (opening, refusal) =
                search(&carrier_rules(), &next, policies(), blue, &seats(), |candidate| review(candidate, blue, next.service_from_daa - 10))
                    .unwrap()
                    .unwrap();
            assert_eq!(refusal, 0);
            let plan = plan(&opening, &next, &seats()).unwrap();
            assert!(review(&plan, blue + 10, next.service_from_daa).unwrap().is_none());
            let missed = plan.rounds[1].vss_and_freeze_blue[0];
            assert_eq!(review(&plan, missed, next.service_from_daa).unwrap(), Some(AllocationRefusal::ScheduleInfeasible));
            assert_eq!(
                review(&plan, blue + 10, plan.rounds[0].release_from_daa).unwrap(),
                Some(AllocationRefusal::ScheduleInfeasible)
            );
            next = next_terms(&next).unwrap();
        }
    }

    #[test]
    fn four_distinct_result_edges_no_compounding_or_fallback() {
        let mut terms = terms();
        for (i, blue) in [1000, 1412, 1805, 2222].into_iter().enumerate() {
            let mut calls = 0;
            let (o, code) = search(&rules(), &terms, policies(), blue, &seats(), |_| {
                calls += 1;
                Ok((calls < 3).then_some(AllocationRefusal::CourtMarkerConflict))
            })
            .unwrap()
            .unwrap();
            assert_eq!((calls, code), (3, 0));
            assert_eq!(o.rounds[0].vss_and_freeze_blue[5], blue + 212);
            assert_eq!(o.rounds[1].release_from_daa, 712 + 200 * i as u64);
            assert!(o.next().is_none() && o.successor(&terms).is_none());
            let p = plan(&o, &terms, &seats()).unwrap();
            let row = Decision { source: id(4), predecessor: id(3), rules: rules().id(), refusal: code, opening: o };
            let wire = borsh::to_vec(&row).unwrap();
            assert_eq!(wire.len(), BYTES);
            let restored: Decision = borsh::from_slice(&wire).unwrap();
            let mut selected = CommonRoleAssignment { block: id(4), parent: id(3), round: id(2), freeze: id(1), seats: seats() };
            assert_eq!(row.result(&selected).unwrap(), restored.result(&selected).unwrap());
            selected.block = id(5);
            assert!(row.result(&selected).is_err());
            terms = next_terms(&terms).unwrap();
            assert_eq!(p.rounds[2].freeze_policy, terms.policy_root());
        }
    }

    // Exercise the ordinary stored-row reader without fabricating committee
    // signatures. These projections do not establish native ROLE acceptance.
    #[test]
    fn recurring_terms_reopen_only_the_selected_edge_beyond_256_generations() {
        use crate::{
            palw_state_v2::qf1_terminal_court::TABLE,
            palw_tb1::{common_role::handover::{CURRENT, Handover, RECORD}, rebootstrap::RecoveryPurpose,
                vss_public::successor_ready::common_round_ref},
        };
        let mut state = PalwChainStateV2::genesis();
        let key = |prefix: &[u8], value: Hash64| [prefix, value.as_byte_slice()].concat();
        let mut current = terms();
        let mut previous = id(1000);
        let mut prior: Option<(ScheduleOpening, Hash64, CommonRoleTerms)> = None;
        let mut blue = 1200u64;
        for generation in 2u64..=258 {
            let source_round = common_round_ref(previous, RecoveryPurpose::Role);
            let selected = CommonRoleAssignment {
                block: id(2000 + generation), parent: id(3000 + generation),
                round: source_round, freeze: id(1000 + generation), seats: seats(),
            };
            blue += 403 + generation % 17;
            let shift = (generation % 4) as u8;
            let opening = rules().candidate(&current, policies(), blue, shift).unwrap();
            let decision = Decision { source: selected.block, predecessor: previous,
                rules: rules().id(), refusal: 0, opening: opening.clone() };
            let receipt = Handover {
                epoch_number: generation, block: id(4000 + generation), parent: id(5000 + generation),
                source_round, assignment: selected.freeze, plan: plan(&opening, &current, &selected.seats).unwrap(),
                seats: selected.seats, opening: opening.clone(),
            };
            let round = receipt.round();
            let result_key = key(b"TB1CRA01", source_round);
            state.set_kernel_aux_row_for_tests(TABLE, result_key.clone(), Some(borsh::to_vec(&selected).unwrap()));
            state.set_kernel_aux_row_for_tests(TABLE, key(ROW, selected.freeze), Some(borsh::to_vec(&decision).unwrap()));
            state.set_kernel_aux_row_for_tests(TABLE, key(RECORD, round), Some(borsh::to_vec(&receipt).unwrap()));
            state.set_kernel_aux_row_for_tests(TABLE, CURRENT.to_vec(), Some(borsh::to_vec(&round).unwrap()));
            if let Some((old, old_id, old_terms)) = prior.as_ref() {
                assert!(old.following_terms(&state, *old_id, old_terms).unwrap().is_none());
            }
            let next = opening.following_terms(&state, selected.freeze, &current).unwrap().unwrap();
            assert_eq!(next.policy_root(), receipt.plan.rounds[2].freeze_policy);
            assert_eq!(next.service_from_daa, current.service_until_exclusive);
            assert_eq!(next.evidence_until_exclusive, current.evidence_until_exclusive + 200);
            assert_eq!(next.next_schedule, rules().id());
            assert_eq!(opening.rounds[0].vss_and_freeze_blue[0], blue + 110 + u64::from(shift));
            if matches!(generation, 5 | 6 | 7 | 257) {
                let mut other = selected.clone();
                other.block = id(7000 + generation);
                state.set_kernel_aux_row_for_tests(TABLE, result_key.clone(), Some(borsh::to_vec(&other).unwrap()));
                assert!(opening.following_terms(&state, selected.freeze, &current).unwrap().is_none());
                state.set_kernel_aux_row_for_tests(TABLE, result_key, Some(borsh::to_vec(&selected).unwrap()));
                let changed = CommonRoleTerms { evidence_until_exclusive: current.evidence_until_exclusive + 1, ..current.clone() };
                assert!(opening.following_terms(&state, selected.freeze, &changed).unwrap().is_none());
                assert_eq!(opening.following_terms(&state, selected.freeze, &current).unwrap().unwrap().policy_root(), next.policy_root());
            }
            prior = Some((opening, selected.freeze, current));
            current = next;
            previous = selected.freeze;
        }
    }

    #[test]
    fn recurring_terms_stop_at_clock_overflow_without_mutating_the_signed_window() {
        let mut last = terms();
        last.evidence_until_exclusive = u64::MAX - 200;
        let original = last.policy_root();
        let next = next_terms(&last).unwrap();
        assert_eq!(next.evidence_until_exclusive, u64::MAX);
        assert!(next_terms(&next).is_none());
        assert_eq!(last.policy_root(), original);
        last.service_until_exclusive = u64::MAX;
        assert!(next_terms(&last).is_none());
    }

    #[test]
    fn no_alternative_when_capacity_exhausted_or_clock_invalid() {
        let mut attempts = 0;
        let (opening, refusal) = search(&rules(), &terms(), policies(), 500, &seats(), |_| {
            attempts += 1;
            Ok(Some(AllocationRefusal::SharedResources))
        })
        .unwrap()
        .unwrap();
        assert_eq!(attempts, 4);
        let d = Decision { source: id(1), predecessor: id(2), rules: rules().id(), refusal, opening };
        assert!(d.opening().is_err());
        assert!(!d.authorizes_successor(&rules(), id(2), id(1)));
        assert!(!Rules { max_shift: 16, ..rules() }.ordered());
        assert!(rules().candidate(&terms(), policies(), u64::MAX, 0).is_none());
        let mut invalid = rules();
        invalid.blue_after_result[1][5] = 218;
        assert!(!invalid.ordered());
        assert_ne!(invalid.id(), rules().id());
        assert!(next_terms(&CommonRoleTerms { evidence_until_exclusive: u64::MAX, ..terms() }).is_none());
    }

    #[cfg(feature = "private-integration-config")]
    #[test]
    #[ignore = "requires a separate, operator-pinned paid devnet genesis and its release profile"]
    fn isolated_generation_roundtrip() {
        use crate::{config::paid_devnet::GenesisManifest, fork_id_v1::fork_id_v1};
        use std::path::PathBuf;
        let input = |name| PathBuf::from(std::env::var_os(name).unwrap());
        let manifest = input("TB1_TEST_MANIFEST");
        let pin = std::env::var("TB1_TEST_MANIFEST_SHA256").unwrap();
        let load = || GenesisManifest::load_pinned("devnet-1", &manifest, &pin).unwrap()
            .assemble(&input("TB1_TEST_ECONOMICS")).unwrap();
        let prior = load();
        let file = input("TB1_TEST_RULES");
        let digest = std::env::var("TB1_TEST_RULES_SHA256").unwrap();
        let mut next = prior.clone();
        assert!(next.install_isolated_tb1_generation_file(&file, &"00".repeat(32)).is_err());
        assert!(next.palw_tb1_generation.is_none());
        let (mut public, enrollment) = crate::palw_tb1::mad2_first::fixture();
        public.install_mad2_first_activation(enrollment).unwrap();
        assert!(public.install_isolated_tb1_generation_file(&file, &digest).is_err());
        next.install_isolated_tb1_generation_file(&file, &digest).unwrap();
        let rule = next.palw_tb1_generation.unwrap();
        assert!(!rule.valid(&public));
        assert!(!Rules { genesis: public.genesis.hash, ..rule }.valid(&prior));
        assert!(!Rules { prior_params: Hash::default(), ..rule }.valid(&prior));
        assert!(!Rules { activation_daa: prior.palw_common_recovery_cut().unwrap(), ..rule }.valid(&prior));
        let at = rule.activation_daa;
        assert!(!Rules::ordinary_edge_supply_at(&prior, at));
        assert!(!Rules::ordinary_edge_supply_at(&public, at));
        assert!(!Rules::ordinary_edge_supply_at(&next, at - 1));
        assert_eq!(Rules::ordinary_edge_supply_at(&next, at), rule.edge_commitments.is_some());
        let mut edge = next.clone();
        let trial = Rules { edge_commitments: Some([id(1), id(2), id(3)]), ..rule };
        assert!(trial.valid(&prior));
        edge.palw_tb1_generation = Some(trial);
        assert!(!crate::palw_gc2::shared_court_schedule::selected(&edge, at));
        assert!(!Rules::ordinary_edge_supply_at(&edge, at - 1));
        assert!(Rules::ordinary_edge_supply_at(&edge, at));
        edge.palw_tb1_generation = Some(Rules { genesis: public.genesis.hash, ..trial });
        assert!(!Rules::ordinary_edge_supply_at(&edge, at));
        assert!(next.install_isolated_tb1_generation_file(&file, &digest).is_err());
        assert_eq!(next.consensus_identity_id(), prior.consensus_identity_id());
        assert_eq!(next.consensus_params_id_at_role_cut(at-1), prior.consensus_params_id());
        assert_ne!(next.consensus_params_id_at_role_cut(at), prior.consensus_params_id());
        assert_eq!(fork_id_v1(&next, at-1).fired, fork_id_v1(&prior, at-1).fired);
        assert_ne!(fork_id_v1(&next, at).fired, fork_id_v1(&prior, at).fired);
        let mut restored = load();
        restored.install_isolated_tb1_generation_file(&file, &digest).unwrap();
        assert_eq!(restored.consensus_params_id(), next.consensus_params_id());
        assert_eq!(restored.consensus_schedule_id(), next.consensus_schedule_id());
        assert_eq!(restored.palw_tb1_generation.unwrap().id(), rule.id());
        println!("isolated TB1 {} {} {}", rule.id(), next.consensus_params_id(), next.consensus_schedule_id());
    }

    #[test]
    fn fence_requires_exact_predecessor_and_preserves_earlier_rules() {
        use crate::{config::params::OverrideParams, fork_id_v1::fork_id_v1};
        let (mut prior, enrollment) = crate::palw_tb1::mad2_first::fixture();
        prior.install_mad2_first_activation(enrollment).unwrap();
        let at = enrollment.activation_daa + 100;
        let rule = Rules {
            prior_params: prior.consensus_params_id(),
            prior_schedule: prior.consensus_schedule_id(),
            genesis: prior.genesis.hash,
            activation_daa: at,
            ..carrier_rules()
        };
        assert!(rule.valid(&prior));
        assert!(!Rules { blue_after_result: rules().blue_after_result, ..rule }.valid(&prior));
        assert!(!Rules { activation_daa: enrollment.activation_daa, ..rule }.valid(&prior));
        assert!(!Rules { prior_schedule: Hash::default(), ..rule }.valid(&prior));
        let mut next = prior.clone();
        next.palw_tb1_generation = Some(rule);
        next.validate_palw_v2().unwrap();
        assert_eq!(next.consensus_identity_id(), prior.consensus_identity_id());
        assert_eq!(next.consensus_params_id_at_role_cut(at - 1), prior.consensus_params_id());
        assert_ne!(next.consensus_params_id_at_role_cut(at), prior.consensus_params_id());
        assert_ne!(next.consensus_schedule_id(), prior.consensus_schedule_id());
        assert_eq!(fork_id_v1(&next, at - 1).fired, fork_id_v1(&prior, at - 1).fired);
        assert_ne!(fork_id_v1(&next, at).fired, fork_id_v1(&prior, at).fired);
        let wire = serde_json::to_vec(&OverrideParams::from(next.clone())).unwrap();
        let restored = prior.override_params(serde_json::from_slice(&wire).unwrap()).unwrap();
        assert_eq!(restored.consensus_params_id(), next.consensus_params_id());
    }
}
