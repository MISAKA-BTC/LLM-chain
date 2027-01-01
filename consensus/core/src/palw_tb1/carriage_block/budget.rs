//! One candidate, priced from the same selected parent on both sides of
//! the signature boundary. This does not write a reservation, issue a
//! payment, or reopen any stock. The accepting native fold owns all three.
use super::{Hash64, Header, PalwChainStateV2, Params, Scope, Transaction, TransactionOutpoint, UtxoEntry, carriage, payload};
use crate::{
    api::ConsensusApi,
    palw_state_v2::fast_cycle,
    palw_tb1::{
        carriage_payload::{Kind, Stage},
        common_role::handover, direct, rebootstrap::RecoveryPurpose, split_windows::Service,
        stage_capacity::{Allocation, Policy, Resources, SelectedPositionBounds, SelectedRangeReader},
    },
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

pub mod edge;
pub mod initial;
mod meter;
mod profile;
pub use profile::profile_bounds;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Charge {
    /// Compute, transient, TB1 verifier units, I/O, transport, and the
    /// incremental proof bytes retained by the ordinary GC2 header owner.
    /// Payload rows are charged by their existing native writers.
    pub resources: Resources,
    pub storage_mass: u64,
    pub signatures: u64,
    pub fee_sompi: u64,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid TB1 control budget, parent or invoice")
}

fn insufficient(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, reason)
}

impl Charge {
    /// The live winning slot already owns the indivisible Original packet.
    /// Keep all signature, bandwidth, I/O and proof-stock checks on the
    /// transport lease. The complete invoice still enters shared_room.
    fn original_limits(&self, rate: crate::palw_tb1::winner_capacity::ServiceVector, lease: Resources) -> io::Result<Resources> {
        let [compute, transient, ..] = self.resources.0;
        if rate.verification_units == 0 || !rate.includes_transport(compute, transient) {
            return Err(insufficient("Original exceeds its own reserved winner service"));
        }
        let [_, _, work, io, transport, stock] = lease.0;
        Ok(Resources([rate.compute_mass, rate.transient_mass, work, io, transport, stock]))
    }

    fn packet(&self) -> io::Result<[u64; 6]> {
        let [compute, transient, work, _, bytes, _] = self.resources.0;
        // The shared edge ledger prices the canonical packet reader as
        // well as signatures. This is a different unit from stage work.
        Ok([1, bytes, compute, transient, self.storage_mass, bytes.checked_add(work).ok_or_else(invalid)?])
    }

    fn within(&self, available: Resources) -> io::Result<()> {
        let [compute, transient, ..] = available.0;
        if self.storage_mass > compute.max(transient) || available.subtract(self.resources).is_none() {
            return Err(insufficient("TB1 control exceeds its reserved mass, verification, I/O, transport or retained bytes"));
        }
        Ok(())
    }
}

/// Only the authenticated HCR can draw on a predecessor's existing
/// publication turn. Other candidates (including CHO) remain uncredited.
pub(crate) struct HandoverTurn {
    assignment: Hash64,
    rate: Resources,
}

impl HandoverTurn {
    fn selected(state: &PalwChainStateV2, policy: &Policy, scope: &Scope<'_>, daa: u64) -> io::Result<Self> {
        let assignment = scope.authority.term;
        let row = state.tb1_stage_reservation(assignment)?.ok_or_else(invalid)?;
        let role = RecoveryPurpose::Role;
        if !policy.authenticated_handover
            || row.assignment != assignment
            || row.policy != policy.id()
            || row.id() != scope.reservation
            || !state.tb1_open_stage_assignments()?.contains(&assignment)
            || !state.tb1_split_permits(assignment, role, Service::Handover, daa)?
        {
            return Err(invalid());
        }
        let rate = policy.phases[role.ordinal() as usize][Service::Handover.stage()];
        if rate.0[0] == 0 || rate.0[1] == 0 || rate.0[5] != 0 {
            return Err(invalid());
        }
        Ok(Self { assignment, rate })
    }

