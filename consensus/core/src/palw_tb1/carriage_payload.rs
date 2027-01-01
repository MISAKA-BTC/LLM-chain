//! Extract a dedicated-carriage original from the actual paid transactions.
//! This filter is *additional* to native validation. It never accepts a
//! transaction, authorizes a signer, establishes a cut, or grants Work.
//! The caller must validate all ordinary fees, witnesses, selected transitions,
//! clocks, capacity and consumption against this same parent before committing.
use super::{
    carriage, carriage_genesis,
    common_role::{
        handover::{self, authorization},
        intent::succession,
    },
    direct,
    vss_public::successor_ready::CommonVssEpoch,
};
use crate::{
    Hash64,
    config::params::Params,
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    palw_fast_final600::cycle::{self, CycleLeaseV1},
    palw_state_v2::{PalwChainStateV2, fast_jobs::execution},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use sha3::{Digest, Sha3_512};
use std::{collections::HashSet, io};

mod independent;
pub(crate) mod paid;
pub use paid::accepted_subject;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Genesis,
    FirstLease {
        assignment: Hash64,
    },
    Cycle {
        lease: Hash64,
        sequence: u64,
    },
    /// The assignment is the successor's, not its predecessor's.
    Handover {
        assignment: Hash64,
    },
    Recovery {
        assignment: Hash64,
    },
}

impl Stage {
    pub fn carriage_stage(self) -> carriage::Stage {
        match self {
            Self::Genesis => carriage::Stage::Genesis,
            Self::FirstLease { .. } => carriage::Stage::Start,
            Self::Cycle { .. } => carriage::Stage::Lease,
            Self::Handover { .. } => carriage::Stage::Succession,
            Self::Recovery { .. } => carriage::Stage::Recovery,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, borsh::BorshSerialize)]
pub enum Kind {
    Register,
    Start,
    InitialLease,
    Vss,
    Ready,
    ExecFreeze,
    Short,
    Share,
    Certificate,
    Authorization,
    Handover,
    NextLease,
    PaidJob,
    PaidOriginal,
    PaidFacts,
    PaidG14,
    MinimalSecond,
    PaidSupply,
    PaidFinal,
    PaidOperator,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Original {
    pub kind: Kind,
    /// Logical consumption key. Re-signing or changing fee inputs must
    /// never create a second seat, vote, release or preparation opportunity.
    pub id: Hash64,
    /// Native control transaction. The caller binds all fee transactions,
    /// including the mandatory program disclosure for an EXEC close.
    pub transaction: Hash64,
    /// Independent purpose only: EXEC = 0, PANEL = 1.
    pub purpose: Option<u8>,
    pub round: Option<Hash64>,
}

impl Original {
    fn new(tx: &Transaction, kind: Kind, scope: Hash64, slot: &[u8], purpose: Option<u8>) -> Self {
        let id = Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/TB1/carriage/original/v1")
                .chain_update(borsh::to_vec(&(kind, scope, slot)).expect("bounded native original"))
                .finalize()
                .into(),
        );
        Self { kind, id, transaction: tx.id(), purpose, round: purpose.map(|_| scope) }
    }

