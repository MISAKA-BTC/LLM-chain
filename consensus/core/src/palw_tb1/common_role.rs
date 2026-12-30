//! Candidate snapshots for the common-duty successor of the first testnet-12 ROLE round.
pub mod handover;
pub mod intent;
pub mod funded;
pub mod promotion;

use super::{
    rebootstrap::{RecoveryPurpose, RecoveryReceipt},
    releases::Tb1BeaconSeed,
    vss_public::successor_ready::{RetainedReadyCut, SuccessorReadyCut},
};
use crate::{
    Hash64,
    config::params::Params,
    mldsa87_primitives::MLDSA87_PUBKEY_LEN,
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{
        PalwBondKeyV2, PalwChainStateV2, PalwConsensusObjectV2, PalwRcoreGateV1, palw_bond_may_take_work_v2, palw_operator_id_v2, palw_rcore_gate_room_v1,
    },
    tx::TransactionOutpoint,
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{
    Digest, Sha3_512, Shake256,
    digest::{ExtendableOutput, Update, XofReader},
};
use std::collections::BTreeMap;
#[cfg(test)]
use std::collections::BTreeSet;

#[derive(Clone, BorshDeserialize, BorshSerialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommonRoleTerms {
    pub next_suite: Hash64,
    pub next_schedule: Hash64,
    pub service_from_daa: u64,
    pub service_until_exclusive: u64,
    pub evidence_until_exclusive: u64,
    pub exposure_sompi: u64,
    pub max_candidates: u32,
}

fn digest(domain: &[u8], bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(domain).chain_update(bytes).finalize().into())
}

impl CommonRoleTerms {
    pub fn check_candidate_storage(&self, params: &Params) -> Result<(), &'static str> {
        if params.palw_tb1_stage_capacity_policy().is_some_and(|policy|
            policy.authenticated_handover && !policy.reserves_public_evidence(self.max_candidates)
        ) {
            return Err("ROLE candidate and assignment evidence exceeds reserved storage");
        }
        Ok(())
    }

    pub fn check_release_storage_at(&self, params: &Params, acceptance_daa: u64) -> Result<(), &'static str> {
        if params.palw_common_role_release_v2_active_at(acceptance_daa)
            && !params.palw_tb1_stage_capacity_policy()
                .is_some_and(|p| p.reserves_common_role_release_v2(self.max_candidates, params.isolated_gc2_profile().is_some()))
        {
            return Err("new ROLE release index exceeds the original evidence reserve");
        }
        Ok(())
    }

    pub fn policy_root(&self) -> Hash64 {
        digest(b"MISAKA/TB1/common-role/terms/v1", &borsh::to_vec(self).expect("fixed terms"))
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, BorshDeserialize, BorshSerialize)]
pub struct CommonRoleSeat {
    pub operator: Hash64,
    pub bond: PalwBondKeyV2,
}

#[derive(Clone, BorshDeserialize, BorshSerialize)]
pub struct CommonRoleFreeze {
    pub block: Hash64,
    pub parent: Hash64,
    pub round: Hash64,
    pub ready_cut: Hash64,
    pub qual_root: Hash64,
    pub qualified_dealer_mask: u8,
    pub terms: CommonRoleTerms,
    pub candidates: Vec<CommonRoleSeat>,
}

pub fn qualification_root(ready: &SuccessorReadyCut) -> Result<Hash64, &'static str> {
    if ready.qualified_dealers().count() < 3 {
        return Err("insufficient ROLE Ready dealers");
    }
    let mut masks = [0u8; 4];
    for (dealer, holders) in ready.holders.iter().enumerate() {
        if !holders.is_empty() && ready.ends[dealer].is_none() {
            return Err("ROLE Ready without dealer end");
        }
        for &slot in holders {
            if slot >= 4 {
                return Err("unknown ROLE Ready seat");
            }
            masks[dealer] |= 1 << slot;
        }
    }
    let cut = RetainedReadyCut {
        round: ready.round,
        cut: ready.cut,
        ends: ready.ends.map(|end| end.map(|value| (Hash64::from_bytes(value.transcript_root), Hash64::from_bytes(value.end_anchor)))),
        holder_masks: masks,
    };
    Ok(digest(b"MISAKA/TB1/testnet12/common-role/qualification/v1", &borsh::to_vec(&cut).map_err(|_| "ROLE Ready encoding")?))
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct CommonRoleAssignment {
    pub block: Hash64,
    pub parent: Hash64,
    pub round: Hash64,
    pub freeze: Hash64,
    pub seats: [CommonRoleSeat; 4],
}