    pub(crate) fn assignment(&self) -> Hash64 {
        self.assignment
    }

    pub(crate) fn residual(&self, total: [u64; 6]) -> io::Result<[u64; 6]> {
        Ok(Resources(total).subtract(self.rate).ok_or_else(invalid)?.0)
    }
}

enum Owner {
    Outside(Option<Box<Allocation>>),
    Schedule,
    Handover(HandoverTurn),
}

fn shared_room(
    params: &Params,
    state: &PalwChainStateV2,
    header: &Header,
    charge: Charge,
    owner: Owner,
    outside: Resources,
    edge_position: Option<u64>,
    initial: bool,
) -> io::Result<()> {
    let blue = header.blue_score;
    let daa = header.daa_score;
    let bounds = SelectedPositionBounds { blue_min: blue, blue_max: blue, daa_min: daa, daa_max: daa };
    let mut reader = SelectedRangeReader::new(state)?;
    let prior = Resources(reader.upper_at(bounds)?);
    // Start and CHO open the private exchange and evidence reservations
    // on this very edge. Do not price the packet and new duty separately
    // against the same free bytes. Registration only quotes a future plan.
    let reserved = if let Owner::Outside(Some(opening)) = &owner {
        reader.include(&opening.reservation)?;
        Resources(reader.upper_at(bounds)?)
    } else {
        prior
    };
    let [compute, transient, verify, io, transport, stock] = reserved.subtract(prior).ok_or_else(invalid)?.0;
    if compute != 0 || transient != 0 {
        return Err(insufficient("new TB1 reservation also needs this marker"));
    }
    let io = io.checked_add(charge.resources.0[3]).ok_or_else(invalid)?;
    let transport = transport.checked_add(charge.resources.0[4]).ok_or_else(invalid)?;
    // Reuse the live Court phase calendar, future counterpart phase,
    // funded GC2 dealer positions, earlier TB1 duties and ordinary reserve.
    // No background transactions are legal in this candidate.
    let mut packet = charge.packet()?;
    packet[5] = packet[5].checked_add(verify).ok_or_else(invalid)?;
    let fits = match &owner {
        Owner::Handover(turn) => state.tb1_handover_packet_room(blue, daa, turn, packet, io, transport)?,
        _ => state.tb1_conditional_packet_room(blue, daa, packet, io, transport, [0; 2])?,
    };
    if !fits {
        return Err(insufficient("selected Court, dealer, ordinary or TB1 service owns this position"));
    }
    let mut left = outside.subtract(reserved).ok_or_else(invalid)?;
    match owner {
        Owner::Outside(_) => {
            if let Some(position) = edge_position {
                left = edge::check_charge(position, outside, Resources([0; 6]), reserved, charge)?;
            } else {
                charge.within(left)?;
                left = left.subtract(charge.resources).ok_or_else(invalid)?;
            }
        }
        Owner::Handover(turn) => {
            // Preserve the whole stage reservation in the reciprocal
            // check. The proof is additional to the phase's service rate.
            let mut rate = turn.rate;
            rate.0[5] = left.0[5];
            charge.within(rate)?;
            if let Some(position) = edge_position {
                edge::check_charge(position, rate, Resources([0; 6]), Resources([0; 6]), charge)?;
            }
        }
        Owner::Schedule => {}
    }
    // Court can borrow mass outside SCHEDULE. Signed cycles inside the
    // schedule have already been deducted from the reciprocal partition.
    let cap = params.palw_winner_service_capacity_at(daa).ok_or_else(invalid)?;
    // Initial room already subtracts the selected Court loan. The old
    // outside-only floor applies to all other uncovered duties.
    if let Some(shared) = params.palw_shared_winner_mass_at(daa).filter(|_| !initial) {
        let used = [outside.0[0] - left.0[0], outside.0[1] - left.0[1]];
        if !state.tb1_mass_fits_winners(daa, cap, shared, used).map_err(io::Error::other)? {
            return Err(insufficient("Court owns the requested TB1 mass"));
        }
    }
    let (legacy, held) = state.fast_court_legacy_service(daa).map_err(io::Error::other)?;
    let (_, court) = state.fast_court_reserved_service()?;
    if held || legacy.verification_units.checked_add(court.verification_units).is_none_or(|v| v > cap.verification_units) {
        return Err(insufficient("unavailable Court marker or exhausted verification service"));
    }
    // This already includes old TB1/dealer stock. Court pending and
    // assigned bytes are both contained in winner material totals.
    let (other, limit) = state.fast_job_shared_stock(daa)?;
    let (pending, assigned) = state.winner_work_material_totals(daa).map_err(io::Error::other)?;
    let booked = other.checked_add(pending).and_then(|v| v.checked_add(assigned))
        .and_then(|v| v.checked_add(u128::from(stock))).ok_or_else(invalid)?;
    if booked > u128::from(limit) {
        return Err(insufficient("shared TB1 and Court stock is exhausted"));
    }
    Ok(())
}

