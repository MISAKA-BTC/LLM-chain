use super::*;
use crate::{
    palw_fast_final600::cycle::{LEASE_TAG, certified},
    palw_state_v2::fast_vss,
    palw_tb1::{
        carriage_payload::Kind,
        common_role::handover::{self, authorization, restart::ledger},
        fast_cycle_vss,
        rebootstrap::RecoveryPurpose,
        split_windows::Service,
        vss_public::successor_ready::CommonVssEpoch,
    },
};

fn booked(state: &PalwChainStateV2, assignment: Hash64, policy: Hash64) -> io::Result<Hash64> {
    let row = state.tb1_stage_reservation(assignment)?.ok_or_else(invalid)?;
    require(row.assignment == assignment && row.policy == policy)?;
    Ok(row.id())
}

fn signed_lease(tx: &Transaction) -> io::Result<CycleLeaseV1> {
    let raw = tx.payload.as_slice();
    require(raw.len() == CycleLeaseV1::PAYLOAD_BYTES && raw.starts_with(LEASE_TAG))?;
    borsh::from_slice(&raw[LEASE_TAG.len()..CycleLeaseV1::SIGNED_BYTES])
}

pub(super) fn lease(
    params: &Params,
    state: &PalwChainStateV2,
    tx: &Transaction,
    assignment: Hash64,
    anchor: Hash64,
    end: u64,
) -> io::Result<Grant> {
    let lease = signed_lease(tx)?;
    let active = params.palw_fast_final600.ok_or_else(invalid)?;
    let duty = state.tb1_common_service_duty(assignment).map_err(io::Error::other)?.ok_or_else(invalid)?;
    let authority = state.tb1_cohort_authority(assignment)?.ok_or_else(invalid)?;
    let start = active.cycle_start(lease.first_sequence).map_err(io::Error::other)?;
    let preparation = lease.phases.absolute(start).map_err(io::Error::other)?[0];
    require(
        lease.role_assignment == assignment
            && duty.service_until_exclusive == lease.original_service_until_exclusive_daa
            && duty.evidence_until_exclusive == lease.original_evidence_until_exclusive_daa,
    )?;
    let reservation = if lease.version == CycleLeaseV1::CERTIFIED_SUCCESSOR {
        // B precedes H. Only the signed capacity of this pending consent is
        // available, never an invented H reservation or a predecessor lot.
        lease.capacity_reservation
    } else {
        let policy = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?;
        booked(state, assignment, policy.id())?
    };
    Ok(Grant {
        id: authority,
        term: assignment,
        seats: duty.seats,
        anchor: Some(anchor),
        reservation,
        until_ms: end,
        deadline_ms: after(preparation)?,
        deadline_daa: duty.service_until_exclusive,
    })
}