impl CommonRoleAssignment {
    pub fn marker(&self) -> Hash64 {
        digest(b"MISAKA/TB1/common-role/assignment/v1", &borsh::to_vec(&(self.freeze, self.seats)).expect("four seats"))
    }
}

fn valid_terms(params: &Params, source: &RoleSource, terms: &CommonRoleTerms, daa: u64) -> bool {
    let schedule = source.schedule();
    params.palw_tb1_common_roles_active_at(daa)
        && schedule.freeze_policy == terms.policy_root() && daa < schedule.release_from_daa
        && terms.service_from_daa >= schedule.deadline_exclusive_daa
        && terms.service_from_daa < terms.service_until_exclusive
        && terms.service_until_exclusive <= terms.evidence_until_exclusive
        && terms.exposure_sompi > 0 && terms.max_candidates >= 4
        && terms.next_suite != Hash64::default() && terms.next_schedule != Hash64::default()
}

fn generation_fits(params: &Params, source: &RoleSource, terms: &CommonRoleTerms, rules: handover::generation::Rules) -> bool {
    terms.next_suite == source.plan().suite && rules.fits(terms)
        && params.palw_tb1_stage_capacity_policy().is_some_and(|p| {
            (!rules.candidate_intent || intent::fits_partition(params,p.partition.0))
                && (!rules.bounded_role_controls || funded::fits_profile(params))
                && p.reserves_generation_booking(terms.max_candidates, params.palw_common_role_release_v2.is_some(),
                    rules.restart.is_some(), rules.intent_bytes(terms.max_candidates))
        })
}

impl CommonRoleFreeze {
    pub fn id(&self) -> Hash64 {
        let root = digest(b"MISAKA/TB1/common-role/candidates/v1", &borsh::to_vec(&self.candidates).expect("candidate encoding"));
        digest(
            b"MISAKA/TB1/common-role/freeze/v1",
            &borsh::to_vec(&(self.parent, self.round, self.ready_cut, self.qual_root, self.terms.policy_root(), root))
                .expect("fixed ROLE freeze"),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_parent(
        params: &Params,
        state: &PalwChainStateV2,
        source: &RoleSource,
        ready: &SuccessorReadyCut,
        terms: CommonRoleTerms,
        block: Hash64,
        blue: u64,
        daa: u64,
        unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
    ) -> Result<Self, &'static str> {
        if ready.round != source.round() || !source.schedule().accepts_role_freeze_at(blue, daa) {
            return Err("ROLE freeze differs from original clock or round");
        }
        Self::from_qualified_parent(params, state, source, ready, terms, block, daa, unspent)
    }

    // Only the legacy clock above and the pinned selected-edge reader may
    // enter here. The qualification digest always binds the actual VSS round.
    fn from_qualified_parent(
        params: &Params, state: &PalwChainStateV2, source: &RoleSource, ready: &SuccessorReadyCut,
        terms: CommonRoleTerms, block: Hash64, daa: u64,
        unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
    ) -> Result<Self, &'static str> {
        let point = state.last_point().ok_or("missing ROLE parent")?;
        if !valid_terms(params,source,&terms,daa) {
            return Err("ROLE freeze differs from authorized schedule or duty terms");
        }
        let rules = handover::generation::Rules::selected(params, state, source, &terms, daa)
            .map_err(|_| "invalid generation origin")?;
        if rules.is_some_and(|r| !generation_fits(params,source,&terms,r)) {
            return Err("generation rule outside signed service, activation or storage bounds");
        }
        terms.check_candidate_storage(params)?;
        terms.check_release_storage_at(params, daa)?;
        let qual_root = qualification_root(ready)?;
        let candidates = if rules.is_some_and(|r| r.candidate_intent) {
            let rows = state.tb1_role_intents(source.round()).map_err(|_| "invalid ROLE consent roster")?
                .ok_or("no ROLE candidates opted in")?;
            eligible_candidates(params,state,terms.exposure_sompi,terms.max_candidates,unspent,|seat| {
                rows.binary_search_by_key(&seat.operator,|e| e.operator()).is_ok_and(|i| rows[i].allows(seat))
            })?
        } else {
            funded_common_candidates(params, state, terms.exposure_sompi, terms.max_candidates, unspent)?
        };
        if candidates.len() < 4 { return Err("fewer than four distinct eligible common participants"); }
        Ok(Self {
            block,
            parent: point.block,
            round: source.round(),
            ready_cut: ready.cut,
            qual_root,
            qualified_dealer_mask: ready.qualified_dealers().fold(0, |mask, dealer| mask | (1 << dealer)),
            terms,
            candidates,
        })
    }

