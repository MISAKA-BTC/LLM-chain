//! Candidate snapshots for the common-duty successor of the first testnet-12 ROLE round.
pub mod handover;

use super::{
    mad2_authority::roster_marker,
    mad2_quorum::Witness,
    panel_policy::Tb1PanelPolicy,
    panel_reply_carrier::actor_id,
    rebootstrap::{RecoveryPurpose, RecoveryReceipt},
    releases::Tb1BeaconSeed,
    vss_public::successor_ready::{RetainedReadyCut, SuccessorReadyCut},
};
use crate::{
    Hash64,
    config::params::Params,
    mldsa87_primitives::MLDSA87_PUBKEY_LEN,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_bond_budget_v1::palw_assignment_amounts_v1,
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{
        PalwBondKeyV2, PalwChainStateV2, PalwRcoreGateV1, palw_bond_may_take_work_v2, palw_operator_id_v2, palw_rcore_gate_room_v1,
    },
    tx::TransactionOutpoint,
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use sha3::{
    Digest, Sha3_512, Shake256,
    digest::{ExtendableOutput, Update, XofReader},
};
use std::collections::{BTreeMap, BTreeSet};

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
        validator_witness: &[u8],
        block: Hash64,
        blue: u64,
        daa: u64,
        unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
    ) -> Result<Self, &'static str> {
        let point = state.last_point().ok_or("missing ROLE parent")?;
        let schedule = source.schedule();
        if !params.palw_tb1_common_roles_active_at(daa)
            || ready.round != source.round()
            || schedule.freeze_policy != terms.policy_root()
            || schedule.vss_and_freeze_blue[5] != blue
            || daa >= schedule.release_from_daa
            || terms.service_from_daa < schedule.deadline_exclusive_daa
            || terms.service_from_daa >= terms.service_until_exclusive
            || terms.service_until_exclusive > terms.evidence_until_exclusive
            || terms.exposure_sompi == 0
            || terms.max_candidates < 4
            || terms.next_suite == Hash64::default()
            || terms.next_schedule == Hash64::default()
        {
            return Err("ROLE freeze differs from authorized schedule or duty terms");
        }

        let qual_root = qualification_root(ready)?;
        let candidates = funded_common_candidates(params, state, terms.exposure_sompi, terms.max_candidates, validator_witness, unspent)?;
        if candidates.len() < 4 { return Err("fewer than four distinct eligible common participants"); }
        Ok(Self {
            block,
            parent: point.block,
            round: ready.round,
            ready_cut: ready.cut,
            qual_root,
            qualified_dealer_mask: ready.qualified_dealers().fold(0, |mask, dealer| mask | (1 << dealer)),
            terms,
            candidates,
        })
    }

    pub fn assignment(
        &self,
        verified_round: Hash64,
        verified_freeze: Hash64,
        seed: &Tb1BeaconSeed,
        block: Hash64,
        parent: Hash64,
    ) -> Result<CommonRoleAssignment, &'static str> {
        if verified_round != self.round || verified_freeze != self.id() {
            return Err("ROLE certificate differs from frozen roster");
        }
        let mut ranked = self.candidates.clone();
        rank(&mut ranked, self.round, verified_freeze, seed.as_bytes());
        Ok(CommonRoleAssignment {
            block,
            parent,
            round: self.round,
            freeze: verified_freeze,
            seats: ranked.get(..4).ok_or("incomplete ROLE roster")?.try_into().map_err(|_| "incomplete ROLE roster")?,
        })
    }
}

