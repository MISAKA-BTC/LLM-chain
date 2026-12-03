//! Candidate funded lifecycle openings for the pre-authorized SCHEDULE profile.
use super::{
    CreditHold, ExecPurpose, Hash64, PalwChainStateV2, ReservationChange, ScheduleFreeze, SchedulePolicy, TABLE, credit_set_root,
    inventory_key, matches_carrier_policy,
};
use crate::{
    api::ConsensusApi,
    block::Block,
    palw_unified_carrier_and_eligibility_v1::{ExecCreditLifecycleStateV1, schedule::SchedulePlan},
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

pub const RESERVE: &[u8; 8] = b"EXCRSV01";
pub const RELEASE: &[u8; 8] = b"EXCREL01";
pub const CANCEL: &[u8; 8] = b"EXCCAN01";

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

/// Opening committed in the plan before VSS. It contains neither the containing
/// block hash nor a future seed, certificate, signature or ScheduleId.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ReserveOpening {
    pub freeze: ScheduleFreeze,
    pub credits: Vec<(Hash64, ExecPurpose)>,
}

impl ReserveOpening {
    pub fn new(mut freeze: ScheduleFreeze, credits: BTreeMap<Hash64, ExecPurpose>) -> Self {
        freeze.credit_set = credit_set_root(&credits);
        Self { freeze, credits: credits.into_iter().collect() }
    }

    pub fn commitment(&self) -> io::Result<Hash64> {
        Ok(Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/PALW/SCHEDULE/reserve-opening/v1")
                .chain_update(borsh::to_vec(self)?)
                .finalize()
                .into(),
        ))
    }

    pub fn payload(&self) -> io::Result<Vec<u8>> {
        let mut bytes = RESERVE.to_vec();
        self.serialize(&mut bytes)?;
        Ok(bytes)
    }

    pub fn decode(payload: &[u8], policy: &SchedulePolicy) -> io::Result<Self> {
        let mut rest = payload.strip_prefix(RESERVE).ok_or_else(|| invalid("invalid reservation tag"))?;
        let freeze = ScheduleFreeze::deserialize(&mut rest)?;
        let count = u32::deserialize(&mut rest)?;
        if count == 0 || count > policy.max_reservation_changes || u64::from(count) * 65 != rest.len() as u64 {
            return Err(invalid("invalid SCHEDULE reservation count"));
        }
        let mut credits = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let pair = <(Hash64, ExecPurpose)>::deserialize(&mut rest)?;
            if credits.last().is_some_and(|&(prior, _)| prior >= pair.0) {
                return Err(invalid("unordered SCHEDULE work set"));
            }
            credits.push(pair);
        }
        if !matches_carrier_policy(&freeze, policy)
            || freeze.reservation == Hash64::default()
            || credit_set_root(&credits.iter().copied().collect()) != freeze.credit_set
        {
            return Err(invalid("reservation differs from the configured or committed work set"));
        }
        Ok(Self { freeze, credits })
    }

    pub fn validate(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        blue: u64,
        state: &PalwChainStateV2,
        policy: &SchedulePolicy,
    ) -> io::Result<Hash64> {
        let f = &self.freeze;
        let plan = SchedulePlan::read(native, policy, parent, f.generation, f.round)?
            .ok_or_else(|| invalid("reservation lacks approved SCHEDULE round"))?;
        let timing = plan.timing();
        if state.last_point().is_none_or(|p| p.block != parent)
            || plan.round().network != f.network
            || plan.round().roster != f.roster
            || self.commitment()? != plan.reservation_intent()
            || blue < timing.ready_through
            || timing.release_from.saturating_sub(blue) < 6
        {
            return Err(invalid("reservation differs from the approved plan or short-publication window"));
        }
        plan.check_anchor(native, state)?;
        plan.roster_keys(state)?;
        Ok(plan.assignment())
    }
}

/// The approved 64-slot mask withholds Court/control slots. Earlier freezes on
/// this branch keep their calendar even when one assigned permit is cancelled.
pub fn eligible_slots(
    native: &dyn ConsensusApi,
    parent: Hash64,
    state: &PalwChainStateV2,
    freeze: &ScheduleFreeze,
    policy: &SchedulePolicy,
) -> io::Result<Vec<u64>> {
    if !matches_carrier_policy(freeze, policy)
        || policy.exec_slot_mask == 0
        || policy.exec_slot_mask == u64::MAX
        || state.last_point().is_none_or(|point| point.block != parent)
        || freeze.end_slot_exclusive - freeze.first_slot > policy.schedule_partition.0[5] / 8
    {
        return Err(invalid("invalid protected SCHEDULE slot range"));
    }
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("missing selected SCHEDULE state"))?;
    let mut occupied = BTreeSet::new();
    for plan in SchedulePlan::read_all(native, policy, parent)? {
        let round = plan.round();
        if let Some(raw) = route.aux.get(&(TABLE, inventory_key(round.generation, round.round))) {
            let prior: super::FrozenInventory = borsh::from_slice(raw)?;
            occupied.extend(prior.eligible_slots.into_iter().filter(|s| (freeze.first_slot..freeze.end_slot_exclusive).contains(s)));
        }
    }
    Ok((freeze.first_slot..freeze.end_slot_exclusive)
        .filter(|s| policy.exec_slot_mask & (1u64 << (s % 64)) != 0 && !occupied.contains(s))
        .collect())
}