pub(super) fn cycle(
    state: &PalwChainStateV2,
    id: Hash64,
    sequence: u64,
    original: &payload::Original,
    tx: &Transaction,
    txs: &[Transaction],
    end: u64,
) -> io::Result<Grant> {
    let duty = state.fast_cycle_lease(id)?.ok_or_else(invalid)?;
    let row = state.fast_vss_cycle(fast_vss::cycle_id(id, sequence))?.ok_or_else(invalid)?;
    let round = original.round.ok_or_else(invalid)?;
    let purpose = original.purpose.ok_or_else(invalid)?;
    let mut deadline_daa = duty.lease.original_service_until_exclusive_daa;
    let deadline_ms = match original.kind {
        Kind::Vss | Kind::Ready => {
            let phase =
                if original.kind == Kind::Ready { 3 } else { usize::from(fast_cycle_vss::inspect_public(&tx.payload)?.slot.phase) };
            let bounds = row.phase_bounds(state)?;
            after(*bounds.get(phase + 2).ok_or_else(invalid)?)?
        }
        Kind::PaidFacts | Kind::PaidG14 | Kind::MinimalSecond | Kind::PaidSupply | Kind::PaidFinal => {
            let owner = payload::paid::follow(state, txs, tx)?.ok_or_else(invalid)?;
            require(owner.kind == original.kind && owner.job.offer.lease == id && owner.job.offer.cycle_sequence == sequence)?;
            deadline_daa = deadline_daa.min(owner.deadline_daa);
            owner.deadline_ms
        }
        Kind::PaidJob => {
            let (body, _, _) = crate::palw_fast_final600::offer::authorization_frame(&tx.payload)?;
            deadline_daa = deadline_daa.min(body.job.deadline_exclusive_daa);
            duty.lease.intake_cut(&duty.profile, sequence).map_err(io::Error::other)?
        }
        Kind::PaidOriginal => {
            use crate::palw_fast_final600::ORIGINAL_WINDOW_MS;
            let queue = state.fast_cycle_queue(id, sequence)?.ok_or_else(invalid)?;
            let [offer] = queue.inner_offer_ids.as_slice() else { return Err(invalid()) };
            let job = state.fast_cycle_offer(*offer)?.ok_or_else(invalid)?;
            require(tx.inputs.len() == 1 && tx.inputs[0].previous_outpoint == job.offer.original_fee.input)?;
            deadline_daa = deadline_daa.min(job.offer.job.deadline_exclusive_daa);
            let start = row.profile.cycle_start(sequence).map_err(io::Error::other)?;
            after(start.checked_add(ORIGINAL_WINDOW_MS[1]).ok_or_else(invalid)?)?
        }
        Kind::ExecFreeze => row.profile.cycle_start(sequence).map_err(io::Error::other)?,
        Kind::Short | Kind::Share | Kind::Certificate => {
            let freeze = state.fast_vss_freeze(round)?.ok_or_else(invalid)?;
            let window = fast_vss::publication_window(state, &row, &freeze)?;
            let through = match original.kind {
                Kind::Short => window.short_through,
                Kind::Share => window.release_through,
                _ => window.through,
            };
            let mut until = after(through)?;
            if purpose == 1 {
                // publication_window verifies the retained Original. Its
                // independent deadlines can be tighter than release bounds.
                let queue = state.fast_cycle_queue(id, sequence)?.ok_or_else(invalid)?;
                let [offer] = queue.inner_offer_ids.as_slice() else { return Err(invalid()) };
                let job = state.fast_cycle_offer(*offer)?.ok_or_else(invalid)?;
                let payment = state.fast_job_original_payment(job.original_fee_paid.ok_or_else(invalid)?)?.ok_or_else(invalid)?;
                let set = state.minimal_review_candidate_set(payment.claim())?.ok_or_else(invalid)?;
                require(payment.offer() == *offer && set.id() == freeze.consumer_root)?;
                deadline_daa = deadline_daa.min(set.original_deadline_daa);
                until = until.min(set.original_deadline_ms);
            }
            until
        }
        _ => return Err(invalid()),
    };
    Ok(Grant {
        id,
        term: duty.lease.role_assignment,
        seats: duty.seats,
        anchor: Some(duty.accepted_block),
        reservation: duty.lease.capacity_reservation,
        until_ms: duty.lease.coverage_until_ms.min(end),
        deadline_ms,
        deadline_daa,
    })
}