/// Derive the full common recipient set from one selected ledger point. Also used
/// by the one-time cohort bootstrap before an independent ROLE seed exists.
pub fn funded_common_candidates(
    params: &Params,
    state: &PalwChainStateV2,
    exposure_sompi: u64,
    max_candidates: u32,
    validator_witness: &[u8],
    mut unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> Result<Vec<CommonRoleSeat>, &'static str> {
    let point = state.last_point().ok_or("missing common candidate state")?;
    if exposure_sompi == 0 || max_candidates < 4 {
        return Err("invalid common candidate duty limits");
    }
    let panel = Tb1PanelPolicy::try_from_slice(include_bytes!("testnet12-panel-policy.borsh")).map_err(|_| "invalid G14 policy")?;
    if params.palw_tb1_panel_policy_at(point.daa_score) != Some(panel.id()) {
        return Err("unknown selected G14 candidate policy");
    }
    let mut validators = BTreeSet::new();
    if let Some(authority) = state.mad2_admission_authority() {
        let witness = Witness::decode(validator_witness).ok_or("missing active validator roster opening")?;
        let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        let keys = witness.keys.chunks_exact(MLDSA87_PUBKEY_LEN);
        if !witness.quorum.is_empty() || authority.marker != roster_marker(network.as_bytes(), witness.epoch, witness.f, keys.clone())
        {
            return Err("validator roster differs from the selected authority");
        }
        validators.extend(keys.map(palw_operator_id_v2));
    } else if !validator_witness.is_empty() {
        return Err("unexpected validator roster");
    }
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err("missing native common bond policy");
    };
    let mut seats = BTreeMap::new();
    for (id, bond) in state.bonds_iter() {
        if bond.registered_daa > point.daa_score
            || !palw_bond_may_take_work_v2(bond, bundle.state.min_collateral_sompi())
            || state.bond_freeze_of_v1(id).is_some()
            || bond.operator_id != palw_operator_id_v2(&bond.pubkey)
        {
            continue;
        }
        let key: [u8; MLDSA87_PUBKEY_LEN] = bond.pubkey.as_slice().try_into().map_err(|_| "invalid active bond signing key")?;
        let actor = actor_id(&MLDSA87VerificationKey::new(key));
        let miner = state.bond_budget().and_then(|book| book.assignment_row(id)).is_some_and(|assignment| {
            palw_assignment_amounts_v1(assignment, bond.collateral, true).iter().any(|(model, amount)| {
                *amount > 0 && state.model_mining_authorized_at_cut(*model, point.daa_score, params.palw_current_protocol_cut())
            })
        });
        if !(miner || validators.contains(&bond.operator_id) || panel.candidates.iter().any(|&(a, w)| a == actor && w > 0)) {
            continue;
        }
        let reserved = state.bmr1_source(*id).map_or(0, |source| source.reserved);
        if bond.collateral.saturating_sub(reserved) < exposure_sompi
            || palw_rcore_gate_room_v1(
                state,
                &bundle.state,
                id,
                point.daa_score,
                params.palw_settled_anchor_depth,
                PalwRcoreGateV1::Work,
            ) < u128::from(exposure_sompi)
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
        if state.tb1_common_initial_recovery()?.is_some() {
            if legacy.is_some() {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "ambiguous TB1 recovery generation"));
            }
            return super::vss_public::successor_ready::CommonVssEpoch::from_state(state).map(|epoch| epoch.map(Self::Common));
        }
        Ok(legacy.map(Self::Legacy))
    }

    pub fn schedule(&self) -> &super::rebootstrap::RecoveryRound {
        match self {
            Self::Legacy(r) => &r.plan.rounds[2],
            Self::Common(e) => &e.plan.rounds[2],
        }
    }

    pub fn round(&self) -> Hash64 {
        match self {
            Self::Legacy(r) => r.round_ref(RecoveryPurpose::Role),
            Self::Common(e) => e.round_ref(RecoveryPurpose::Role),
        }
    }

    pub fn keys(&self) -> [[u8; 1952]; 4] {
        match self {
            Self::Legacy(r) => std::array::from_fn(|i| r.holders[i].key),
            Self::Common(e) => e.keys,
        }
    }

    pub fn read_ready(&self, native: &dyn crate::api::ConsensusApi, tip: Hash64, cut: Hash64, span: u64) -> std::io::Result<SuccessorReadyCut> {
        use super::vss_public::successor_ready::{read_ready_cut, resolve_common_ready_cut};
        match self {
            Self::Legacy(r) => read_ready_cut(native, tip, cut, RecoveryPurpose::Role, span, r),
            Self::Common(e) => resolve_common_ready_cut(native, tip, cut, RecoveryPurpose::Role, span, e),
        }
    }
}
