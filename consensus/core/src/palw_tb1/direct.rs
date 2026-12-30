//! RFC-0006, explicit first service on a new Genesis only.
//! No network preset selects this format. Its commitment has no post-Genesis
//! outpoints, block IDs, signatures or assignment IDs.
use super::{
    common_keys::CommonDutyKeyBinding,
    common_rebootstrap::CommonRecovery,
    common_role::{
        CommonRoleSeat, funded_common_candidates,
        intent::succession::{self, Application},
    },
    rebootstrap::{RecoveryPlan, RecoveryRound},
    stage_capacity::Allocation,
};
use crate::{
    Hash64,
    config::params::Params,
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{PalwChainStateV2, PalwConsensusObjectV2, palw_operator_id_v2},
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::io;

pub mod funding;
mod registration;
pub use registration::{AUTHENTICATED, REGISTRATION_BLUE, REGISTRATION_DAA, REGISTRATION_EDGES};

pub const REGISTER: &[u8; 8] = b"TB1G1R01";
pub const START: &[u8; 8] = b"TB1G1S01";
pub const GENESIS: &[u8; 8] = b"TB1G1C01";
pub const START_LEN: usize = 8 + 64 * 5;
pub const DOMAINS: [&[u8]; 7] = [
    b"MISAKA/TB1/direct/owner/v1",
    b"MISAKA/TB1/direct/operator/v1",
    b"MISAKA/TB1/direct/duty/v1",
    b"MISAKA/TB1/direct/exec/v1",
    b"MISAKA/TB1/direct/panel/v1",
    b"MISAKA/TB1/direct/role/v1",
    b"MISAKA/TB1/direct/payer/v1",
];

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid TB1 direct first service")
}
fn check(ok: bool) -> io::Result<()> {
    ok.then_some(()).ok_or_else(invalid)
}
fn digest(domain: &[u8], value: &impl BorshSerialize) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new().chain_update(domain).chain_update(borsh::to_vec(value).expect("fixed direct service")).finalize().into(),
    )
}

pub fn is_control(raw: &[u8]) -> bool {
    raw.starts_with(REGISTER) || raw.starts_with(START)
}
pub fn framed(raw: &[u8]) -> bool {
    (raw.starts_with(REGISTER) && raw.len() == succession::JOIN_LEN) || (raw.starts_with(START) && raw.len() == START_LEN)
}

#[derive(Clone, Debug, BorshSerialize, BorshDeserialize)]
pub struct Seat {
    /// Genesis BondRegistered output number. The transaction ID is resolved
    /// only from the authenticated Genesis objects, never the signer.
    pub index: u32,
    pub owner: Hash64,
    pub operator: Hash64,
    pub keys: [Hash64; 4],
    pub payer: Hash64,
    pub fee_cap: u64,
}

#[derive(Clone, Debug, BorshSerialize, BorshDeserialize)]
pub struct Config {
    pub version: u16,
    pub generation: u64,
    pub seats: [Seat; 4],
    pub policy: Hash64,
    pub suite: Hash64,
    pub open_daa: u64,
    pub start_until_exclusive: u64,
    pub service_until_exclusive: u64,
    pub evidence_until_exclusive: u64,
    pub exposure_sompi: u64,
    pub cumulative_cap: u64,
    pub max_candidates: u32,
    pub fault_bound: u8,
    pub common_management: bool,
    /// Outer capacity and ROLE obligations. These do not release a paid
    /// EXEC or PANEL. Independent leases govern every paid round.
    pub rounds: [RecoveryRound; 3],
    pub successor_until_exclusive: u64,
    pub successor_evidence_until_exclusive: u64,
}