    pub fn carriage_purpose(&self) -> carriage::Purpose {
        use carriage::Purpose as P;
        match self.kind {
            Kind::Register => P::Register,
            Kind::Start => P::Start,
            Kind::InitialLease => P::InitialLease,
            Kind::Vss => P::Vss,
            Kind::Ready => P::JointReady,
            Kind::ExecFreeze => P::ExecFreeze,
            Kind::Short => {
                if self.purpose == Some(1) {
                    P::PanelShort
                } else {
                    P::ExecShort
                }
            }
            Kind::Share => {
                if self.purpose == Some(1) {
                    P::PanelShare
                } else {
                    P::ExecShare
                }
            }
            Kind::Certificate => {
                if self.purpose == Some(1) {
                    P::PanelCertificate
                } else {
                    P::ExecCertificate
                }
            }
            Kind::Authorization | Kind::Handover => P::Handover,
            Kind::NextLease => P::NextLease,
            Kind::PaidJob => P::PaidJob,
            Kind::PaidOriginal => P::PaidOriginal,
            Kind::PaidFacts => P::PaidFacts,
            Kind::PaidG14 => P::PaidG14,
            Kind::MinimalSecond => P::MinimalSecond,
            Kind::PaidSupply => P::PaidSupply,
            Kind::PaidFinal => P::PaidFinal,
            Kind::PaidOperator => P::PaidOperator,
        }
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid, mixed or consumed native TB1 carriage original")
}

fn require(ok: bool) -> io::Result<()> {
    ok.then_some(()).ok_or_else(invalid)
}

fn paid_original_owner(
    state: &PalwChainStateV2,
    txs: &[Transaction],
) -> io::Result<crate::palw_state_v2::fast_jobs::AcceptedJobOfferV1> {
    use crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
    let reference = Moe2AwardReference::from_transactions(txs).map_err(|_| invalid())?;
    crate::palw_state_v2::fast_jobs::funding::bound_offer(state, reference)
}

/// EXEC requires its ballot. A W13 Original requires all four members.
/// Taking the complete ordinary transaction slice prevents a caller from
/// hiding other lifecycle or unrelated payment transactions in the slot.
fn control_for(txs: &[Transaction], paid: bool) -> io::Result<(&Transaction, Option<&Transaction>)> {
    let exec = |tx: &Transaction| tx.payload.starts_with(execution::TAG);
    let pair = match txs {
        [tx] if !exec(tx) => (tx, None),
        [_, _, _, _] if paid => {
            use super::qf1_original_carrier::template_packet::{attempt, local_original_template_role, OriginalTemplateRole};
            attempt::requested(txs).map_err(|_| invalid())?.ok_or_else(invalid)?;
            let tx = txs.iter().find(|t| local_original_template_role(t) == Some(OriginalTemplateRole::Original)).ok_or_else(invalid)?;
            (tx, None)
        }
        [_, _, _] if paid => (paid::leader(txs)?.ok_or_else(invalid)?, None),
        [_, _] if paid && paid::leader(txs)?.is_some() => (paid::leader(txs)?.ok_or_else(invalid)?, None),
        [a, b] if exec(a) != exec(b) => {
            if exec(a) {
                (a, Some(b))
            } else {
                (b, Some(a))
            }
        }
        _ => return Err(invalid()),
    };
    if let Some(program) = pair.1 {
        require(program.payload.starts_with(super::moe2_exec_close::BALLOT_PROGRAM_TAG))?;
    }
    let mut points = HashSet::new();
    for tx in txs {
        require(
            tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
                && !tx.payload.is_empty()
                && tx.id_is_current()
                && !tx.inputs.is_empty()
                && tx.inputs.iter().all(|input| {
                    !input.signature_script.is_empty()
                        && input.previous_outpoint.transaction_id != Hash64::default()
                        && points.insert(input.previous_outpoint)
                })
                && !tx.outputs.is_empty()
                && tx.outputs.iter().all(|out| out.value > 0),
        )?;
    }
    Ok(pair)
}

/// Read-only projection at the selected point. Use inspect_at for a candidate
/// with a different DAA. No clock advance is inferred from a slot number.
pub fn inspect(state: &PalwChainStateV2, params: &Params, stage: Stage, txs: &[Transaction]) -> io::Result<Vec<Original>> {
    inspect_at(state, params, stage, txs, state.last_point().ok_or_else(invalid)?.daa_score)
}

pub fn inspect_at(
    state: &PalwChainStateV2,
    params: &Params,
    stage: Stage,
    txs: &[Transaction],
    daa: u64,
) -> io::Result<Vec<Original>> {
    require(params.palw_tb1_carriage.is_some())?;
    carriage_genesis::check(params)?;
    let config = direct::Config::selected(params)?;
    require(
        state.last_point().is_some_and(|p| p.daa_score <= daa)
            && params.resident_service_v3_active_at(daa)
            && params.palw_tb1_common_roles_active_at(daa)
            && params.palw_tb1_generation.is_some_and(|r| daa >= r.activation_daa)
            && state.tb1_initial_recovery()?.is_none()
            && state.tb1_common_initial_recovery()?.is_none(),
    )?;
    let profile = params.palw_fast_final600_at(daa).ok_or_else(invalid)?;
    let (tx, program) = control_for(txs, params.palw_tb1_carriage.is_some_and(|r| r.paid_transport()))?;
    let selected = state.tb1_common_direct_start()?;
    let original = if stage == Stage::Genesis {
        require(
            selected.is_none()
                && state.tb1_current_common_handover()?.is_none()
                && (config.open_daa..config.start_until_exclusive).contains(&daa),
        )?;
        genesis(state, params, config, profile.network, tx)?
    } else {
        let start = selected.ok_or_else(invalid)?;
        start.validate(config, params)?;
        match stage {
            Stage::FirstLease { assignment } => {
                require(assignment == start.assignment && state.tb1_current_common_handover()?.is_none())?;
                lease(state, params, tx, assignment, Some(start.block), daa)?
            }
            Stage::Cycle { lease, sequence } => {
                if tx.payload.starts_with(super::qf1_original_carrier::TAG) {
                    require(txs.len() == 4 && params.palw_tb1_carriage.is_some_and(|r| r.paid_transport()))?;
                    let job = paid_original_owner(state, txs)?;
                    require((job.offer.lease, job.offer.cycle_sequence) == (lease, sequence)
                        && job.original_fee_paid.is_none() && !job.original_fee_released
                        && tx.inputs.len() == 1 && tx.inputs[0].previous_outpoint == job.offer.original_fee.input)?;
                }
                independent::inspect(state, params, lease, sequence, tx, program, txs, daa)?
            }
            Stage::Handover { assignment } => {
                require(assignment != start.assignment)?;
                if tx.payload.starts_with(cycle::LEASE_TAG) {
                    lease(state, params, tx, assignment, None, daa)?
                } else {
                    successor(state, params, assignment, tx, daa)?
                }
            }
            // No selected independent-recovery receipt exists in the old
            // rebootstrap codecs. Never reuse a Genesis right or ROLE draw.
            Stage::Recovery { .. } | Stage::Genesis => return Err(invalid()),
        }
    };
    require(params.palw_tb1_carriage.ok_or_else(invalid)?.permits(stage.carriage_stage(), original.carriage_purpose()))?;
    Ok(vec![original])
}

fn genesis(
    state: &PalwChainStateV2,
    params: &Params,
    config: &direct::Config,
    network: Hash64,
    tx: &Transaction,
) -> io::Result<Original> {
    let raw = tx.payload.as_slice();
    let enrollment = paid::enrollment(params, raw);
    require((enrollment || direct::framed(raw)) && tx.inputs.len() == 1 && tx.outputs.len() == 1)?;
    let seats = config.resolve(params)?;
    let assignment = config.selected_assignment(params, network, &seats)?;
    let debit = tx.inputs[0].previous_outpoint;
    if raw.starts_with(direct::REGISTER) {
        let app: succession::Application = borsh::from_slice(&raw[8..succession::WITHDRAW_LEN - MLDSA87_SIGNATURE_LEN])?;
        let i = seats.iter().position(|s| *s == app.participant).ok_or_else(invalid)?;
        direct::check_app(config, &seats, assignment, i, &app)?;
        require(state.tb1_direct_registration(i as u8)?.is_none() && debit == app.mandate.join.input)?;
        return Ok(Original::new(tx, Kind::Register, assignment, &[i as u8], None));
    }
    let mut registrations = [Hash64::default(); 4];
    for (i, id) in registrations.iter_mut().enumerate() {
        let row = state.tb1_direct_registration(i as u8)?.ok_or_else(invalid)?;
        row.check_identity(network, assignment, i)?;
        direct::check_app(config, &seats, assignment, i, &row.application)?;
        require(enrollment || i != 0 || debit == row.application.mandate.registration.input)?;
        *id = row.id();
    }
    if enrollment {
        let body = crate::palw_minimal_review_v1::operator::decode(raw)?;
        require(body.active && body.generation == 1 && body.network == network
            && state.last_point().is_some_and(|p| p.block == body.source_parent)
            && state.minimal_initial_operator_available(&body)?)?;
        return Ok(Original::new(tx, Kind::PaidOperator, assignment, body.operator_id.as_byte_slice(), None));
    }
    require(raw == direct::start_payload(assignment, registrations))?;
    Ok(Original::new(tx, Kind::Start, assignment, &[], None))
}

fn decode_lease(raw: &[u8]) -> io::Result<CycleLeaseV1> {
    require(raw.len() == CycleLeaseV1::PAYLOAD_BYTES && raw.starts_with(cycle::LEASE_TAG))?;
    borsh::from_slice(&raw[8..CycleLeaseV1::SIGNED_BYTES])
}

fn lease(
    state: &PalwChainStateV2,
    params: &Params,
    tx: &Transaction,
    assignment: Hash64,
    start: Option<Hash64>,
    daa: u64,
) -> io::Result<Original> {
    let row = decode_lease(&tx.payload)?;
    row.validate(&params.palw_fast_final600_at(daa).ok_or_else(invalid)?).map_err(io::Error::other)?;
    require(
        params.admits_new_cycle_version(row.version, daa)
            && row.resident()
            && row.role_assignment == assignment
            && daa < row.original_service_until_exclusive_daa
            && state.fast_cycle_lease(row.id())?.is_none(),
    )?;
    let active = state.fast_cycle_leases()?;
    require(!active.iter().any(|other| row.conflicts(&other.lease)))?;
    let kind = if let Some(block) = start {
        require(row.initial_resident() && row.source_anchor == block && active.is_empty())?;
        Kind::InitialLease
    } else {
        require(row.role_epoch > 1 && state.tb1_cohort_authority(assignment)?.is_some())?;
        if row.version == CycleLeaseV1::CERTIFIED_SUCCESSOR {
            let pending = cycle::certified::pending(params, state)?.ok_or_else(invalid)?;
            require(
                pending.assignment == assignment && pending.generation == row.role_epoch && pending.certificate == row.source_anchor,
            )?;
        } else {
            let epoch = CommonVssEpoch::from_state(state)?.ok_or_else(invalid)?;
            require(epoch.assignment == assignment && epoch.epoch_number == row.role_epoch)?;
        }
        Kind::NextLease
    };
    Ok(Original::new(tx, kind, assignment, &[], None))
}

fn decode_opening(raw: &[u8]) -> io::Result<handover::ScheduleOpening> {
    let authorize = raw.starts_with(authorization::TAG);
    let bytes = if authorize {
        require(raw.len() == authorization::CERTIFICATE_BYTES)?;
        &raw[8..8 + authorization::OPENING_BYTES]
    } else {
        require(raw.starts_with(handover::TAG) && raw.len() == 72 + authorization::OPENING_BYTES)?;
        &raw[72..]
    };
    borsh::from_slice(bytes)
}

fn successor(state: &PalwChainStateV2, params: &Params, assignment: Hash64, tx: &Transaction, daa: u64) -> io::Result<Original> {
    let raw = tx.payload.as_slice();
    let authorize = raw.starts_with(authorization::TAG);
    let opening = decode_opening(raw)?;
    let (statement, source) = authorization::Statement::selected(params, state, &opening)?;
    require(assignment == statement.freeze)?;
    let successor = state.tb1_cohort_successor(statement.parent_authority)?;
    let authority = state.tb1_cohort_authority(assignment)?;
    let kind = if authorize {
        require(
            successor.is_none()
                && authority.is_none()
                && (source.plan.rounds[2].release_from_daa..statement.deadline_exclusive_daa).contains(&daa),
        )?;
        statement.verify_packet(&opening, &source.keys, raw)?;
        Kind::Authorization
    } else {
        // The certificate must precede the predecessor cut. Its opening
        // activates only after every old publication has reached that cut.
        let freeze = state.tb1_common_role_freeze(statement.role_round)?.ok_or_else(invalid)?;
        require(
            source.plan.rounds.iter().all(|r| daa >= r.deadline_exclusive_daa)
                && (freeze.terms.service_from_daa..freeze.terms.service_until_exclusive).contains(&daa)
                && &raw[8..72] == statement.role_round.as_byte_slice()
                && authority == Some(statement.id())
                && successor.is_some_and(|[a, b, _]| a == assignment && b == statement.id()),
        )?;
        Kind::Handover
    };
    Ok(Original::new(tx, kind, assignment, &[], None))
}

/// Identify the native owner for routing. This is not an acceptance decision:
/// inspect_at must bind it to the actual candidate and the selected state.
pub fn infer(state: &PalwChainStateV2, params: &Params, txs: &[Transaction]) -> io::Result<Stage> {
    require(params.palw_tb1_carriage.is_some())?;
    carriage_genesis::check(params)?;
    let (tx, _) = control_for(txs, params.palw_tb1_carriage.is_some_and(|r| r.paid_transport()))?;
    let raw = tx.payload.as_slice();
    if direct::framed(raw) || paid::enrollment(params, raw) {
        require(state.tb1_common_direct_start()?.is_none())?;
        return Ok(Stage::Genesis);
    }
    let start = state.tb1_common_direct_start()?.ok_or_else(invalid)?;
    if raw.starts_with(cycle::LEASE_TAG) {
        let row = decode_lease(raw)?;
        let assignment = row.role_assignment;
        return if row.initial_resident() && assignment == start.assignment && row.source_anchor == start.block {
            Ok(Stage::FirstLease { assignment })
        } else if row.resident() && row.role_epoch > 1 && assignment != start.assignment {
            Ok(Stage::Handover { assignment })
        } else {
            Err(invalid())
        };
    }
    if raw.starts_with(authorization::TAG) || raw.starts_with(handover::TAG) {
        let (statement, _) = authorization::Statement::selected(params, state, &decode_opening(raw)?)?;
        return Ok(Stage::Handover { assignment: statement.freeze });
    }
    if params.palw_tb1_carriage.is_some_and(|r| r.paid_transport()) {
        if let Some(owner) = paid::follow(state, txs, tx)? {
            return Ok(Stage::Cycle { lease: owner.job.offer.lease, sequence: owner.job.offer.cycle_sequence });
        }
        if crate::palw_fast_final600::offer::is_payload(raw) {
            let (body, _, _) = crate::palw_fast_final600::offer::authorization_frame(raw)?;
            require(body.version == 2)?;
            return Ok(Stage::Cycle { lease: body.lease, sequence: body.cycle_sequence });
        }
        if raw.starts_with(super::qf1_original_carrier::TAG) {
            let job = paid_original_owner(state, txs)?;
            return Ok(Stage::Cycle { lease: job.offer.lease, sequence: job.offer.cycle_sequence });
        }
    }
    let round = independent::wire_round(params, raw)?;
    let (row, _) = state.fast_vss_round(round)?.ok_or_else(invalid)?;
    require(row.plan.version == cycle::CyclePlanV1::INDEPENDENT && row.plan.listing_pair().is_none())?;
    Ok(Stage::Cycle { lease: row.plan.lease, sequence: row.plan.cycle_sequence })
}
