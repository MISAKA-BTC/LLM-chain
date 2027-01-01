//! Native source of the dedicated control assignment. The caller supplies
//! the selected view and the complete template, never a roster, clock,
//! start slot, deadline, reservation, or a list of unavailable signers.
use super::{
    Authority, Config, Header, Params, Rules, Scope, SelectedParent, Transaction, TransactionOutpoint, UtxoEntry, invalid, payload,
    projected_control, selected_parent,
};
use crate::{
    Hash64,
    api::ConsensusApi,
    mldsa87_primitives::MLDSA87_PUBKEY_LEN,
    palw_fast_final600::{ConsensusTimeMs, cycle::CycleLeaseV1},
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2, PalwConsensusObjectV2, palw_operator_id_v2},
    palw_tb1::{common_role::funded_common_candidates, stage_capacity::Allocation},
};
use std::io;

mod contracts;
#[cfg(test)]
mod tests;

pub struct Duty {
    pub parent: SelectedParent,
    pub stage: payload::Stage,
    pub original: payload::Original,
    pub authority: Authority,
    pub reservation: Hash64,
    pub deadline_ms: u64,
    pub deadline_daa: u64,
}

impl Duty {
    pub fn scope(&self) -> Scope<'_> {
        Scope {
            parent: &self.parent,
            authority: &self.authority,
            stage: self.stage,
            reservation: self.reservation,
            deadline_ms: self.deadline_ms,
            deadline_daa: self.deadline_daa,
        }
    }
}

fn require(ok: bool) -> io::Result<()> {
    ok.then_some(()).ok_or_else(invalid)
}

fn after(inclusive: u64) -> io::Result<u64> {
    inclusive.checked_add(1).ok_or_else(invalid)
}

fn calendar_end(rules: &Rules) -> io::Result<u64> {
    rules.origin_ms.checked_add(rules.interval_ms.checked_mul(rules.slot_limit).ok_or_else(invalid)?).ok_or_else(invalid)
}

/// Keep the same rotation origin when a later packet is selected or a
/// proposer misses its turn. Only the first *unused* slot after activation
/// can belong to the new authority. Last-slot exclusion is global.
fn range(rules: &Rules, activation: Option<u64>, until_ms: u64) -> io::Result<(u64, u64)> {
    rules.validate()?;
    let first = match activation {
        Some(at) if at >= rules.origin_ms => after(rules.slot(at)?)?,
        _ => 0,
    };
    let until = until_ms.min(calendar_end(rules)?).checked_sub(rules.origin_ms).ok_or_else(invalid)?;
    let end = until.div_ceil(rules.interval_ms);
    require(first < end)?;
    Ok((first, end))
}

type Seats = [(Hash64, PalwBondKeyV2); 4];

/// The selected receipt names the activating block. Reading an unverified
/// local timestamp instead would let a worker reset the backup order.
fn activation(history: &dyn ConsensusApi, block: Hash64, parent: &SelectedParent) -> io::Result<u64> {
    let header = history.get_header(block).map_err(|_| io::Error::from(io::ErrorKind::WouldBlock))?;
    require(
        header.hash == block
            && crate::hashing::header::hash(&header) == block
            && header.daa_score <= parent.daa
            && header.timestamp > 0,
    )?;
    Ok(header.timestamp)
}

/// Resolve the operator identity authenticated by the same owner and bond
/// as common_role::funded_common_candidates. A VSS, payer or channel key is
/// never a substitute for the designated operator. The first four seats
/// require the explicit Genesis registration even for single-key bonds.
fn operator_key(
    params: &Params,
    state: &PalwChainStateV2,
    seat: (Hash64, PalwBondKeyV2),
    initial: bool,
) -> io::Result<[u8; MLDSA87_PUBKEY_LEN]> {
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return Err(invalid()) };
    let (operator, key) = seat;
    let owner = state.bond(&key).ok_or_else(invalid)?;
    require(owner.operator_id == operator && owner.pubkey.len() == MLDSA87_PUBKEY_LEN)?;
    let mut rows = bundle.genesis_objects.iter().filter_map(|item| match item {
        PalwConsensusObjectV2::BondRegistered { bond, pubkey, operator_pubkey, .. } if *bond == key => {
            Some((pubkey.as_slice(), operator_pubkey.as_slice()))
        }
        _ => None,
    });
    let bytes = match rows.next() {
        Some((registered, bytes)) => {
            require(registered == owner.pubkey.as_slice() && rows.next().is_none())?;
            bytes
        }
        None if !initial => owner.pubkey.as_slice(),
        _ => return Err(invalid()),
    };
    require(palw_operator_id_v2(bytes) == operator)?;
    bytes.try_into().map_err(|_| invalid())
}

struct Grant {
    id: Hash64,
    term: Hash64,
    seats: Seats,
    anchor: Option<Hash64>,
    reservation: Hash64,
    until_ms: u64,
    deadline_ms: u64,
    deadline_daa: u64,
}

fn check_seats(kind: payload::Kind, mask: u8, rules: &Rules, first: u64, slot: u64) -> io::Result<()> {
    if matches!(kind, payload::Kind::InitialLease | payload::Kind::NextLease | payload::Kind::Handover) && mask != 0x0f {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "TB1 service seat vacant before activation, selected replacement required",
        ));
    }
    if mask.count_ones() < u32::from(rules.quorum) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "TB1 control quorum unavailable"));
    }
    let seat = rules.seat(first, slot)?;
    if mask & (1u8 << seat) == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "vacant TB1 control slot, retry only at a later assigned slot"));
    }
    Ok(())
}