impl Config {
    pub fn rules_id() -> Hash64 {
        digest(b"MISAKA/TB1/direct/rules/v1", &(GENESIS, REGISTER, START, 1u16))
    }
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/TB1/direct/genesis/v1", &(self.registration_rules(), self))
    }
    pub fn commitment(&self) -> Vec<u8> {
        [GENESIS.as_slice(), self.id().as_byte_slice()].concat()
    }
    pub fn validate(&self) -> io::Result<()> {
        let zero = Hash64::default();
        check(
            matches!(self.version, 1 | AUTHENTICATED)
                && self.generation == 1
                && self.fault_bound <= 1
                && self.policy != zero
                && self.suite != zero
                && self.exposure_sompi > 0
                && self.max_candidates >= 4
                && self.open_daa < self.start_until_exclusive
                && self.start_until_exclusive < self.service_until_exclusive
                && self.service_until_exclusive < self.evidence_until_exclusive
                && self.evidence_until_exclusive < u64::MAX
                && self.service_until_exclusive < self.successor_until_exclusive
                && self.successor_until_exclusive < self.successor_evidence_until_exclusive
                && self.successor_evidence_until_exclusive < u64::MAX,
        )?;
        let mut ids = std::collections::BTreeSet::new();
        let mut indices = std::collections::BTreeSet::new();
        let mut total = 0u64;
        for seat in &self.seats {
            check(
                indices.insert(seat.index)
                    && seat.fee_cap > 0
                    && seat.payer != zero
                    && ids.insert(seat.owner)
                    && ids.insert(seat.operator)
                    && seat.keys.iter().all(|k| ids.insert(*k)),
            )?;
            total = total.checked_add(seat.fee_cap).ok_or_else(invalid)?;
        }
        RecoveryPlan { suite: self.suite, roster: self.id(), rounds: self.rounds.clone() }.commitments().map_err(|_| invalid())?;
        check(
            !ids.contains(&zero)
                && total <= self.cumulative_cap
                && self
                    .rounds
                    .iter()
                    .all(|r| r.release_from_daa >= self.open_daa && r.deadline_exclusive_daa <= self.service_until_exclusive),
        )?;
        Ok(())
    }
    pub fn selected<'a>(params: &'a Params) -> io::Result<&'a Self> {
        let c = params.palw_tb1_direct.as_deref().ok_or_else(invalid)?;
        c.validate()?;
        check(
            params.genesis.hash != crate::config::genesis::PALW_T12_GENESIS.hash
                && params.genesis.coinbase_payload.ends_with(&c.commitment())
                && params
                    .palw_tb1_stage_capacity_policy()
                    .is_some_and(|p| p.authenticated_handover && p.short_freeze && p.id() == c.policy),
        )?;
        Ok(c)
    }
    pub fn resolve(&self, params: &Params) -> io::Result<[CommonRoleSeat; 4]> {
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err(invalid()) };
        let mut result = Vec::with_capacity(4);
        for spec in &self.seats {
            let mut bonds = bundle.genesis_objects.iter().filter_map(|obj| match obj {
                PalwConsensusObjectV2::BondRegistered { bond, pubkey, operator_pubkey, .. }
                    if bond.0.index == spec.index
                        && pubkey.len() == 2592
                        && operator_pubkey.len() == 2592
                        && palw_operator_id_v2(pubkey) == spec.owner
                        && palw_operator_id_v2(operator_pubkey) == spec.operator =>
                {
                    Some(CommonRoleSeat { operator: spec.operator, bond: *bond })
                }
                _ => None,
            });
            result.push(bonds.next().ok_or_else(invalid)?);
            check(bonds.next().is_none())?;
        }
        result.try_into().map_err(|_| invalid())
    }
    pub(crate) fn assignment_with_plan(
        &self,
        network: Hash64,
        genesis: Hash64,
        seats: &[CommonRoleSeat; 4],
        plan: &RecoveryPlan,
    ) -> Hash64 {
        digest(b"MISAKA/TB1/direct/assignment/v1", &(network, genesis, self.id(), seats, plan))
    }
    pub fn selected_assignment(&self, params: &Params, network: Hash64, seats: &[CommonRoleSeat; 4]) -> io::Result<Hash64> {
        let plan = self.reviewed_plan(params, seats)?;
        Ok(self.assignment_with_plan(network, params.genesis.hash, seats, &plan))
    }
    pub fn successor_terms(&self, params: &Params) -> io::Result<super::common_role::CommonRoleTerms> {
        let rules = params.palw_tb1_generation.ok_or_else(invalid)?;
        check(
            self.id() == Self::selected(params)?.id()
                && rules.genesis == params.genesis.hash
                && rules.direct_descriptor() == self.rounds[2].freeze_policy
                && rules.activation_daa < self.start_until_exclusive
                && rules.candidate_intent
                && rules.receipt_calendar
                && rules.restart.is_some()
                && rules.edge_commitments.is_some()
                && rules.bounded_role_controls
                && rules.protected_key_intake
                && rules.shared_job_capacity,
        )?;
        let terms = super::common_role::CommonRoleTerms {
            next_suite: self.suite,
            next_schedule: rules.id(),
            service_from_daa: self.service_until_exclusive,
            service_until_exclusive: self.successor_until_exclusive,
            evidence_until_exclusive: self.successor_evidence_until_exclusive,
            exposure_sompi: self.exposure_sompi,
            max_candidates: self.max_candidates,
        };
        check(rules.fits(&terms))?;
        terms.check_candidate_storage(params).map_err(|_| invalid())?;
        Ok(terms)
    }
    pub fn reviewed_plan(&self, params: &Params, seats: &[CommonRoleSeat; 4]) -> io::Result<RecoveryPlan> {
        check(*seats == self.resolve(params)?)?;
        let mut plan = self.plan(seats);
        plan.rounds[2].freeze_policy = self.successor_terms(params)?.policy_root();
        plan.commitments().map_err(|_| invalid())?;
        Ok(plan)
    }
    pub fn scope(&self, assignment: Hash64, seat: u8) -> Hash64 {
        digest(b"MISAKA/TB1/direct/consent/v1", &(self.id(), assignment, seat))
    }
    fn plan(&self, seats: &[CommonRoleSeat; 4]) -> RecoveryPlan {
        RecoveryPlan { suite: self.suite, roster: CommonRecovery::roster(seats), rounds: self.rounds.clone() }
    }
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct Registration {
    pub application: Application,
    pub binding: CommonDutyKeyBinding,
    pub transaction: Hash64,
    pub block: Hash64,
    pub blue: u64,
    pub daa: u64,
    pub paid: u64,
}
impl Registration {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/TB1/direct/registration/v1", self)
    }
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct StartReceipt {
    pub network: Hash64,
    pub genesis: Hash64,
    pub configuration: Hash64,
    pub assignment: Hash64,
    pub authority: Hash64,
    pub seats: [CommonRoleSeat; 4],
    pub plan: RecoveryPlan,
    pub commitments: [Hash64; 4],
    pub registrations: [Hash64; 4],
    pub transaction: Hash64,
    pub block: Hash64,
    pub parent: Hash64,
    pub policy: Hash64,
    pub reservations: Hash64,
    pub blue: u64,
    pub daa: u64,
    pub service_from_daa: u64,
    pub service_until_exclusive: u64,
    pub evidence_until_exclusive: u64,
    pub exposure_sompi: u64,
}
impl StartReceipt {
    fn derive_authority(&self) -> Hash64 {
        digest(
            b"MISAKA/TB1/direct/authority/v1",
            &(self.assignment, self.registrations, self.transaction, self.block, self.parent, self.reservations),
        )
    }
    pub fn validate(&self, config: &Config, params: &Params) -> io::Result<()> {
        let plan = config.reviewed_plan(params, &self.seats)?;
        self.validate_with_plan(config, params.genesis.hash, &plan)
    }
    fn validate_with_plan(&self, config: &Config, genesis: Hash64, plan: &RecoveryPlan) -> io::Result<()> {
        config.validate()?;
        self.structural()?;
        check(
            self.genesis == genesis
                && self.configuration == config.id()
                && self.policy == config.policy
                && self.assignment == config.assignment_with_plan(self.network, genesis, &self.seats, plan)
                && self.daa >= config.open_daa
                && self.daa < config.start_until_exclusive
                && self.service_until_exclusive == config.service_until_exclusive
                && self.evidence_until_exclusive == config.evidence_until_exclusive
                && self.exposure_sompi == config.exposure_sompi
                && self.seats.iter().zip(&config.seats).all(|(a, b)| a.bond.0.index == b.index && a.operator == b.operator)
                && borsh::to_vec(&self.plan)? == borsh::to_vec(plan)?,
        )
    }
    pub(crate) fn structural(&self) -> io::Result<()> {
        check(
            self.block != self.parent
                && self.authority == self.derive_authority()
                && self.service_from_daa == self.daa
                && self.daa < self.service_until_exclusive
                && self.service_until_exclusive < self.evidence_until_exclusive
                && self.exposure_sompi > 0
                && self.plan.roster == CommonRecovery::roster(&self.seats)
                && ![
                    self.network,
                    self.genesis,
                    self.configuration,
                    self.assignment,
                    self.authority,
                    self.transaction,
                    self.block,
                    self.parent,
                    self.policy,
                    self.reservations,
                ]
                .contains(&Hash64::default())
                && [self.commitments, self.registrations]
                    .iter()
                    .all(|ids| ids.iter().enumerate().all(|(i, id)| *id != Hash64::default() && !ids[..i].contains(id))),
        )?;
        self.plan.commitments().map_err(|_| invalid())?;
        Ok(())
    }
}

pub fn fee_conflict(state: &PalwChainStateV2, points: &[TransactionOutpoint]) -> io::Result<bool> {
    succession::conflict(state, points)
}

pub fn start_payload(assignment: Hash64, registrations: [Hash64; 4]) -> Vec<u8> {
    borsh::to_vec(&(START, assignment, registrations)).expect("fixed start")
}
pub fn register_message(application: &Application) -> Vec<u8> {
    borsh::to_vec(&(REGISTER, application)).expect("fixed direct consent")
}

#[derive(Clone)]
pub struct Verified {
    pub(crate) parent: Hash64,
    pub(crate) action: Action,
}
#[derive(Clone)]
pub(crate) enum Action {
    Seat(Box<Registration>),
    Start(Box<StartReceipt>, Box<Allocation>),
}

mod verify;
pub use verify::{check_app, verify, verify_registration_payload};
#[cfg(test)]
mod config_tests;