pub fn terminal_payload(
    cancel: bool,
    network: Hash64,
    generation: u64,
    work: Hash64,
    reservation: Option<Hash64>,
) -> io::Result<Vec<u8>> {
    let mut bytes = if cancel { CANCEL } else { RELEASE }.to_vec();
    (network, generation, work, reservation).serialize(&mut bytes)?;
    Ok(bytes)
}

/// Only actual lifecycle transactions in this native carrier can open the
/// plan. Removal follows objective, branch-local terminal facts.
pub fn changes(
    native: &dyn ConsensusApi,
    parent: Hash64,
    block: &Block,
    state: &PalwChainStateV2,
    policy: &SchedulePolicy,
) -> io::Result<Vec<ReservationChange>> {
    let mut out = Vec::new();
    let mut works = BTreeSet::new();
    let mut rounds = BTreeSet::new();
    for tx in block.transactions.iter().filter(|tx| tx.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE) {
        let packet = &tx.payload;
        let reserve = packet.starts_with(RESERVE);
        let cancel = packet.starts_with(CANCEL);
        if !reserve && !cancel && !packet.starts_with(RELEASE) {
            continue;
        }
        if tx.inputs.is_empty() || state.last_point().is_none_or(|point| point.block != parent) {
            return Err(invalid("missing funded SCHEDULE control or parent state"));
        }
        if reserve {
            let opening = ReserveOpening::decode(packet, policy)?;
            if works.len().saturating_add(opening.credits.len()) > policy.max_reservation_changes as usize
                || !rounds.insert((opening.freeze.generation, opening.freeze.round))
            {
                return Err(invalid("duplicate or excessive SCHEDULE reservations"));
            }
            opening.validate(native, parent, block.header.blue_score, state, policy)?;
            let f = opening.freeze;
            let slots = eligible_slots(native, parent, state, &f, policy)?;
            if slots.len() < opening.credits.len() {
                return Err(invalid("too few eligible SCHEDULE slots"));
            }
            out.push(ReservationChange::EligibleSlots { generation: f.generation, round: f.round, reservation: f.reservation, slots });
            for (work, purpose) in opening.credits {
                if !works.insert(work) {
                    return Err(invalid("duplicate SCHEDULE credit change"));
                }
                out.push(ReservationChange::Freeze {
                    work,
                    hold: CreditHold { freeze: f.clone(), freeze_block: block.hash(), purpose },
                });
            }
        } else {
            let (network, generation, work, reservation): (Hash64, u64, Hash64, Option<Hash64>) = borsh::from_slice(&packet[8..])?;
            let route = state.kernel_route.as_ref().ok_or_else(|| invalid("missing EXEC ledger"))?;
            if generation != policy.generation
                || route.header.policy.network_domain != network.as_bytes()
                || works.len() >= policy.max_reservation_changes as usize
                || !works.insert(work)
            {
                return Err(invalid("invalid EXEC terminal control coordinates"));
            }
            let hold = state.exec_credit_hold(work);
            if reservation != hold.as_ref().map(|h| h.freeze.reservation) {
                return Err(invalid("EXEC terminal reservation changed"));
            }
            if cancel {
                if !matches!(
                    state.exec_credit_state(work, block.header.daa_score),
                    Some(ExecCreditLifecycleStateV1::Expired | ExecCreditLifecycleStateV1::Invalidated)
                ) || state.exec_credit_terminal(work)
                {
                    return Err(invalid("credit lacks a terminal cancellation cause"));
                }
                out.push(match hold {
                    Some(hold) => ReservationChange::Cancel { work, hold },
                    None => ReservationChange::CancelIssued { work },
                });
            } else {
                let hold = hold.ok_or_else(|| invalid("EXEC release has no reservation"))?;
                if state.exec_slot_cursor().is_none_or(|slot| slot < hold.freeze.end_slot_exclusive) {
                    return Err(invalid("reserved EXEC slots still pending"));
                }
                out.push(ReservationChange::Release { work, hold });
            }
        }
    }
    Ok(out)
}