/// Recompute for both an unsigned proposal and a sealed candidate. The
/// native UTXO reader must expose the same parent throughout. Fees may not
/// consume any input counted as backing for this very control.
pub fn derive(
    params: &Params,
    state: &PalwChainStateV2,
    history: &dyn ConsensusApi,
    header: &Header,
    transactions: &[Transaction],
    mut lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> io::Result<Duty> {
    use payload::Stage;
    let (stage, original) = projected_control(params, state, header, transactions)?;
    let parent = selected_parent(params, state, history)?;
    let rules = params.palw_tb1_carriage.ok_or_else(invalid)?;
    let config = Config::selected(params)?;
    let end = calendar_end(&rules)?;
    let slot = rules.slot(header.timestamp)?;
    let daa = header.daa_score;
    require(
        daa >= parent.daa
            && daa >= config.open_daa
            && header.timestamp > parent.clock_ms
            && parent.last_slot.is_none_or(|last| slot > last),
    )?;
    let txs = &transactions[1..];
    let tx = txs.iter().find(|tx| tx.id() == original.transaction).ok_or_else(invalid)?;
    let mut unspent = |point: &TransactionOutpoint| {
        if txs.iter().any(|tx| tx.inputs.iter().any(|input| input.previous_outpoint == *point)) {
            return None;
        }
        lookup(point).map(|entry| entry.amount)
    };

    let grant = match stage {
        Stage::Genesis => {
            let seats = config.resolve(params)?;
            let assignment = config.selected_assignment(params, parent.network, &seats)?;
            let plan = config.reviewed_plan(params, &seats)?;
            let funded = funded_common_candidates(params, state, config.exposure_sompi, config.max_candidates, &mut unspent)
                .map_err(io::Error::other)?;
            require(seats.iter().all(|s| funded.contains(s)))?;
            let allocation =
                Allocation::check(params, state, assignment, &plan, header.blue_score, daa, config.evidence_until_exclusive)?
                    .ok_or_else(invalid)?;
            Grant {
                id: config.id(),
                term: assignment,
                seats: seats.map(|s| (s.operator, s.bond)),
                anchor: None,
                reservation: allocation.reservation.id(),
                until_ms: end,
                deadline_ms: end,
                deadline_daa: config.start_until_exclusive,
            }
        }
        Stage::FirstLease { assignment } => {
            let start = state.tb1_common_direct_start()?.ok_or_else(invalid)?;
            let grant = contracts::lease(params, state, tx, assignment, start.block, end)?;
            require(
                start.assignment == assignment
                    && start.authority == grant.id
                    && start.reservations == grant.reservation
                    && start.seats.map(|s| (s.operator, s.bond)) == grant.seats,
            )?;
            grant
        }
        Stage::Cycle { lease, sequence } => contracts::cycle(state, lease, sequence, &original, tx, txs, end)?,
        Stage::Handover { assignment } => contracts::handover(params, state, header, tx, original.kind, assignment, end)?,
        // Legacy recovery and a nominated reserve confer no independent
        // carriage grant. No accepted independent record exists in W11.
        Stage::Recovery { .. } => {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "no selected independent TB1 recovery carriage mandate"));
        }
    };
    let until = grant.until_ms.min(end);
    let deadline_ms = grant.deadline_ms.min(until);
    require(grant.reservation != Hash64::default())?;
    if daa >= grant.deadline_daa || header.timestamp >= deadline_ms {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "TB1 carriage original or service expired"));
    }
    if rules.per_edge() {
        state.tb1_selected_position(params.genesis.hash, rules.id())?;
        if let Some(anchor) = grant.anchor {
            // A carrier cannot grant authority to its own accepting child.
            // The selected parent must already contain that acceptance.
            if anchor == parent.block { return Err(io::ErrorKind::WouldBlock.into()); }
            require(history.palw_gc2_checked_ancestor_v1(anchor, parent.block)?)?;
        }
    }
    let at = grant.anchor.map(|a| activation(history, a, &parent)).transpose()?;
    let (first_slot, end_slot) = range(&rules, at, until)?;
    let mut authority = Authority {
        kind: stage.carriage_stage(),
        id: grant.id,
        term: grant.term,
        first_slot,
        end_slot,
        active_mask: 0,
        keys: [[0; MLDSA87_PUBKEY_LEN]; 4],
    };
    for (i, seat) in grant.seats.iter().copied().enumerate() {
        authority.keys[i] = operator_key(params, state, seat, matches!(stage, Stage::Genesis | Stage::FirstLease { .. }))?;
        let active = match stage {
            Stage::Genesis => true, // all four locked registrations checked above
            Stage::Cycle { lease, .. } => {
                state.fast_cycle_service_backed(lease, i, ConsensusTimeMs(header.timestamp), &mut unspent)?
            }
            _ => state.tb1_mining_duty_backed(grant.term, i, daa, &mut unspent).map_err(io::Error::other)?,
        };
        if active {
            authority.active_mask |= 1 << i;
        }
    }
    // An inactive carrier leaves a hole. Three time votes cannot replace a
    // missing service seat for admission of a new four-party duty.
    check_seats(original.kind, authority.active_mask, &rules, first_slot, slot)?;
    if let Stage::Handover { assignment } = stage
        && original.kind == payload::Kind::Authorization
    {
        // The certificate itself still requires a fully backed successor.
        // The active mask above represents only the preceding carriers.
        for seat in 0..4 {
            if !state.tb1_mining_duty_backed(assignment, seat, daa, &mut unspent).map_err(io::Error::other)? {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "successor missing selected service funding, carriage cannot substitute a reserve",
                ));
            }
        }
    }
    authority.assigned(&rules, slot)?;
    Ok(Duty { parent, stage, original, authority, reservation: grant.reservation, deadline_ms, deadline_daa: grant.deadline_daa })
}