pub(super) fn handover(
    params: &Params,
    state: &PalwChainStateV2,
    header: &Header,
    tx: &Transaction,
    kind: Kind,
    assignment: Hash64,
    end: u64,
) -> io::Result<Grant> {
    let daa = header.daa_score;
    match kind {
        Kind::Authorization => {
            // The successor has not been authorized yet. The predecessor
            // carries its own quorum, under the existing ROLE reservation.
            let source = CommonVssEpoch::from_state(state)?.ok_or_else(invalid)?;
            let opening: handover::ScheduleOpening = borsh::from_slice(
                tx.payload
                    .get(authorization::TAG.len()..authorization::TAG.len() + authorization::OPENING_BYTES)
                    .ok_or_else(invalid)?,
            )?;
            let (statement, _) = authorization::Statement::selected(params, state, &opening)?;
            let result = state.tb1_common_role_assignment(statement.role_round)?.ok_or_else(invalid)?;
            let duty = state.tb1_common_service_duty(source.assignment).map_err(io::Error::other)?.ok_or_else(invalid)?;
            require(
                result.freeze == assignment
                    && statement.freeze == assignment
                    && source.authority_id == Some(statement.parent_authority)
                    && state.tb1_split_permits(source.assignment, RecoveryPurpose::Role, Service::Handover, daa)?,
            )?;
            Ok(Grant {
                id: statement.parent_authority,
                term: source.assignment,
                seats: duty.seats,
                anchor: Some(result.block),
                reservation: booked(state, source.assignment, statement.policy)?,
                until_ms: end,
                deadline_ms: end,
                deadline_daa: statement.deadline_exclusive_daa.min(duty.service_until_exclusive),
            })
        }
        Kind::Handover => {
            let id = state.tb1_cohort_authority(assignment)?.ok_or_else(invalid)?;
            let (statement, _) = authorization::Statement::certified_opening(params, state, id)?;
            let [selected, authority, certificate] = state.tb1_cohort_successor(statement.parent_authority)?.ok_or_else(invalid)?;
            require((selected, authority) == (assignment, id))?;
            let parent = state.last_point().ok_or_else(invalid)?;
            let receipt = handover::Handover::open(state, header.hash, parent.block, header.blue_score, daa, &tx.payload)?
                .ok_or_else(invalid)?;
            require(
                receipt.assignment == assignment
                    && receipt.epoch_number == statement.generation
                    && receipt.opening.commitment() == statement.schedule,
            )?;
            let duty = state.tb1_common_service_duty(assignment).map_err(io::Error::other)?.ok_or_else(invalid)?;
            let booked =
                Allocation::check(params, state, assignment, &receipt.plan, header.blue_score, daa, duty.evidence_until_exclusive)?
                    .ok_or_else(invalid)?;
            let permit = ledger::admission(params, state, &statement, daa)?.ok_or_else(invalid)?;
            let mut deadline_daa = duty.service_until_exclusive;
            for round in &receipt.plan.rounds {
                deadline_daa = deadline_daa.min(round.release_from_daa);
            }
            if permit.requires_funding() {
                let restart = state.tb1_restart_record(ledger::consumption_key(&statement))?.ok_or_else(invalid)?;
                deadline_daa = deadline_daa.min(restart_end(restart.service_from, restart.windows, daa)?);
            }
            Ok(Grant {
                id,
                term: assignment,
                seats: duty.seats,
                anchor: Some(certificate),
                reservation: booked.reservation.id(),
                until_ms: end,
                deadline_ms: end,
                deadline_daa,
            })
        }
        Kind::NextLease => {
            let row = signed_lease(tx)?;
            let anchor = if row.version == CycleLeaseV1::CERTIFIED_SUCCESSOR {
                let pending = certified::pending_at(params, state, header.blue_score, daa)?.ok_or_else(invalid)?;
                require(pending.assignment == assignment && pending.certificate == row.source_anchor)?;
                pending.certificate
            } else {
                let source = CommonVssEpoch::from_state(state)?.ok_or_else(invalid)?;
                require(source.assignment == assignment && source.epoch_number == row.role_epoch)?;
                source.activated_at
            };
            lease(params, state, tx, assignment, anchor, end)
        }
        _ => Err(invalid()),
    }
}

pub(super) fn restart_end(from: u64, windows: ledger::RestartWindows, daa: u64) -> io::Result<u64> {
    require(windows.valid())?;
    let at = |offset| from.checked_add(offset).ok_or_else(invalid);
    let normal = at(windows.normal_until_offset)?;
    let later = at(windows.from_offset)?..at(windows.until_offset)?;
    if (from..normal).contains(&daa) {
        Ok(normal)
    } else if later.contains(&daa) {
        Ok(later.end)
    } else {
        Err(invalid())
    }
}