    /// The release determines a single permutation. Legacy contracts consume
    /// only its first four entries and keep their original assignment encoding.
    pub fn ranking(
        &self,
        verified_round: Hash64,
        verified_freeze: Hash64,
        seed: &Tb1BeaconSeed,
    ) -> Result<Vec<CommonRoleSeat>, &'static str> {
        if verified_round != self.round || verified_freeze != self.id() {
            return Err("ROLE certificate differs from frozen roster");
        }
        let mut ranked = self.candidates.clone();
        rank(&mut ranked, self.round, verified_freeze, seed.as_bytes());
        Ok(ranked)
    }

    pub fn assignment(
        &self,
        verified_round: Hash64,
        verified_freeze: Hash64,
        seed: &Tb1BeaconSeed,
        block: Hash64,
        parent: Hash64,
    ) -> Result<CommonRoleAssignment, &'static str> {
        let ranked = self.ranking(verified_round, verified_freeze, seed)?;
        Ok(CommonRoleAssignment {
            block,
            parent,
            round: self.round,
            freeze: verified_freeze,
            seats: ranked.get(..4).ok_or("incomplete ROLE roster")?.try_into().map_err(|_| "incomplete ROLE roster")?,
        })
    }
}

/// A network's genesis registration can authenticate a separate operator key
/// for this exact owner and collateral outpoint. Historical profiles keep the
/// single-key identity rule.
fn authenticated_bond_identity(
    id: &PalwBondKeyV2, owner: &[u8], operator: Hash64, genesis: &[PalwConsensusObjectV2],
) -> bool {
    owner.len() == MLDSA87_PUBKEY_LEN && (operator == palw_operator_id_v2(owner) || genesis.iter().any(|row| {
        matches!(row, PalwConsensusObjectV2::BondRegistered { bond, pubkey, operator_pubkey, .. }
            if bond == id && pubkey.as_slice() == owner && operator_pubkey.len() == MLDSA87_PUBKEY_LEN
                && palw_operator_id_v2(operator_pubkey) == operator)
    }))
}

/// Derive the full common recipient set from one selected ledger point. Also used
/// by the one-time cohort bootstrap before an independent ROLE seed exists.
pub fn funded_common_candidates(
    params: &Params,
    state: &PalwChainStateV2,
    exposure_sompi: u64,
    max_candidates: u32,
    unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> Result<Vec<CommonRoleSeat>, &'static str> {
    eligible_candidates(params, state, exposure_sompi, max_candidates, unspent, |_| true)
}