/// The caller has just derived scope and original from this exact body,
/// verified its GC2 template and recomputed the ordered UTXO invoices.
/// A charge is authenticated by the statement, never received as input.
#[allow(clippy::too_many_arguments)]
pub(super) fn check(
    params: &Params,
    state: &PalwChainStateV2,
    scope: &Scope<'_>,
    header: &Header,
    txs: &[Transaction],
    row: &payload::Original,
    fees: &[(Hash64, u64)],
    history: &dyn ConsensusApi,
    mut lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> io::Result<Charge> {
    let point = state.last_point().ok_or_else(invalid)?;
    let daa = header.daa_score;
    let rules = params.palw_tb1_carriage.ok_or_else(invalid)?;
    let slot = rules.slot(header.timestamp)?;
    scope.authority.assigned(&rules, slot)?;
    let policy = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?;
    let schedule = params.palw_winner_schedule_policy().ok_or_else(invalid)?;
    let position = if rules.per_edge() {
        Some(state.tb1_selected_position(params.genesis.hash, rules.id())?.checked_add(1).ok_or_else(invalid)?)
    } else { None };
    let initial = position.is_some() && matches!(scope.stage, Stage::Genesis);
    let outside = if initial {
        fast_cycle::initial_room(params, state, history, header.blue_score, daa)?
    } else {
        policy.partition.subtract(schedule.schedule_partition).ok_or_else(invalid)?
    };
    if point.block != scope.parent.block
        || header.gc2_extension.security_parent != point.block
        || point.blue_score >= header.blue_score
        || point.daa_score > daa
        || daa < schedule.activation_daa
        || scope.reservation == Hash64::default()
        || scope.authority.kind != scope.stage.carriage_stage()
        || !rules.permits(scope.authority.kind, row.carriage_purpose())
    {
        return Err(invalid());
    }
    let charge = meter::measure(params, row, txs, fees, &mut lookup)?;
    let signed_slice = |available: Resources| -> io::Result<()> {
        if let Some(pos) = position {
            edge::check_charge(pos, available, Resources([0; 6]), Resources([0; 6]), charge)?;
        }
        charge.within(available)
    };
    // Authenticated anchor, history, old duties, active leases (including
    // all protected Court and VSS stock), and unreleased closed stock.
    if !state.fast_job_schedule_room(params, history, daa)? {
        return Err(insufficient("no capacity after live SCHEDULE reservations"));
    }
    let owner = match (scope.stage, row.kind) {
        // The native operator admission is also verified by the processor
        // with the consensus subsidy and the selected unspent Bond.
        (Stage::Genesis, Kind::PaidOperator) if rules.paid_transport() => Owner::Outside(None),
        (Stage::Genesis, Kind::Register | Kind::Start) => {
            // Reuse the actual payer/key/seat cap and cumulative checks.
            // This is a read-only projection at the immutable template.
            // The receipt is discarded; only the accepting fold can store it.
            let verified = direct::verify(
                params,
                state,
                scope.parent.network,
                point.block,
                super::template(header),
                header.blue_score,
                daa,
                &txs[0],
                &mut lookup,
                history,
                |_| Err(invalid()), // W11 requires the authenticated registration cut.
            )?;
            match verified.action {
                direct::Action::Seat(receipt) if row.kind == Kind::Register && receipt.paid == charge.fee_sompi => {
                    Owner::Outside(None)
                }
                direct::Action::Start(_, booking) if row.kind == Kind::Start && booking.reservation.id() == scope.reservation => {
                    Owner::Outside(Some(booking))
                }
                _ => return Err(invalid()),
            }
        }
        (Stage::FirstLease { assignment }, Kind::InitialLease) | (Stage::Handover { assignment }, Kind::NextLease) => {
            // Include this proposed lease in admission exactly once. Its
            // collateral may not be spent by the same candidate.
            let tx = &txs[0];
            let projected = fast_cycle::verify_admission(
                params, history, state, super::template(header), header.blue_score, daa, &tx.payload,
                |p| if tx.inputs.iter().any(|i| &i.previous_outpoint == p) { None } else { lookup(p).map(|e| e.amount) },
            )?;
            let proposed = projected.lease();
            if proposed.role_assignment != assignment {
                return Err(invalid());
            }
            if fast_cycle::separate_initial_packet(params, state, proposed)? {
                if !matches!(scope.stage, Stage::FirstLease { .. }) { return Err(invalid()); }
                let mut room = fast_cycle::initial_lease_room(params, state, history, header.blue_score, daa, assignment)?;
                // The authorizing Start covers only the one-shot Mass.
                // Verification, I/O, transport and proof storage must
                // also fit the original signed service ceilings.
                for (axis, cap) in room.0[2..].iter_mut().zip(&proposed.resources.0[2..]) {
                    *axis = (*axis).min(*cap);
                }
                signed_slice(room)?;
            } else {
                signed_slice(proposed.resources)?;
            }
            Owner::Schedule
        }
        (Stage::Cycle { lease, sequence }, _) => {
            let signed = state.fast_cycle_lease(lease)?.ok_or_else(invalid)?;
            if signed.closed()
                || signed.id() != scope.authority.id
                || !signed.lease.admits_sequence(sequence)
                || signed.lease.capacity_reservation != scope.reservation
                || signed.lease.role_assignment != scope.authority.term
            {
                return Err(invalid());
            }
            let mut available = signed.lease.resources;
            available.0[5] = fast_cycle::available_retained_stock(state, lease)?;
            if row.kind == Kind::PaidOriginal {
                use crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
                let reference = Moe2AwardReference::from_transactions(txs).map_err(|_| invalid())?;
                let rate = state.gc2_registered_claim_rate(reference, daa)?.ok_or_else(invalid)?;
                available = charge.original_limits(rate, available)?;
            }
            signed_slice(available)?;
            Owner::Schedule
        }
        (Stage::Handover { .. }, Kind::Authorization) => {
            Owner::Handover(HandoverTurn::selected(state, policy, scope, daa)?)
        }
        (Stage::Handover { assignment }, Kind::Handover) => {
            let receipt = handover::Handover::open(state, header.hash, point.block, header.blue_score, daa, &txs[0].payload)?
                .ok_or_else(invalid)?;
            let duty = state.tb1_common_service_duty(assignment).map_err(io::Error::other)?.ok_or_else(invalid)?;
            let booking = Allocation::check(params, state, assignment, &receipt.plan, header.blue_score, daa,
                duty.evidence_until_exclusive)?.ok_or_else(invalid)?;
            if receipt.assignment != assignment || booking.reservation.id() != scope.reservation {
                return Err(invalid());
            }
            Owner::Outside(Some(Box::new(booking)))
        }
        _ => return Err(invalid()),
    };
    shared_room(params, state, header, charge, owner, outside, position, initial)?;
    Ok(charge)
}