fn eligible_collateral(params: &Params, state: &PalwChainStateV2, id: &PalwBondKeyV2,
    bond: &crate::palw_state_v2::PalwBondStateV2, daa: u64, exposure: u64) -> bool {
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return false };
    let genesis = if params.palw_tb1_stage_capacity_policy().is_some_and(|p| p.authenticated_handover) {
        bundle.genesis_objects.as_slice()
    } else { &[] };
    let reserved = state.bmr1_source(*id).map_or(0, |source| source.reserved);
    bond.registered_daa <= daa
        && palw_bond_may_take_work_v2(bond, bundle.state.min_collateral_sompi())
        && state.bond_freeze_of_v1(id).is_none()
        && authenticated_bond_identity(id, &bond.pubkey, bond.operator_id, genesis)
        && bond.collateral.saturating_sub(reserved) >= exposure
        && palw_rcore_gate_room_v1(state, &bundle.state, id, daa, params.palw_settled_anchor_depth, PalwRcoreGateV1::Work)
            >= u128::from(exposure)
}

fn eligible_candidates(
    params: &Params, state: &PalwChainStateV2, exposure_sompi: u64, max_candidates: u32,
    mut unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>, accepts: impl Fn(CommonRoleSeat) -> bool,
) -> Result<Vec<CommonRoleSeat>, &'static str> {
    let point = state.last_point().ok_or("missing common candidate state")?;
    if exposure_sompi == 0 || max_candidates < 4 {
        return Err("invalid common candidate duty limits");
    }
    if !matches!(&params.palw_consensus_mode, PalwConsensusMode::ConsensusV2(_)) {
        return Err("missing native common bond policy");
    }
    let mut seats = BTreeMap::new();
    for (id, bond) in state.bonds_iter() {
        // Filter before coalescing so an unsigned smaller bond cannot displace the signed one.
        if !accepts(CommonRoleSeat { operator: bond.operator_id, bond: *id })
            || !eligible_collateral(params, state, id, bond, point.daa_score, exposure_sompi)
            || unspent(&id.0).is_none_or(|balance| balance < bond.collateral)
        {
            continue;
        }
        // bonds_iter is in outpoint order. One eligible identity keeps its lowest eligible outpoint.
        seats.entry(bond.operator_id).or_insert(CommonRoleSeat { operator: bond.operator_id, bond: *id });
        if seats.len() > max_candidates as usize {
            return Err("complete ROLE candidate set exceeds adopted capacity");
        }
    }
    Ok(seats.into_values().collect())
}

fn rank<T>(rows: &mut [T], round: Hash64, freeze: Hash64, seed: &[u8; 32]) {
    let mut state = Shake256::default();
    for part in [b"MISAKA/TB1/testnet12/ROLE/rank/v1".as_slice(), round.as_byte_slice(), freeze.as_byte_slice(), seed] {
        Update::update(&mut state, part);
    }
    let mut stream = state.finalize_xof();
    for i in 0..rows.len().saturating_sub(1) {
        let m = (rows.len() - i) as u128;
        let bound = (1u128 << 64) / m * m;
        loop {
            let mut bytes = [0; 8];
            stream.read(&mut bytes);
            let x = u128::from(u64::from_le_bytes(bytes));
            if x < bound {
                rows.swap(i, i + (x % m) as usize);
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_opened_seed_can_select_only_its_frozen_common_duties() {
        let id = Hash64::from_u64_word;
        let terms = CommonRoleTerms {
            next_suite: id(10),
            next_schedule: id(11),
            service_from_daa: 50,
            service_until_exclusive: 70,
            evidence_until_exclusive: 80,
            exposure_sompi: 100,
            max_candidates: 12,
        };
        let frozen = CommonRoleFreeze {
            block: id(20),
            parent: id(19),
            round: id(30),
            ready_cut: id(15),
            qual_root: id(40),
            qualified_dealer_mask: 0b111,
            terms,
            candidates: (1..=8)
                .map(|i| CommonRoleSeat { operator: id(i), bond: PalwBondKeyV2(TransactionOutpoint::new(id(i + 100), 0)) })
                .collect(),
        };
        let seed = Tb1BeaconSeed::from_retained([6; 32]);
        let accepted = frozen.assignment(frozen.round, frozen.id(), &seed, id(22), id(21)).unwrap();
        let ranked = frozen.ranking(frozen.round, frozen.id(), &seed).unwrap();
        assert_eq!(ranked.len(), frozen.candidates.len());
        assert_eq!(accepted.seats.as_slice(), &ranked[..4]);
        assert_eq!(borsh::to_vec(&frozen).unwrap().len(), 489 + 132 * frozen.candidates.len());
        assert_eq!(borsh::to_vec(&accepted).unwrap().len(), 784);
        assert_eq!(accepted.seats.map(|s| s.operator).into_iter().collect::<BTreeSet<_>>().len(), 4);
        assert!(accepted.seats.iter().all(|s| frozen.candidates.contains(s)));
        assert!(frozen.assignment(id(99), frozen.id(), &seed, id(22), id(21)).is_err());

        let mut changed = frozen.clone();
        changed.terms.exposure_sompi += 1;
        assert!(changed.assignment(frozen.round, frozen.id(), &seed, id(22), id(21)).is_err());
        let mut changed = frozen.clone();
        changed.candidates[0].bond.0.index = 1;
        assert!(changed.assignment(frozen.round, frozen.id(), &seed, id(22), id(21)).is_err());
    }

    #[test]
    fn independent_role_rank_vectors() {
        let round = Hash64::from_bytes([1; 64]);
        let freeze = Hash64::from_bytes([2; 64]);
        let mut rows = [0, 1, 2, 3, 4, 5, 6, 7];
        rank(&mut rows, round, freeze, &std::array::from_fn(|i| i as u8));
        assert_eq!(rows, [3, 2, 1, 5, 7, 6, 4, 0]);
        let mut rows = [0, 1, 2, 3, 4, 5, 6, 7, 8];
        rank(&mut rows, round, freeze, &[3; 32]);
        assert_eq!(rows, [1, 4, 5, 3, 7, 6, 8, 0, 2]);
    }
}

/// Authenticated plan and signing keys for the source of an independent ROLE draw.
pub enum RoleSource {
    Legacy(RecoveryReceipt),
    Common(super::vss_public::successor_ready::CommonVssEpoch),
}

impl RoleSource {
    pub fn selected(state: &PalwChainStateV2) -> std::io::Result<Option<Self>> {
        if state.tb1_current_common_handover()?.is_some() {
            return super::vss_public::successor_ready::CommonVssEpoch::from_state(state).map(|epoch| epoch.map(Self::Common));
        }
        let legacy = state.tb1_initial_recovery()?;
        if state.tb1_common_initial_recovery()?.is_some() || state.tb1_common_direct_start()?.is_some() {
            if legacy.is_some() {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "ambiguous TB1 recovery generation"));
            }
            return super::vss_public::successor_ready::CommonVssEpoch::from_state(state).map(|epoch| epoch.map(Self::Common));
        }
        Ok(legacy.map(Self::Legacy))
    }

    /// Resolve the plan that originally owned this close, even after a later ROLE handover.
    pub fn for_schedule(state: &PalwChainStateV2, id: Hash64) -> std::io::Result<Option<Self>> {
        use super::vss_public::successor_ready::{CommonVssEpoch, common_round_ref};
        if let Some(receipt) = state.tb1_initial_recovery()?.filter(|r| r.statement.successor == id) {
            return Ok(Some(Self::Legacy(receipt)));
        }
        let role = common_round_ref(id, RecoveryPurpose::Role);
        Ok(CommonVssEpoch::for_role_round(state, role)?.filter(|e| e.assignment == id).map(Self::Common))
    }

    pub fn epoch_number(&self) -> u64 {
        match self {
            Self::Legacy(r) => r.statement.generation,
            Self::Common(e) => e.epoch_number,
        }
    }

    pub fn plan_id(&self) -> Hash64 {
        match self {
            Self::Legacy(r) => r.statement.successor,
            Self::Common(e) => e.assignment,
        }
    }

    pub fn plan(&self) -> &super::rebootstrap::RecoveryPlan {
        match self {
            Self::Legacy(r) => &r.plan,
            Self::Common(e) => &e.plan,
        }
    }

    pub fn round_for(&self, purpose: RecoveryPurpose) -> Hash64 {
        match self {
            Self::Legacy(r) => r.round_ref(purpose),
            Self::Common(e) => e.round_ref(purpose),
        }
    }

    pub fn joint_ready(&self, state: &PalwChainStateV2) -> std::io::Result<Option<super::vss_public::successor_ready::JointReadyReceipt>> {
        let joint = match self {
            Self::Legacy(_) => state.tb1_successor_joint_ready()?,
            Self::Common(e) => state.tb1_common_joint_ready(e.assignment)?,
        };
        if joint.as_ref().is_some_and(|r| !self.matches_ready(r)) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "joint Ready differs from the selected TB1 cohort"));
        }
        Ok(joint)
    }

    pub fn matches_ready(&self, joint: &super::vss_public::successor_ready::JointReadyReceipt) -> bool {
        match self {
            Self::Legacy(r) => joint.matches_recovery(r),
            Self::Common(e) => joint.matches_common(e),
        }
    }

    pub fn schedule(&self) -> &super::rebootstrap::RecoveryRound {
        &self.plan().rounds[RecoveryPurpose::Role.ordinal() as usize]
    }

    pub fn round(&self) -> Hash64 {
        self.round_for(RecoveryPurpose::Role)
    }

    pub(super) fn release_key(&self, slot: usize) -> Option<&[u8]> {
        match self {
            Self::Legacy(r) => r.holders.get(slot).map(|h| h.key.as_slice()),
            Self::Common(e) => e.keys.get(slot).map(|key| key.as_slice()),
        }
    }

    pub(super) fn common_suite(&self) -> bool { matches!(self, Self::Common(_)) }

    pub fn read_ready(&self, native: &dyn crate::api::ConsensusApi, tip: Hash64, cut: Hash64, span: u64) -> std::io::Result<SuccessorReadyCut> {
        self.read_purpose_ready(native, tip, cut, RecoveryPurpose::Role, span)
    }

    pub(super) fn read_purpose_ready(&self, native: &dyn crate::api::ConsensusApi, tip: Hash64, cut: Hash64,
        purpose: RecoveryPurpose, span: u64) -> std::io::Result<SuccessorReadyCut> {
        use super::vss_public::successor_ready::{read_ready_cut, resolve_common_ready_cut};
        match self {
            Self::Legacy(r) => read_ready_cut(native, tip, cut, purpose, span, r),
            Self::Common(e) => resolve_common_ready_cut(native, tip, cut, purpose, span, e),
        }
    }
}

#[cfg(test)]
mod genesis_candidate_identity_tests {
    use super::*;

    #[test]
    fn distinct_owner_and_operator_require_the_same_genesis_registration() {
        let params = crate::config::params::palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("missing testnet genesis") };
        let mut count = 0;
        for object in &bundle.genesis_objects {
            let PalwConsensusObjectV2::BondRegistered { bond, pubkey, operator_pubkey, .. } = object else { continue };
            let operator = palw_operator_id_v2(operator_pubkey);
            assert!(authenticated_bond_identity(bond, pubkey, operator, &bundle.genesis_objects));
            assert!(!authenticated_bond_identity(bond, pubkey, operator, &[]));
            let wrong_bond = PalwBondKeyV2(TransactionOutpoint::new(bond.0.transaction_id, u32::MAX));
            assert!(!authenticated_bond_identity(&wrong_bond, pubkey, operator, &bundle.genesis_objects));
            assert!(!authenticated_bond_identity(bond, pubkey, Hash64::default(), &bundle.genesis_objects));
            count += 1;
        }
        assert_eq!(count, 8);
    }
}
