//! RFC-0045 native money qualification. Assignment funds are a separate purpose
//! from TFO1 and from the fresh, output-dependent Case funds. These calculations
//! never replace the ordinary transaction scripts or an atomic native writer.
mod restore;
use crate::palw_native_settlement_v1::conditional;
use crate::{
    Hash64,
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use borsh::{BorshDeserialize, BorshSerialize};
use misaka_palw_positive_contract::{
    ContractError,
    assignment::{AssignmentAdmissionBundleV2, AssignmentTermsV2, policy::AssignmentPolicyV2},
    assignment::{
        control_material::{ASSIGNMENT_CONTROL_OVERHEAD_BYTES_V2, AssignmentControlViewV2},
        journal::{AssignmentJournalEventKindV2, AssignmentMetadataPurposeV2, assignment_payload_digest_v2},
        rows::{AssignmentFundingRow, AssignmentJournalFrameRow, AssignmentSettlementRow},
    },
    identity::{Digest, PUBKEY_BYTES, principal},
    native::KERNEL_AUX_TABLE,
    rows::{AcceptedMaterial, BalanceLeg, NativeHash64, NativeOutpoint},
    rows::{NativeRowBody, NativeRowValue},
};
pub(crate) use restore::case_service_position_v2;
use std::collections::HashMap;

fn hash<T: BorshSerialize>(domain: &[u8], value: &T) -> Digest {
    struct DigestWriter(blake2b_simd::State);
    impl std::io::Write for DigestWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut writer = DigestWriter(blake2b_simd::Params::new().hash_length(64).key(domain).to_state());
    value.serialize(&mut writer).expect("fixed Assignment money preimage serialization");
    Digest(writer.0.finalize().as_bytes().try_into().expect("64-byte purpose digest"))
}

/// Return signed frame bytes and the ceiling for frames plus records.
/// In assigned Cases each source request/response adds its entire body
/// to both counters (zero outer charge). Only frames add transport alone.
/// Records are metered separately and must fit under both original caps.
pub(crate) fn prover_submission_window_v2(
    usage: &misaka_palw_positive_contract::rows::AggregateUsage,
    transport: u64,
    prover: u64,
) -> Option<(u64, u64)> {
    let frames = usage.transmitted_bytes.checked_sub(usage.retained_bytes)?;
    let limit = prover.min(transport.checked_sub(usage.retained_bytes)?);
    (frames <= limit).then_some((frames, limit))
}

pub(crate) fn assignment_submission_window_v2(
    a: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    case: &misaka_palw_positive_contract::rows::CaseRow,
) -> Option<(u64, u64)> {
    let transport = a.source_consent.budget.transmitted_bytes.min(case.service.budget.transmitted_bytes);
    prover_submission_window_v2(&case.usage, transport, a.prover_consent.max_submitted_bytes)
}

pub(crate) fn case_relay_rotation_reservation_v2(
    origin: misaka_palw_positive_contract::rows::AcceptedOrigin,
    case_reservation: AcceptedMaterial,
    pending_reservation: AcceptedMaterial,
) -> AcceptedMaterial {
    let digest = blake2b_simd::Params::new()
        .hash_length(64)
        .key(b"misaka/positive/case-relay-rotation/v2/r1")
        .to_state()
        .update(&case_reservation.digest.0)
        .update(&pending_reservation.digest.0)
        .finalize();
    AcceptedMaterial { origin, digest: Digest(*digest.as_array()) }
}

pub(crate) fn relay_origin_precedes_v2(
    accepted: misaka_palw_positive_contract::rows::AcceptedOrigin,
    origin: misaka_palw_positive_contract::rows::AcceptedOrigin,
) -> bool {
    if accepted.accepting_block == origin.accepting_block {
        accepted.accepted_daa == origin.accepted_daa
            && accepted.accepted_blue_score == origin.accepted_blue_score
            && (accepted.accepted_tx_ordinal, accepted.event_ordinal) < (origin.accepted_tx_ordinal, origin.event_ordinal)
    } else {
        accepted.accepted_daa <= origin.accepted_daa && accepted.accepted_blue_score < origin.accepted_blue_score
    }
}

/// Open, Join and a Case operation are separate native carriers. A
/// larger event index cannot create a handover within the same spend.
pub fn assignment_tx_precedes_v2(
    earlier: misaka_palw_positive_contract::rows::AcceptedOrigin,
    later: misaka_palw_positive_contract::rows::AcceptedOrigin,
) -> bool {
    earlier.carrier_transaction != later.carrier_transaction && earlier_tx_position(earlier, later)
}

/// The rooted reader and the raw journal reader must classify the same
/// fixed service. Paying for admission names Open/Join material. Storage
/// must name a distinct, later writer transaction before the debit.
pub fn fixed_service_purpose_v2(admitted: AcceptedMaterial, row: &AssignmentSettlementRow) -> Option<AssignmentMetadataPurposeV2> {
    if !assignment_tx_precedes_v2(row.receipt.origin, row.origin) {
        return None;
    }
    if row.receipt == admitted {
        return Some(AssignmentMetadataPurposeV2::Admission);
    }
    (row.receipt.digest != admitted.digest && assignment_tx_precedes_v2(admitted.origin, row.receipt.origin))
        .then_some(AssignmentMetadataPurposeV2::FixedMetadataRetention)
}

/// One native operation per carrier. A writer receipt may be another
/// event of the same operation, but a larger event number cannot change
/// the transaction, its selected position, source block or either clock.
pub(crate) fn assignment_control_follows_v2(
    earlier: misaka_palw_positive_contract::rows::AcceptedOrigin,
    next: &AssignmentJournalFrameRow,
) -> bool {
    next.header.is_receipt_of(earlier) || assignment_tx_precedes_v2(earlier, next.header.origin)
}

fn earlier_tx_position(
    earlier: misaka_palw_positive_contract::rows::AcceptedOrigin,
    later: misaka_palw_positive_contract::rows::AcceptedOrigin,
) -> bool {
    (earlier.accepting_block != later.accepting_block || earlier.accepted_tx_ordinal < later.accepted_tx_ordinal)
        && relay_origin_precedes_v2(earlier, later)
}

/// RFC-0010 §9. Registration must be present in the selected parent
/// before funding. Same-block order suffices for an idempotent retry of R,
/// but cannot turn it into authority for an initial or successor lock.
pub(crate) fn relay_registered_before_funding_v2(
    registration: misaka_palw_positive_contract::rows::AcceptedOrigin,
    funding: misaka_palw_positive_contract::rows::AcceptedOrigin,
) -> bool {
    registration.in_earlier_block_than(funding)
}

/// Join admission and historical readers all use the policy pinned by
/// Open. Personal retention is a separate floor, never a refund window.
pub fn assignment_refund_before_v2(retention: u64, window: u64, reserved: u64) -> Option<u64> {
    retention.checked_add(window).filter(|&end| end > retention && end <= reserved)
}

/// Immutable Open commitments survive later changes to the Case and its funding cursor.
pub(crate) fn assignment_result_matches_v2(
    assignment: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    result: &misaka_palw_positive_contract::rows::ResultRow,
    case: &misaka_palw_positive_contract::rows::CaseRow,
) -> bool {
    result.origin.accepted_daa < assignment.bundle.terms.result_before_daa
        && result.result.job == assignment.job
        && result.result.input == assignment.input
        && result.result.registered_class == assignment.bundle.terms.registered_class
        && result.miner_key == assignment.worker_key
        && result.result.scope.ruleset == assignment.bundle.terms.ruleset
        && result.result.scope.network == assignment.bundle.terms.network
        && result.result.scope.branch.0 == assignment.bundle.terms.branch_anchor.0
        && case.service.budget.witness_attempts <= assignment.prover_consent.max_attempts
        && case.service.budget.witness_attempts <= assignment.source_consent.budget.witness_attempts
        && result.policy == assignment.positive_policy
        && result.fired_fork == assignment.fired_rules
        && result.dependencies == assignment.dependencies
        && result.role_assignment == (AcceptedMaterial { origin: assignment.origin, digest: assignment.id().0 })
}

pub(crate) fn original_case_reservation_v2(
    a: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    case: &misaka_palw_positive_contract::rows::CaseRow,
    funds: &misaka_palw_positive_contract::rows::FundingRow,
) -> bool {
    funds.liability == case.liability
        && case.reservation
            == crate::palw_positive_assignment_material_v2::assigned_case_reservation_v2(a, funds.funding_origin, case, funds)
}

/// Only the op9 birth image is checked here. A snapshot may already
/// contain later service, witness and Court decisions.
pub(crate) fn initial_case_state_v2(
    assignment: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    case: &misaka_palw_positive_contract::rows::CaseRow,
    funds: &misaka_palw_positive_contract::rows::FundingRow,
    origin: misaka_palw_positive_contract::rows::AcceptedOrigin,
) -> bool {
    use misaka_palw_positive_contract::messages::{ClaimStatus, MinerDataStatus, WitnessStatus};
    case.last_event == origin
        && case.status == ClaimStatus::ResultCommitted
        && case.miner_data == MinerDataStatus::NotRequested
        && case.witness_status == WitnessStatus::Building
        && case.positive_witness.is_none()
        && case.usage == Default::default()
        && case.unresolved_fraud == 0
        && case.maturity_daa >= origin.accepted_daa
        && case.maturity_daa < assignment.bundle.terms.reserve_until_daa
        && funds.funding_origin == origin
        && funds.current_outpoint == Some(funds.original_outpoint)
        && funds.last_settlement.is_none()
        && [funds.fee, funds.capital, funds.surplus].iter().all(|leg| leg.initial == leg.remaining)
        && original_case_reservation_v2(assignment, case, funds)
}

/// At the BindResult edge the current A coin is still visible in both directions.
pub(crate) fn distinct_case_source_v2(poster: &AssignmentFundingRow, payer: &[u8; PUBKEY_BYTES], point: NativeOutpoint) -> bool {
    payer == &poster.payer_key && poster.original_outpoint != point && poster.current_outpoint != Some(point)
}

/// Reopen the bounds countersigned at Open against the initial C output,
/// never against a later, smaller continuation or a current policy.
pub(crate) fn within_original_case_bounds_v2(
    bundle: &AssignmentAdmissionBundleV2,
    case: &misaka_palw_positive_contract::rows::CaseRow,
    funds: &misaka_palw_positive_contract::rows::FundingRow,
) -> bool {
    let future = &bundle.future_case;
    funds.consent.payer == future.payer
        && funds.consent.refund_payload == future.refund_payload
        && funds.basis.required_fee <= future.max_case_fee
        && funds.basis.required_capital <= future.max_case_capital
        && funds.initial_locked <= future.max_case_locked
        && funds.consent.max_locked <= future.max_case_locked
        && funds.consent.max_fees <= future.max_case_fee
        && funds.funding_origin.accepted_daa < funds.consent.admission_expiry
        && funds.consent.admission_expiry <= future.case_admission_before_daa
        && case.service.deadline <= future.service_before_daa
}

/// Outer clock shared by live admission, refund and historical replay.
/// The actual signed cancellation may end earlier. Its two signatures
/// and the exact earlier cutoff remain mandatory at native verification.
pub(crate) fn unused_close_status_v2(
    kind: AssignmentJournalEventKindV2,
    now: u64,
    before: u64,
) -> Option<misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2> {
    use misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2 as Status;
    match kind {
        AssignmentJournalEventKindV2::Cancel if now < before => Some(Status::Cancelled),
        AssignmentJournalEventKindV2::Expire if now >= before => Some(Status::ExpiredUnconsumed),
        _ => None,
    }
}

/// Cold availability check, not a spend capability. The immutable frame
/// commits to the signatures. Execution and refund replay still authenticate
/// both against the registered keys at the original accepted prefix.
pub fn matches_retained_close_v2(
    header: &misaka_palw_positive_contract::assignment::journal::AssignmentJournalHeaderV2,
    row: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    body: &[u8],
) -> bool {
    retained_close(header, row, body, None)
}

/// Check both original cancellation signatures when planning a return.
/// The native writer must still reopen the historical bond and policy prefix.
pub fn authenticated_return_close_v2(
    header: &misaka_palw_positive_contract::assignment::journal::AssignmentJournalHeaderV2,
    row: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    body: &[u8],
    payer: &[u8; misaka_palw_positive_contract::identity::PUBKEY_BYTES],
) -> bool {
    retained_close(header, row, body, Some(payer))
}

fn retained_close(
    header: &misaka_palw_positive_contract::assignment::journal::AssignmentJournalHeaderV2,
    row: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    body: &[u8],
    payer: Option<&[u8; misaka_palw_positive_contract::identity::PUBKEY_BYTES]>,
) -> bool {
    use misaka_palw_positive_contract::{assignment::role_actions::AssignmentCancellationV2, identity::SIGNATURE_BYTES};
    let now = header.origin.accepted_daa;
    if header.assignment != row.id()
        || unused_close_status_v2(header.kind, now, row.bundle.terms.result_before_daa) != Some(row.status)
    {
        return false;
    }
    match header.kind {
        AssignmentJournalEventKindV2::Cancel => {
            let Some(mut bytes) = body.strip_prefix(&[2, 0, 1, 0, 10]) else { return false };
            let Ok(cancel) = AssignmentCancellationV2::deserialize_reader(&mut bytes) else { return false };
            if bytes.len() != 2 * SIGNATURE_BYTES {
                return false;
            }
            let Some(payer) = payer else { return cancel.check(&row.bundle, now).is_ok() };
            let (poster, worker) = bytes.split_at(SIGNATURE_BYTES);
            let (Ok(poster), Ok(worker)) = (poster.try_into(), worker.try_into()) else { return false };
            cancel.authenticate_poster(&row.bundle, payer, poster, now).is_ok()
                && cancel.authenticate_worker(&row.bundle, &row.worker_key, worker, now).is_ok()
        }
        AssignmentJournalEventKindV2::Expire => body.strip_prefix(&[2, 0, 1, 0, 11]) == Some(header.assignment.0.0.as_slice()),
        _ => false,
    }
}

/// Case decisions must be made after binding and before the actual
/// debit. A service receipt may precede binding and is checked separately.
pub(crate) fn case_decision_in_order_v2(
    binding: misaka_palw_positive_contract::rows::AcceptedOrigin,
    payment: &misaka_palw_positive_contract::assignment::rows::AssignmentSettlementRow,
) -> bool {
    relay_origin_precedes_v2(binding, payment.receipt.origin)
        && relay_origin_precedes_v2(payment.receipt.origin, payment.origin)
}

/// The original pre-Case return spends against the Cancel/Expire payload.
/// Settlement-once binds the source leg and amount cursor; it does not bind
/// this payload. Recheck the independent selected journal in both directions.
pub fn unused_return_matches_v2(
    status: misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2,
    result_before: u64,
    frame: &AssignmentJournalFrameRow,
    payment: &misaka_palw_positive_contract::assignment::rows::AssignmentSettlementRow,
) -> bool {
    use misaka_palw_positive_contract::assignment::rows::{
        AssignmentSettlementFundingV2 as Funding, AssignmentSettlementLegV2 as Leg,
    };
    let close = frame.header.origin;
    unused_close_status_v2(frame.header.kind, close.accepted_daa, result_before) == Some(status)
        && frame.validate_shape().is_ok()
        && frame.header.assignment == payment.assignment
        && frame.payload == payment.receipt
        && payment.funding == Funding::Poster
        && payment.leg == Leg::Refund
        && assignment_tx_precedes_v2(close, payment.origin)
}

/// r1 only: before a Case exists the sole authorized payment is the
/// first worker/surplus return. Neither an equal total nor a valid once
/// marker alone identifies the output order and the owner of each leg.
pub(crate) fn unused_tranche_matches_v2(
    funding: &AssignmentFundingRow,
    payment: &misaka_palw_positive_contract::assignment::rows::AssignmentSettlementRow,
) -> bool {
    use misaka_palw_positive_contract::assignment::rows::{AssignmentSettlementFundingV2 as F, AssignmentSettlementLegV2 as L};
    let (source, amount) = if payment.ordinal == 0 && funding.worker.initial != 0 {
        (0, funding.worker.initial)
    } else if payment.ordinal == u64::from(funding.worker.initial != 0) {
        (3, funding.surplus.initial)
    } else {
        return false;
    };
    amount > 0
        && payment.amount == amount
        && payment.debit == funding.original_outpoint
        && payment.assignment == funding.assignment
        && payment.funding == F::Poster
        && payment.leg == L::Refund
        && payment.party == funding.authorization.payer
        && payment.recipient == funding.authorization.refund_payload
        && payment.once.digest.0
            == crate::palw_settlement_once_v1::PalwSettlementObligationV1::assignment_return_v2(
                funding.assignment,
                funding.original_outpoint,
                source,
                payment.party,
                0,
            )
            .id_v1()
}

pub(crate) fn unused_return_complete_v2(funding: &AssignmentFundingRow) -> bool {
    // Called on a locally validated funding row with conserved legs.
    funding.last_settlement.is_some()
        && funding.worker.refunded == funding.worker.initial
        && funding.surplus.refunded == funding.surplus.initial
        && funding.fee.remaining == funding.fee.initial
        && funding.capital.remaining == funding.capital.initial
        && (funding.worker.initial != 0 || funding.surplus.initial != 0)
}

/// A failed Case returns the worker reserve to the original payer. The
/// payer's settlement ordinal may include other accounts. Identify this
/// leg by its original source and zero return cursor instead.
pub(crate) fn first_poster_return_v2(
    f: &AssignmentFundingRow,
    s: &misaka_palw_positive_contract::assignment::rows::AssignmentSettlementRow,
    source: u8,
) -> bool {
    use misaka_palw_positive_contract::assignment::rows::{AssignmentSettlementFundingV2 as F, AssignmentSettlementLegV2 as L};
    s.assignment == f.assignment
        && s.funding == F::Poster
        && s.leg == L::Refund
        && s.party == f.authorization.payer
        && s.once.digest.0
            == crate::palw_settlement_once_v1::PalwSettlementObligationV1::assignment_return_v2(
                f.assignment,
                f.original_outpoint,
                source,
                s.party,
                0,
            )
            .id_v1()
}

/// A failed r1 payment is a *single* cooperative transfer, even though
/// the account journal contains one row per nonempty leg. Native keys sort
/// little-endian ordinals as bytes, so either leg can be visited first.
#[derive(Default)]
pub(crate) struct FailedPosterReturnV2 {
    first: Option<AssignmentSettlementRow>,
    legs: u8,
}

impl FailedPosterReturnV2 {
    pub(crate) fn observe(&mut self, f: &AssignmentFundingRow, s: &AssignmentSettlementRow) -> Result<(), ContractError> {
        let (flag, amount) = if first_poster_return_v2(f, s, 0) {
            (1, f.worker.initial)
        } else if first_poster_return_v2(f, s, 3) {
            (2, f.surplus.initial)
        } else {
            return Err(ContractError::Identity);
        };
        if amount == 0
            || s.amount != amount
            || s.recipient != f.authorization.refund_payload
            || s.once.origin != s.origin
            || self.legs & flag != 0
        {
            return Err(ContractError::Identity);
        }
        if let Some(prev) = &self.first {
            let (worker, surplus) = if flag == 1 { (s, prev) } else { (prev, s) };
            if worker.origin != surplus.origin || worker.receipt != surplus.receipt || !assignment_payment_follows_v2(worker, surplus)
            {
                return Err(ContractError::Identity);
            }
        } else {
            self.first = Some(*s);
        }
        self.legs |= flag;
        Ok(())
    }

    pub(crate) fn complete(self, f: &AssignmentFundingRow) -> Result<Option<AssignmentSettlementRow>, ContractError> {
        if self.legs == 0 && f.worker.refunded == 0 && f.surplus.refunded == 0 {
            return Ok(None);
        }
        let required = u8::from(f.worker.initial != 0) | (u8::from(f.surplus.initial != 0) << 1);
        if required == 0
            || self.legs != required
            || f.worker.paid != 0
            || f.worker.refunded != f.worker.initial
            || f.surplus.refunded != f.surplus.initial
        {
            return Err(ContractError::Identity);
        }
        Ok(self.first)
    }
}

/// A service can start at the original admission itself. A later
/// retirement or a change of cursor cannot move it to the next funding.
pub(crate) fn service_belongs_to_interval_v2(
    funded: misaka_palw_positive_contract::rows::AcceptedOrigin,
    receipt: misaka_palw_positive_contract::rows::AcceptedOrigin,
    debit: misaka_palw_positive_contract::rows::AcceptedOrigin,
) -> bool {
    // Admission is the funding operation itself. A later fixed-service
    // proof and its payment each require a separate native transaction.
    assignment_tx_precedes_v2(funded, debit)
        && (receipt == funded || assignment_tx_precedes_v2(funded, receipt))
        && assignment_tx_precedes_v2(receipt, debit)
}

/// Structural floor for assigned r1 Cases. Only a first response can
/// earn a source unit. Every one is strictly positive, but the remaining
/// budget is not itself evidence of a price. Native replay also computes
/// the exact sum from immutable unit quotes and reserves pending requests.
pub(crate) fn unpaid_first_source_v2(earned: u64, paid: u64, unspent: u64, unpaid_units: u64) -> Option<u64> {
    let due = earned.checked_sub(paid)?;
    ((unpaid_units == 0) == (due == 0) && unpaid_units <= due && due <= unspent).then_some(due)
}

/// A payment number belongs to the Assignment, leg and party. Switching
/// funding accounts cannot start a second sequence. Several tranches of a
/// single spend may occupy the same event, but must share its one input.
pub fn assignment_payment_follows_v2(
    prev: &misaka_palw_positive_contract::assignment::rows::AssignmentSettlementRow,
    row: &misaka_palw_positive_contract::assignment::rows::AssignmentSettlementRow,
) -> bool {
    prev.assignment == row.assignment
        && prev.leg == row.leg
        && prev.party == row.party
        && prev.ordinal.checked_add(1) == Some(row.ordinal)
        && prev.once.digest != row.once.digest
        && if prev.origin == row.origin {
            prev.funding == row.funding && prev.debit == row.debit
        } else {
            prev.debit != row.debit && assignment_tx_precedes_v2(prev.origin, row.origin)
        }
}

/// The signed maximum is shared by all candidates. An additional consent
/// can limit its own work further but can never refill a spent Case attempt.
pub(crate) fn remaining_assignment_attempts_v2(original: u32, source: u32, case: u32, consumed: u32) -> Result<u32, ContractError> {
    original.min(source).min(case).checked_sub(consumed).filter(|n| *n > 0).ok_or(ContractError::Budget)
}

/// Reopen the original op13 and the exact native coin. A later
/// continuation or a second output to the same key is not the Join.
pub(crate) fn matches_join_funding_tx_v2(
    funds: &misaka_palw_positive_contract::assignment::rows::AssignmentProverFundingRow,
    tx: &Transaction,
) -> bool {
    let coin = funds.original_outpoint;
    let Some(output) = tx.outputs.get(coin.index as usize) else { return false };
    let Some(body) = tx.payload.strip_prefix(&[1, 0, 176]) else { return false };
    coin.transaction.0 == tx.id().as_bytes()
        && output.value == funds.initial_locked
        && payload(output) == Some(Digest(kaspa_hashes::blake2b_512_address_payload(&funds.payer_key).as_bytes()))
        && matches_join_funding_body_v2(funds, body)
}

pub(crate) fn matches_join_funding_body_v2(
    funds: &misaka_palw_positive_contract::assignment::rows::AssignmentProverFundingRow,
    body: &[u8],
) -> bool {
    crate::palw_positive_funding_relay_v2::canonical_equal(&(2u16, 1u16, 13u8, &funds.consent, &funds.payer_signature), body)
}

/// A Join or settlement names the Case only if its operation was
/// accepted after op9. Neither the latest status nor a second event
/// in the same transaction establishes that ordering.
pub(crate) fn follows_assignment_use_v2(
    used: Option<misaka_palw_positive_contract::rows::AcceptedOrigin>,
    at: misaka_palw_positive_contract::rows::AcceptedOrigin,
) -> Result<bool, ContractError> {
    match used {
        None => Ok(false),
        Some(u) if assignment_tx_precedes_v2(at, u) => Ok(false),
        Some(u) if assignment_tx_precedes_v2(u, at) => Ok(true),
        _ => Err(ContractError::Identity),
    }
}

pub fn retained_join_at_use_v2(
    header: &misaka_palw_positive_contract::assignment::journal::AssignmentJournalHeaderV2,
    body: &[u8],
    used: Option<&misaka_palw_positive_contract::assignment::rows::AssignmentUseRow>,
    read: impl FnOnce(misaka_palw_positive_contract::native::NativeRowKey) -> Option<NativeRowBody>,
) -> Option<u64> {
    if used.is_some_and(|u| u.assignment != header.assignment || u.binding.origin != u.origin) {
        return None;
    }
    let after = follows_assignment_use_v2(used.map(|u| u.origin), header.origin).ok()?;
    let expected = used.filter(|_| after).map(|u| (u.case, u.result));
    retained_join_fee_limit_v2(header, body, |key| {
        let row = read(key)?;
        match &row {
            NativeRowBody::AssignmentProverFunding(f) if f.consent.case == expected => Some(row),
            _ => None,
        }
    })
}

/// Join the literal op13 to both selected rows, even for a prover with
/// no paid work. The original account owner check is shared with live
/// admission and undo. Signatures are authenticated by the state owner.
pub fn retained_join_owner_at_use_v2(
    header: &misaka_palw_positive_contract::assignment::journal::AssignmentJournalHeaderV2,
    body: &[u8],
    assignment: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    used: Option<&misaka_palw_positive_contract::assignment::rows::AssignmentUseRow>,
    retired: bool,
    mut read: impl FnMut(misaka_palw_positive_contract::native::NativeRowKey) -> Option<NativeRowBody>,
) -> Option<u64> {
    use misaka_palw_positive_contract::{assignment::AssignmentRoleV2, native::NativeRowKey};
    if header.origin.event_ordinal != 0 {
        return None;
    }
    retained_join_at_use_v2(header, body, used, |key| {
        let row = read(key)?;
        let NativeRowBody::AssignmentProverFunding(f) = &row else { return None };
        let key = NativeRowKey::AssignmentRole {
            assignment: header.assignment,
            role: AssignmentRoleV2::Prover,
            bond: f.consent.prover,
        };
        let NativeRowBody::AssignmentRole(role) = read(key)? else { return None };
        if role.retired != retired {
            return None;
        }
        check_join_owner_v2(assignment, &role, f).ok()?;
        Some(row)
    })
}

/// Bind a retained Join to the original signed J row, including a retired
/// provider. The optional Case changes the prover offset. Decode only the
/// fixed-size consent, then compare the complete body without allocating a
/// second signature. Role authentication and UTXO checks remain separate.
pub fn matches_retained_join_v2(
    header: &misaka_palw_positive_contract::assignment::journal::AssignmentJournalHeaderV2,
    body: &[u8],
    read: impl FnOnce(misaka_palw_positive_contract::native::NativeRowKey) -> Option<NativeRowBody>,
) -> bool {
    retained_join_fee_limit_v2(header, body, read).is_some()
}

/// Recover only the original personal fee ceiling. Current remaining
/// funds and accrued service can already reflect later payments.
pub fn retained_join_fee_limit_v2(
    header: &misaka_palw_positive_contract::assignment::journal::AssignmentJournalHeaderV2,
    body: &[u8],
    read: impl FnOnce(misaka_palw_positive_contract::native::NativeRowKey) -> Option<NativeRowBody>,
) -> Option<u64> {
    use misaka_palw_positive_contract::{assignment::role_actions::AssignmentProverJoinV2, native::NativeRowKey};
    let mut bytes = body.strip_prefix(&[2, 0, 1, 0, 13])?;
    let join = AssignmentProverJoinV2::deserialize_reader(&mut bytes).ok()?;
    if header.kind != AssignmentJournalEventKindV2::JoinProver
        || (join.version, join.revision) != (2, 1)
        || join.assignment != header.assignment
    {
        return None;
    }
    let key = NativeRowKey::AssignmentProverFunding { assignment: header.assignment, prover: join.prover };
    let NativeRowBody::AssignmentProverFunding(f) = read(key)? else { return None };
    (f.assignment == header.assignment && f.funding_origin == header.origin && matches_join_funding_body_v2(&f, body))
        .then_some(f.fee.initial)
}

pub(crate) fn matches_poster_open_v2(
    a: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    f: &AssignmentFundingRow,
) -> bool {
    f.assignment == a.id()
        && f.funding_origin == a.origin
        && f.reservation == a.reservation
        && f.liability == a.liability
        && f.authorization == a.bundle.funding
}

// Validated receipts use the original carrier for admission and a
// distinct carrier for retention. A new outpoint or ordinal is not a unit.
pub(crate) fn record_fixed_service_v2(seen: &mut [bool; 2], original: NativeOutpoint, receipt: NativeHash64) -> bool {
    let purpose = if receipt == original.transaction {
        AssignmentMetadataPurposeV2::Admission
    } else {
        AssignmentMetadataPurposeV2::FixedMetadataRetention
    };
    record_fixed_service_purpose_v2(seen, purpose)
}

/// The journal has already classified the literal admission or later
/// presentation. Use the same two slots as the native debit and undo.
pub fn record_fixed_service_purpose_v2(seen: &mut [bool; 2], purpose: AssignmentMetadataPurposeV2) -> bool {
    let slot = match purpose {
        AssignmentMetadataPurposeV2::Admission => 0,
        AssignmentMetadataPurposeV2::FixedMetadataRetention => 1,
    };
    !std::mem::replace(&mut seen[slot], true)
}

// A and every J pay the initial source worker for fixed material.
// The successful inference payout is a separate bond-based entitlement.
pub(crate) fn fixed_service_provider_v2(
    a: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    worker: &misaka_palw_positive_contract::assignment::rows::AssignmentRoleRow,
) -> Option<(misaka_palw_positive_contract::identity::PrincipalId, Digest)> {
    use misaka_palw_positive_contract::assignment::{AssignmentRoleV2, rows::AssignmentRoleAuthorizationV2};
    if worker.assignment != a.id()
        || worker.role != AssignmentRoleV2::Worker
        || worker.bond != a.bundle.terms.worker
        || worker.retired
        || worker.authorization != AssignmentRoleAuthorizationV2::Initial
        || worker.key != a.worker_key
        || worker.origin != a.origin
        || worker.lease != a.reservation
        || worker.admission != a.admission_material
        || worker.bundle != a.bundle.id()
        || worker.funding.is_some()
    {
        return None;
    }
    Some((
        misaka_palw_positive_contract::identity::principal(&worker.key),
        Digest(kaspa_hashes::blake2b_512_address_payload(&worker.key).as_bytes()),
    ))
}

/// Common to the close census, live Case and cold restore. A separate payer
/// row is insufficient unless the actual role owns this lease and coin.
pub(crate) fn check_join_owner_v2(
    assignment: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    role: &misaka_palw_positive_contract::assignment::rows::AssignmentRoleRow,
    funds: &misaka_palw_positive_contract::assignment::rows::AssignmentProverFundingRow,
) -> Result<(), ContractError> {
    use misaka_palw_positive_contract::assignment::{
        AssignmentRoleV2,
        rows::{AssignmentRoleAuthorizationV2, AssignmentStatusV2},
    };
    let AssignmentRoleAuthorizationV2::Joined(join) = &role.authorization else {
        return Err(ContractError::Identity);
    };
    funds.validate_shape()?;
    join.check(&assignment.bundle, role.origin.accepted_daa)?;
    if role.assignment != assignment.id()
        || role.bundle != assignment.bundle.id()
        || role.role != AssignmentRoleV2::Prover
        || role.bond != join.prover
        || !assignment_tx_precedes_v2(assignment.origin, role.origin)
        || join.case.is_some_and(|(case, result)| assignment.status != (AssignmentStatusV2::Consumed { case, result }))
        || join.max_attempts > assignment.prover_consent.max_attempts.min(assignment.source_consent.budget.witness_attempts)
        || funds.liability_floor != funds.capital.remaining
        || funds.consent != *join
        || funds.payer_key != role.key
        || funds.payer_signature != role.signature
        || funds.funding_origin != role.origin
        || funds.reservation != role.lease
        || role.lease.origin != role.origin
        || funds.liability.origin != role.origin
        || role.admission.origin != role.origin
        || role.bond == assignment.bundle.terms.prover
        || funds.original_outpoint == role.bond
        || funds.last_settlement.is_some_and(|last| !assignment_tx_precedes_v2(role.origin, last.origin))
        || role.funding != Some(AcceptedMaterial { origin: role.origin, digest: join.id() })
    {
        return Err(ContractError::Identity);
    }
    Ok(())
}

#[cfg(test)]
mod join_tests {
    use super::*;
    #[test]
    fn join_relay_replay_checks_the_assignment_at_registration_not_the_latest_tip() {
        use misaka_palw_positive_contract::{assignment::rows::AssignmentStatusV2::*, rows::AcceptedOrigin};
        let at = |n| AcceptedOrigin {
            accepting_block: NativeHash64([1; 64]),
            carrier_block: NativeHash64([1; 64]),
            carrier_transaction: NativeHash64([n; 64]),
            accepted_tx_ordinal: u32::from(n),
            event_ordinal: 0,
            accepted_daa: 8,
            accepted_blue_score: 9,
        };
        let check = |last, status, end| valid_registration_prefix(at(1), last, status, at(3), end);
        assert!(check(at(1), Open, 9));
        assert!(check(at(2), Open, 9));
        for carrier_transaction in [at(1).carrier_transaction, at(3).carrier_transaction] {
            assert!(!check(AcceptedOrigin { carrier_transaction, ..at(2) }, Open, 9));
        }
        assert!(!check(at(0), Open, 9));
        assert!(!check(at(2), Open, 8));
        assert!(!check(at(3), Open, 9));
        assert!(!check(at(4), Open, 9));
        assert!(!check(at(2), Cancelled, 9));
        assert!(!check(at(2), ExpiredUnconsumed, 9));
        assert!(!check(AcceptedOrigin { accepting_block: NativeHash64([2; 64]), ..at(2) }, Open, 9));
    }

    #[test]
    fn retired_service_cannot_be_rebased_to_a_later_admission_or_another_branch() {
        use misaka_palw_positive_contract::rows::AcceptedOrigin;
        let at = |n: u8| AcceptedOrigin {
            accepting_block: NativeHash64([1; 64]),
            carrier_block: NativeHash64([1; 64]),
            carrier_transaction: NativeHash64([n; 64]),
            accepted_tx_ordinal: u32::from(n),
            event_ordinal: 0,
            accepted_daa: 8,
            accepted_blue_score: 9,
        };
        let paid = service_belongs_to_interval_v2;
        assert!(paid(at(1), at(1), at(3)));
        assert!(paid(at(1), at(2), at(3)));
        assert!(!paid(at(2), at(1), at(3)));
        assert!(!paid(at(1), at(2), at(2)));
        assert!(!paid(at(1), AcceptedOrigin { event_ordinal: 1, ..at(1) }, at(3)));
        assert!(!paid(at(1), at(2), AcceptedOrigin { event_ordinal: 1, ..at(2) }));
        assert!(!paid(at(1), AcceptedOrigin { carrier_transaction: at(1).carrier_transaction, ..at(2) }, at(3)));
        for carrier_transaction in [at(1).carrier_transaction, at(2).carrier_transaction] {
            assert!(!paid(at(1), at(2), AcceptedOrigin { carrier_transaction, ..at(3) }));
        }
        assert!(!paid(at(1), AcceptedOrigin { accepting_block: NativeHash64([2; 64]), ..at(2) }, at(3)));
    }

    #[test]
    fn first_units_preserve_their_fee_floor_even_at_the_numeric_limit() {
        assert_eq!(unpaid_first_source_v2(0, 0, 10, 0), Some(0));
        assert_eq!(unpaid_first_source_v2(10, 0, 10, 10), Some(10));
        assert_eq!(unpaid_first_source_v2(u64::MAX, 1, u64::MAX - 1, 2), Some(u64::MAX - 1));
        assert_eq!(unpaid_first_source_v2(10, 6, 4, 1), Some(4));
        for invalid in [(1, 2, 5, 1), (4, 4, 5, 1), (4, 2, 1, 1), (4, 2, 5, 0), (4, 2, 5, 3)] {
            assert_eq!(unpaid_first_source_v2(invalid.0, invalid.1, invalid.2, invalid.3), None);
        }
    }

    #[test]
    fn replacement_cannot_replenish_any_consumed_source_case_or_assignment_attempts() {
        for (a, s, c) in [(3, 7, 9), (7, 3, 9), (7, 9, 3)] {
            assert_eq!(remaining_assignment_attempts_v2(a, s, c, 2), Ok(1));
            assert_eq!(remaining_assignment_attempts_v2(a, s, c, 3), Err(ContractError::Budget));
            assert_eq!(remaining_assignment_attempts_v2(a, s, c, 4), Err(ContractError::Budget));
        }
    }
}

pub type AssignmentFundingLocksV2 = HashMap<TransactionOutpoint, (AssignmentFundingRow, Option<AssignmentSpendAuthorizationV2>)>;

type CaseLocks = HashMap<TransactionOutpoint, misaka_palw_positive_contract::rows::FundingRow>;
type JoinLocks = HashMap<TransactionOutpoint, misaka_palw_positive_contract::assignment::rows::AssignmentProverFundingRow>;

/// One selected-parent scan for all three funding purposes. Keep the actual
/// rows separate. No spending entitlement follows from finding an outpoint.
#[derive(Clone, Debug, Default)]
pub struct SelectedFundingV2 {
    pub assignment: AssignmentFundingLocksV2,
    pub positive_case: CaseLocks,
    pub assignment_prover: JoinLocks,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Through {
    Case,
    Join,
    All,
}

fn escrow_overlaps(state: &crate::palw_state_v2::PalwChainStateV2, owns: impl Fn(&TransactionOutpoint) -> bool) -> bool {
    state.funded_escrows_v1().values().any(|row| row.settled_by.is_none() && owns(&row.funding_outpoint))
}

pub(crate) fn foreign_funding_locks_v2(
    state: &crate::palw_state_v2::PalwChainStateV2,
    points: impl Iterator<Item = TransactionOutpoint> + Clone,
) -> bool {
    points.clone().any(|point| state.bond(&crate::palw_state_v2::PalwBondKeyV2(point)).is_some())
        || escrow_overlaps(state, |p| points.clone().any(|point| *p == point))
}

impl SelectedFundingV2 {
    pub fn read(state: &crate::palw_state_v2::PalwChainStateV2) -> Result<Self, AssignmentFundsErrorV2> {
        Self::scan(state, Through::All)
    }

    fn scan(state: &crate::palw_state_v2::PalwChainStateV2, through: Through) -> Result<Self, AssignmentFundsErrorV2> {
        let mut locks = Self::default();
        let mut spent = std::collections::HashSet::new();
        for row in Self::rows(state, through) {
            locks.record(row?, through, &mut spent, |point| {
                through == Through::All && state.bond(&crate::palw_state_v2::PalwBondKeyV2(point)).is_some()
            })?;
        }
        // Check all escrows once against the two sets we already own.
        // Retaining paid accounts must not multiply escrow scans.
        if (!spent.is_empty()
            || !locks.assignment.is_empty()
            || !locks.positive_case.is_empty()
            || !locks.assignment_prover.is_empty())
            && escrow_overlaps(state, |p| locks.contains_live(p) || spent.contains(p))
        {
            return Err(AssignmentFundsErrorV2::DuplicateLock);
        }
        Ok(locks)
    }

    // Cold reconciliation needs closed originals too. Stream the same rows
    // without making a second copy of every payer key and signature.
    fn rows(
        state: &crate::palw_state_v2::PalwChainStateV2,
        through: Through,
    ) -> impl Iterator<Item = Result<NativeRowBody, AssignmentFundsErrorV2>> + '_ {
        state.kernel_route_state_v1().into_iter().flat_map(move |route| {
            route
                .aux
                .range((KERNEL_AUX_TABLE, Vec::new())..)
                .take_while(|((table, _), _)| *table == KERNEL_AUX_TABLE)
                .map(move |((_, key), bytes)| Self::decode(route, key, bytes, through))
        })
    }

    fn decode(
        route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
        key: &[u8],
        bytes: &[u8],
        through: Through,
    ) -> Result<NativeRowBody, AssignmentFundsErrorV2> {
        let row = NativeRowValue::decode(key, bytes)?;
        if through != Through::Case
            && let NativeRowBody::AssignmentFunding(funds) = &row.body
            && !poster_floors_match_v2(funds)
        {
            return Err(AssignmentFundsErrorV2::Conservation);
        }
        // A current coin still belongs to its original op13, including
        // after retirement. Never relabel a detached account by whatever
        // bond happens to be active at the tip. Native admission and
        // restore separately authenticate the literal signatures.
        if through != Through::Case
            && let NativeRowBody::AssignmentProverFunding(funds) = &row.body
        {
            use misaka_palw_positive_contract::{assignment::AssignmentRoleV2, native::NativeRowKey};
            let read = |key: NativeRowKey| {
                let key = key.encode();
                let raw = route.aux.get(&(KERNEL_AUX_TABLE, key.clone())).ok_or(ContractError::Identity)?;
                NativeRowValue::decode(&key, raw).map(|value| value.body)
            };
            let assignment = funds.assignment;
            let NativeRowBody::Assignment(a) = read(NativeRowKey::Assignment(assignment))? else {
                return Err(AssignmentFundsErrorV2::Payer);
            };
            let NativeRowBody::AssignmentRole(role) =
                read(NativeRowKey::AssignmentRole { assignment, role: AssignmentRoleV2::Prover, bond: funds.consent.prover })?
            else {
                return Err(AssignmentFundsErrorV2::Payer);
            };
            check_join_owner_v2(&a, &role, funds)?;
        }
        Ok(row.body)
    }

    pub fn is_empty(&self) -> bool {
        self.assignment.is_empty() && self.positive_case.is_empty() && self.assignment_prover.is_empty()
    }

    /// An unowned fee input is not an Assignment mismatch. Conflicting
    /// purposes, missing live coins or a stale continuation always are.
    pub fn coin_mismatch_v2(&self, point: TransactionOutpoint, entry: Option<&UtxoEntry>) -> bool {
        match (self.assignment.get(&point), self.positive_case.get(&point), self.assignment_prover.get(&point)) {
            (None, None, None) => false,
            (Some((row, _)), None, None) => !entry.is_some_and(|e| poster_funding_coin_matches_v2(row, point, e)),
            (None, Some(row), None) => !entry.is_some_and(|e| case_funding_coin_matches_v2(row, point, e)),
            (None, None, Some(row)) => {
                let owner = kaspa_hashes::blake2b_512_address_payload(&row.payer_key).as_bytes();
                row.current_outpoint.map(native_assignment_outpoint_v2) != Some(point)
                    || !entry.is_some_and(|coin| {
                        row.remaining().is_ok_and(|amount| {
                            conditional::locked_coin(
                                coin,
                                point,
                                row.last_settlement.map_or(row.funding_origin, |s| s.origin),
                                amount,
                                &owner,
                            )
                        })
                    })
            }
            _ => true,
        }
    }

    pub fn contains_live(&self, point: &TransactionOutpoint) -> bool {
        self.assignment.contains_key(point) || self.positive_case.contains_key(point) || self.assignment_prover.contains_key(point)
    }

    fn record(
        &mut self,
        row: NativeRowBody,
        through: Through,
        spent: &mut std::collections::HashSet<TransactionOutpoint>,
        foreign: impl Fn(TransactionOutpoint) -> bool,
    ) -> Result<(), AssignmentFundsErrorV2> {
        match &row {
            NativeRowBody::AssignmentFunding(f) if through == Through::All => f.validate_shape()?,
            NativeRowBody::AssignmentProverFunding(f) if through != Through::Case => f.validate_shape()?,
            NativeRowBody::Funding(_) => {}
            _ => return Ok(()),
        }
        let current = if through == Through::All {
            let cursor = restore::funding_cursor(&row)?.ok_or(AssignmentFundsErrorV2::CurrentUtxo)?;
            // Retired originals still identify their owner's debits. They
            // must not shadow live coins, regardless of row order.
            if cursor.current != Some(cursor.original) {
                spent.try_reserve(1).map_err(|_| ContractError::Budget)?;
                if self.contains_live(&cursor.original) || foreign(cursor.original) || !spent.insert(cursor.original) {
                    return Err(AssignmentFundsErrorV2::DuplicateLock);
                }
            }
            cursor.current
        } else {
            match &row {
                NativeRowBody::AssignmentProverFunding(f) => f.current_outpoint,
                NativeRowBody::Funding(f) => f.current_outpoint,
                _ => return Ok(()),
            }
            .map(native_assignment_outpoint_v2)
        };
        let Some(point) = current else { return Ok(()) };
        if self.contains_live(&point) || spent.contains(&point) || foreign(point) {
            return Err(AssignmentFundsErrorV2::DuplicateLock);
        }
        match row {
            NativeRowBody::AssignmentFunding(f) => {
                self.assignment.insert(point, (f, None));
            }
            NativeRowBody::AssignmentProverFunding(f) => {
                self.assignment_prover.insert(point, f);
            }
            NativeRowBody::Funding(f) => {
                self.positive_case.insert(point, f);
            }
            _ => return Err(AssignmentFundsErrorV2::CurrentUtxo),
        }
        Ok(())
    }
}

#[cfg(test)]
fn partial_assignment_cursor() -> AssignmentFundingRow {
    let (mut row, ..) = tentative_tests::fixture(&[2; PUBKEY_BYTES]);
    let mut payment = row.reservation;
    payment.origin.carrier_transaction = NativeHash64([13; 64]);
    payment.origin.accepted_tx_ordinal += 1;
    row.last_settlement = Some(payment);
    row.current_outpoint = Some(NativeOutpoint { transaction: payment.origin.carrier_transaction, index: 1 });
    row.fee.remaining -= 5;
    row.fee.paid += 5;
    row.earned_service_due = 0;
    row
}

#[test]
fn selected_locks_reject_spent_original_reuse_in_either_order() {
    let (fresh, ..) = tentative_tests::fixture(&[2; PUBKEY_BYTES]);
    let paid = partial_assignment_cursor();
    let first = native_assignment_outpoint_v2(fresh.original_outpoint);
    let next = native_assignment_outpoint_v2(paid.current_outpoint.unwrap());
    let scan = |rows: &[&AssignmentFundingRow], other| {
        let mut locks = SelectedFundingV2::default();
        let mut spent = std::collections::HashSet::new();
        for &row in rows {
            locks.record(NativeRowBody::AssignmentFunding(row.clone()), Through::All, &mut spent, |p| Some(p) == other)?;
        }
        Ok::<_, AssignmentFundsErrorV2>(locks)
    };
    let locks = scan(&[&paid], None).unwrap();
    assert!(!locks.contains_live(&first));
    assert!(locks.contains_live(&next));
    for rows in [[&paid, &fresh], [&fresh, &paid], [&paid, &paid]] {
        assert_eq!(scan(&rows, None).err(), Some(AssignmentFundsErrorV2::DuplicateLock));
    }
    for other in [first, next] {
        assert_eq!(scan(&[&paid], Some(other)).err(), Some(AssignmentFundsErrorV2::DuplicateLock));
    }
    let mut backdated = paid;
    backdated.last_settlement.as_mut().unwrap().origin.accepted_tx_ordinal = backdated.funding_origin.accepted_tx_ordinal;
    assert_eq!(scan(&[&backdated], None).err(), Some(AssignmentFundsErrorV2::CurrentUtxo));
}

#[test]
fn selected_assignment_cursor_cannot_shadow_an_escrow_or_an_earlier_lock() {
    let (row, ..) = tentative_tests::fixture(&[2; PUBKEY_BYTES]);
    let p = native_assignment_outpoint_v2(row.original_outpoint);
    let mut locked = SelectedFundingV2::default();
    let mut spent = std::collections::HashSet::new();
    let item = || NativeRowBody::AssignmentFunding(row.clone());
    locked.record(item(), Through::Join, &mut spent, |_| panic!()).unwrap();
    assert!(locked.assignment.is_empty());
    assert_eq!(locked.record(item(), Through::All, &mut spent, |point| point == p), Err(AssignmentFundsErrorV2::DuplicateLock));
    assert!(locked.assignment.is_empty());
    locked.record(item(), Through::All, &mut spent, |_| false).unwrap();
    assert_eq!(locked.record(item(), Through::All, &mut spent, |_| false), Err(AssignmentFundsErrorV2::DuplicateLock));
    let (source, auth) = locked.assignment.get(&p).unwrap();
    assert_eq!(source, &row);
    assert!(auth.is_none());
}

// Preserve the narrower historical readers, including their original scope
// of collision checks. A complete spend decision always uses all purposes.
pub fn assignment_prover_funding_locks_v2(
    state: &crate::palw_state_v2::PalwChainStateV2,
) -> Result<JoinLocks, AssignmentFundsErrorV2> {
    Ok(SelectedFundingV2::scan(state, Through::Join)?.assignment_prover)
}

pub fn positive_case_funding_locks_v2(state: &crate::palw_state_v2::PalwChainStateV2) -> Result<CaseLocks, AssignmentFundsErrorV2> {
    Ok(SelectedFundingV2::scan(state, Through::Case)?.positive_case)
}

pub fn assignment_funding_locks_v2(
    state: &crate::palw_state_v2::PalwChainStateV2,
) -> Result<AssignmentFundingLocksV2, AssignmentFundsErrorV2> {
    Ok(SelectedFundingV2::read(state)?.assignment)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignmentFundsErrorV2 {
    Contract(ContractError),
    Payer,
    Expired,
    Output,
    CurrentUtxo,
    Conservation,
    DuplicateLock,
    Input,
    Payload,
    Due,
    ProtectedFloor,
    NoMovement,
    Schedule,
    PhysicalProfile,
}

/// Full purpose-specific price preimage, committed by the adopted Assignment
/// policy. Values are sompi per named unit; no preset supplies any value. A
/// private activation must explicitly bind a complete finite schedule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct AssignmentFeeScheduleV2 {
    pub version: u16,
    pub revision: u16,
    pub admission: u64,
    pub per_signature: u64,
    pub per_admission_byte: u64,
    pub per_retained_byte_daa: u64,
    pub per_replay_byte: u64,
    pub per_utxo_write: u64,
    pub capital_per_retained_byte: u64,
}
impl AssignmentFeeScheduleV2 {
    pub fn id(&self) -> Digest {
        hash(b"misaka/positive/assignment-fee-schedule/v2/r1", self)
    }
    pub fn reserve_id(&self) -> Digest {
        hash(b"misaka/positive/assignment-capital-schedule/v2/r1", self)
    }
    pub fn validate(&self) -> Result<(), AssignmentFundsErrorV2> {
        if self.version != 2
            || self.revision != 1
            || [
                self.admission,
                self.per_signature,
                self.per_admission_byte,
                self.per_retained_byte_daa,
                self.per_replay_byte,
                self.per_utxo_write,
                self.capital_per_retained_byte,
            ]
            .into_iter()
            .any(|value| value == 0 || value == u64::MAX)
        {
            return Err(AssignmentFundsErrorV2::Schedule);
        }
        Ok(())
    }
}

/// Physical envelope preimage, distinct from its actual finite native leases.
/// These ceilings never create supply. The native owner must reserve matching
/// real RAM/history/replay/UTXO capacity at the exclusive current prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct AssignmentPhysicalProfileV2 {
    pub version: u16,
    pub revision: u16,
    pub max_admission_bytes: u64,
    pub max_retained_bytes: u64,
    pub max_replay_bytes: u64,
    pub max_heap_bytes: u64,
    pub max_utxo_writes: u64,
    pub max_signatures: u64,
    pub max_retention_daa: u64,
}
impl AssignmentPhysicalProfileV2 {
    pub fn id(&self) -> Digest {
        hash(b"misaka/positive/assignment-physical-profile/v2/r1", self)
    }
    pub fn validate(&self) -> Result<(), AssignmentFundsErrorV2> {
        if self.version != 2
            || self.revision != 1
            || [
                self.max_admission_bytes,
                self.max_retained_bytes,
                self.max_replay_bytes,
                self.max_heap_bytes,
                self.max_utxo_writes,
                self.max_signatures,
                self.max_retention_daa,
            ]
            .into_iter()
            .any(|value| value == 0 || value == u64::MAX)
        {
            return Err(AssignmentFundsErrorV2::PhysicalProfile);
        }
        Ok(())
    }
}

/// Actual canonical byte/work counts supplied by the native derivation owner,
/// never copied from a peer quote or obtained from payer caps. Retained bytes
/// include all initial and possible bounded role/journal rows; replay includes
/// the full bounded canonical history. No pre-Case source/prover service exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct AssignmentPhysicalUsageV2 {
    pub admission_bytes: u64,
    pub retained_bytes: u64,
    pub replay_bytes: u64,
    pub heap_bytes: u64,
    pub utxo_writes: u64,
    pub signatures: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct AssignmentMoneyQuoteV2 {
    pub fee: u64,
    pub capital: u64,
    pub usage: AssignmentPhysicalUsageV2,
    pub retention_daa: u64,
    pub fee_schedule: Digest,
    pub reserve_schedule: Digest,
    pub physical_profile: Digest,
}
impl AssignmentMoneyQuoteV2 {
    pub fn id(&self) -> Digest {
        hash(b"misaka/positive/assignment-money-quote/v2/r1", self)
    }
}

/// Deterministic finite A-purpose quote, independently derived before any
/// funding output qualifies. Full preimages must match the accepted policy.
pub fn quote_assignment_money_v2(
    policy: &AssignmentPolicyV2,
    terms: &AssignmentTermsV2,
    schedule: &AssignmentFeeScheduleV2,
    physical: &AssignmentPhysicalProfileV2,
    usage: AssignmentPhysicalUsageV2,
    now: u64,
) -> Result<AssignmentMoneyQuoteV2, AssignmentFundsErrorV2> {
    policy.check_terms(terms, now)?;
    schedule.validate()?;
    physical.validate()?;
    if schedule.id() != policy.assignment_fee_schedule
        || schedule.reserve_id() != policy.reserve_schedule
        || physical.id() != policy.physical_service_profile
        || schedule.reserve_id() != terms.reserve_schedule
    {
        return Err(AssignmentFundsErrorV2::Schedule);
    }
    // The signed quote must survive movement of the accepting block. Both
    // admission-window constraints imply an immutable earliest eligible DAA.
    // Quote its maximum retained interval; `now` only checks current eligibility.
    // DAA starts at zero, so a lower bound before genesis contributes zero.
    // This reserves a ceiling and is never an earned retention-service receipt.
    let lower_bound = |deadline: u64, window: u64| deadline.checked_sub(window).unwrap_or_default();
    let earliest_admission = lower_bound(terms.accept_before_daa, policy.accept_window_daa)
        .max(lower_bound(terms.reserve_until_daa, policy.retention_window_daa));
    let retention_daa = terms.reserve_until_daa.checked_sub(earliest_admission).ok_or(AssignmentFundsErrorV2::Expired)?;
    if usage.admission_bytes == 0
        || usage.retained_bytes == 0
        || usage.replay_bytes == 0
        || usage.heap_bytes == 0
        || usage.utxo_writes == 0
        || usage.signatures < 3
        || retention_daa == 0
        || usage.admission_bytes > physical.max_admission_bytes
        || usage.retained_bytes > physical.max_retained_bytes.min(policy.max_retained_bytes)
        || usage.replay_bytes > physical.max_replay_bytes.min(policy.max_replay_bytes)
        || usage.heap_bytes > physical.max_heap_bytes.min(policy.max_heap_bytes)
        || usage.utxo_writes > physical.max_utxo_writes
        || usage.signatures > physical.max_signatures
        || retention_daa > physical.max_retention_daa
    {
        return Err(AssignmentFundsErrorV2::PhysicalProfile);
    }
    let mul = |a: u64, b: u64| a.checked_mul(b).ok_or(AssignmentFundsErrorV2::Conservation);
    let fee =
        crate::palw_state_v2::assignment_fixed_fees(schedule, &usage, retention_daa).ok_or(AssignmentFundsErrorV2::Conservation)?;
    let capital = mul(usage.retained_bytes, schedule.capital_per_retained_byte)?;
    if fee > terms.max_assignment_fee
        || capital > terms.max_assignment_capital
        || add([fee, capital, terms.worker_reward])? > terms.max_assignment_locked
    {
        return Err(AssignmentFundsErrorV2::Contract(ContractError::Budget));
    }
    Ok(AssignmentMoneyQuoteV2 {
        fee,
        capital,
        usage,
        retention_daa,
        fee_schedule: schedule.id(),
        reserve_schedule: schedule.reserve_id(),
        physical_profile: physical.id(),
    })
}
/// Price the literal op8 and the bounded state and history it may occupy.
/// Policy ceilings are stable over the signed intake window. The actual
/// Open extent and simultaneous allocations must also fit at the native writer.
pub fn quote_native_assignment_open_v2(
    policy: &AssignmentPolicyV2,
    terms: &AssignmentTermsV2,
    schedule: &AssignmentFeeScheduleV2,
    physical: &AssignmentPhysicalProfileV2,
    native_body: &[u8],
    now: u64,
) -> Result<(AssignmentMoneyQuoteV2, u64), AssignmentFundsErrorV2> {
    use crate::palw_positive_court_v2::coordinator::assignment_body::{AssignmentBodyLimitsV2, scan_assignment_body_v2};

    let limits = AssignmentBodyLimitsV2::from_policy(policy).map_err(|_| AssignmentFundsErrorV2::PhysicalProfile)?;
    let body = scan_assignment_body_v2(native_body, limits).map_err(|_| AssignmentFundsErrorV2::Payload)?;
    if body.kind != 8 {
        return Err(AssignmentFundsErrorV2::Payload);
    }
    let usage = native_assignment_open_usage_v2(policy, physical, body)?;
    let money = quote_assignment_money_v2(policy, terms, schedule, physical, usage, now)?;
    Ok((money, body.heap))
}

/// Local storage preflight, never a signed quote or a new right to
/// charge a payer. The ordinary row set already includes possible J rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssignmentHistoryAllocationV2 {
    pub journal_bytes: u64,
    pub ordinary_retained_bytes: u64,
    pub ordinary_replay_bytes: u64,
}

#[derive(Clone, Copy)]
struct HistoryCapacity {
    rows: u64,
    history: u64,
    retained: u64,
    replay: u64,
}

impl HistoryCapacity {
    fn allocate(self, first: u64, dedicated: (u64, u64)) -> Option<AssignmentHistoryAllocationV2> {
        let retained = self.retained.checked_sub(self.rows)?.checked_sub(dedicated.0)?;
        let replay = self.replay.checked_sub(dedicated.1)?;
        let journal_bytes = self.history.min(retained).min(replay / 2);
        if first == 0 || first > journal_bytes {
            return None;
        }
        Some(AssignmentHistoryAllocationV2 {
            journal_bytes,
            ordinary_retained_bytes: self.rows.checked_add(journal_bytes)?,
            ordinary_replay_bytes: journal_bytes.checked_mul(2)?,
        })
    }
}

/// Size an Open BEFORE its ordinary journal takes the remaining space.
/// Never apply the resulting smaller allowance retroactively to a retained
/// Open. The replay and storage ceilings are independent.
pub(crate) fn assignment_history_allocation_v2(
    policy: &AssignmentPolicyV2,
    physical: &AssignmentPhysicalProfileV2,
    first: u64,
    dedicated: (u64, u64),
) -> Option<AssignmentHistoryAllocationV2> {
    use misaka_palw_positive_contract::{
        assignment::journal::ASSIGNMENT_JOURNAL_HEADER_BYTES_V2,
        rows::{MAX_NATIVE_KEY_BYTES, MAX_NATIVE_ROW_BYTES},
    };
    let roles = u64::from(policy.max_role_candidates);
    let joins = roles.checked_sub(3)?.min(u64::from(policy.max_prover_joins));
    let frames = u64::from(policy.max_history_frames);
    let row_bytes = (MAX_NATIVE_KEY_BYTES + MAX_NATIVE_ROW_BYTES) as u64;
    let maximum_frame = policy.max_frame_bytes.checked_add(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64)?;
    if first > maximum_frame {
        return None;
    }
    // Assignment, nonce, Use, A, head, roles, J and frame rows.
    HistoryCapacity {
        rows: row_bytes.checked_mul(5 + roles + joins + frames)?,
        history: policy.max_history_bytes.min(frames.checked_mul(maximum_frame)?),
        retained: policy.max_retained_bytes.min(physical.max_retained_bytes),
        replay: policy.max_replay_bytes.min(physical.max_replay_bytes),
    }
    .allocate(first, dedicated)
}

#[cfg(test)]
mod assignment_history_capacity_tests {
    use super::HistoryCapacity;

    #[test]
    fn dedicated_assignment_storage_precedes_ordinary_history_and_preserves_both_reads() {
        let cap = HistoryCapacity { rows: 80, history: 1000, retained: 170, replay: 180 };
        let old = cap.allocate(40, (0, 0)).unwrap();
        assert_eq!((old.journal_bytes, old.ordinary_retained_bytes, old.ordinary_replay_bytes), (90, 170, 180));
        let prepared = cap.allocate(40, (50, 100)).unwrap();
        assert_eq!((prepared.journal_bytes, prepared.ordinary_retained_bytes, prepared.ordinary_replay_bytes), (40, 120, 80));
        for reserved in [(51, 100), (50, 101), (u64::MAX, 0), (0, u64::MAX)] {
            assert!(cap.allocate(40, reserved).is_none());
        }
        assert!(cap.allocate(41, (50, 100)).is_none());
        assert_eq!(cap.allocate(40, (0, 0)), Some(old));
    }
}

fn native_assignment_open_usage_v2(
    policy: &AssignmentPolicyV2,
    physical: &AssignmentPhysicalProfileV2,
    body: crate::palw_positive_court_v2::coordinator::assignment_body::AssignmentBodySummaryV2,
) -> Result<AssignmentPhysicalUsageV2, AssignmentFundsErrorV2> {
    use misaka_palw_positive_contract::assignment::journal::ASSIGNMENT_JOURNAL_HEADER_BYTES_V2;
    let cap = AssignmentFundsErrorV2::PhysicalProfile;
    let first = body
        .canonical_bytes
        .checked_add(ASSIGNMENT_CONTROL_OVERHEAD_BYTES_V2 as u64)
        .and_then(|n| n.checked_add(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64))
        .ok_or(cap)?;
    // r1 has no separately signed reservation. Preserve its exact quote.
    let allocation = assignment_history_allocation_v2(policy, physical, first, (0, 0)).ok_or(cap)?;
    let heap_bytes = policy.max_heap_bytes.min(physical.max_heap_bytes);
    if body.heap > heap_bytes {
        return Err(cap);
    }
    Ok(AssignmentPhysicalUsageV2 {
        admission_bytes: body.canonical_bytes,
        retained_bytes: allocation.ordinary_retained_bytes,
        replay_bytes: allocation.ordinary_replay_bytes,
        heap_bytes,
        // A owns one protected output. Ordinary carrier inputs/outputs and
        // script costs are accounted for by the enclosing UTXO validator.
        utxo_writes: 1,
        signatures: body.signatures,
    })
}

impl From<ContractError> for AssignmentFundsErrorV2 {
    fn from(error: ContractError) -> Self {
        Self::Contract(error)
    }
}

pub fn native_assignment_outpoint_v2(point: NativeOutpoint) -> TransactionOutpoint {
    TransactionOutpoint::new(Hash64::from_bytes(point.transaction.0), point.index)
}

/// Match the live poster coin before reading worker history or authorizing
/// an ordinary refund. Continuations were created by the last payment.
pub fn poster_funding_coin_matches_v2(row: &AssignmentFundingRow, current: TransactionOutpoint, entry: &UtxoEntry) -> bool {
    row.current_outpoint.map(native_assignment_outpoint_v2) == Some(current)
        && row.remaining().is_ok_and(|amount| {
            conditional::locked_coin(
                entry,
                current,
                row.last_settlement.map_or(row.funding_origin, |s| s.origin),
                amount,
                &row.authorization.refund_payload.0,
            )
        })
}
// Open reserves both legs in full. Each debit can lower either floor
// only by the amount actually removed from that leg. Shape validation
// supplies the converse bound. Earned fees have their own receipt history.
pub(crate) fn poster_floors_match_v2(funds: &AssignmentFundingRow) -> bool {
    funds.worker_reserve == funds.worker.remaining && funds.liability_floor == funds.capital.remaining
}

pub(crate) fn point(point: TransactionOutpoint) -> NativeOutpoint {
    NativeOutpoint { transaction: NativeHash64(point.transaction_id.as_bytes()), index: point.index }
}
fn add(values: impl IntoIterator<Item = u64>) -> Result<u64, AssignmentFundsErrorV2> {
    values.into_iter().try_fold(0u64, |a, b| a.checked_add(b)).ok_or(AssignmentFundsErrorV2::Conservation)
}
fn payload(output: &crate::tx::TransactionOutput) -> Option<Digest> {
    crate::mldsa87_primitives::p2pkh_mldsa87_payload(&output.script_public_key).map(|p| Digest(p.as_bytes()))
}

/// Exact actual-output facts. Possession is not an admission capability: the
/// native writer must still own the accepted-prefix generation, verify roles,
/// policy/quote and capacity, reject existing locks, and journal atomically.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssignmentFundingOutputV2 {
    outpoint: NativeOutpoint,
    amount: u64,
    worker: u64,
    fee: u64,
    capital: u64,
    surplus: u64,
}
impl AssignmentFundingOutputV2 {
    pub fn outpoint(&self) -> NativeOutpoint {
        self.outpoint
    }
    pub fn amount(&self) -> u64 {
        self.amount
    }
    pub fn initial_legs(&self) -> [BalanceLeg; 4] {
        [self.worker, self.fee, self.capital, self.surplus].map(|amount| BalanceLeg {
            initial: amount,
            paid: 0,
            refunded: 0,
            burned: 0,
            remaining: amount,
        })
    }

    /// Initial A account from the already qualified actual output. Its
    /// accepted-prefix writer owns uniqueness, publication and the journal.
    pub(crate) fn initial_account_v2(
        &self,
        row: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
        payer_key: [u8; PUBKEY_BYTES],
        payer_signature: [u8; misaka_palw_positive_contract::identity::SIGNATURE_BYTES],
    ) -> Result<AssignmentFundingRow, AssignmentFundsErrorV2> {
        let [worker, fee, capital, surplus] = self.initial_legs();
        let account = AssignmentFundingRow {
            assignment: row.id(),
            authorization: row.bundle.funding,
            payer_key,
            payer_signature,
            funding_origin: row.origin,
            original_outpoint: self.outpoint,
            current_outpoint: Some(self.outpoint),
            initial_locked: self.amount,
            worker,
            fee,
            capital,
            surplus,
            worker_reserve: worker.remaining,
            earned_service_due: 0,
            liability_floor: capital.remaining,
            reservation: row.reservation,
            liability: row.liability,
            last_settlement: None,
        };
        account.validate_shape()?;
        Ok(account)
    }
}

/// Check the signed payer and actual composed output before pricing capacity.
/// The returned outpoint is only a lookup key for the shared lock check.
pub(crate) fn check_assignment_funding_carriage_v2(
    bundle: &AssignmentAdmissionBundleV2,
    transaction: &Transaction,
    payer_key: &[u8; PUBKEY_BYTES],
    current_entry: Option<&UtxoEntry>,
    now: u64,
) -> Result<(NativeOutpoint, u64), AssignmentFundsErrorV2> {
    let (outpoint, amount) = check_assignment_funding_literal_v2(bundle, transaction, payer_key, now)?;
    let output = &transaction.outputs[outpoint.index as usize];
    let entry = current_entry.ok_or(AssignmentFundsErrorV2::CurrentUtxo)?;
    if entry.amount != output.value || entry.script_public_key != output.script_public_key || entry.is_coinbase {
        return Err(AssignmentFundsErrorV2::CurrentUtxo);
    }
    Ok((outpoint, amount))
}

fn check_assignment_funding_literal_v2(
    bundle: &AssignmentAdmissionBundleV2,
    transaction: &Transaction,
    payer_key: &[u8; PUBKEY_BYTES],
    now: u64,
) -> Result<(NativeOutpoint, u64), AssignmentFundsErrorV2> {
    bundle.validate_shape()?;
    if principal(payer_key) != bundle.terms.payer
        || Digest(kaspa_hashes::blake2b_512_address_payload(payer_key).as_bytes()) != bundle.terms.refund_payload
    {
        return Err(AssignmentFundsErrorV2::Payer);
    }
    if now >= bundle.funding.admission_expiry || now >= bundle.terms.accept_before_daa {
        return Err(AssignmentFundsErrorV2::Expired);
    }
    let output = transaction.outputs.get(bundle.funding.funding_output_index as usize).ok_or(AssignmentFundsErrorV2::Output)?;
    if payload(output) != Some(bundle.terms.refund_payload) {
        return Err(AssignmentFundsErrorV2::Output);
    }
    if output.value < bundle.terms.worker_reward
        || output.value > bundle.funding.max_locked
        || output.value > bundle.terms.max_assignment_locked
    {
        return Err(AssignmentFundsErrorV2::Contract(ContractError::Budget));
    }
    Ok((point(TransactionOutpoint::new(transaction.id(), bundle.funding.funding_output_index)), output.value))
}

pub(crate) fn check_archived_assignment_funding_v2(
    bundle: &AssignmentAdmissionBundleV2,
    funding: &AssignmentFundingRow,
    transaction: &Transaction,
    money: &AssignmentMoneyQuoteV2,
) -> Result<(), AssignmentFundsErrorV2> {
    funding.validate_shape()?;
    if !transaction.id_is_current()
        || transaction.is_coinbase()
        || funding.authorization != bundle.funding
        || money.id() != bundle.quote
    {
        return Err(AssignmentFundsErrorV2::Input);
    }
    let (outpoint, amount) =
        check_assignment_funding_literal_v2(bundle, transaction, &funding.payer_key, funding.funding_origin.accepted_daa)?;
    let split = split_assignment_funding_v2(bundle, outpoint, amount, money.fee, money.capital)?;
    if split.outpoint() != funding.original_outpoint
        || split.amount() != funding.initial_locked
        || split.initial_legs().map(|leg| leg.initial)
            != [funding.worker.initial, funding.fee.initial, funding.capital.initial, funding.surplus.initial]
    {
        return Err(AssignmentFundsErrorV2::Conservation);
    }
    Ok(())
}

fn split_assignment_funding_v2(
    bundle: &AssignmentAdmissionBundleV2,
    outpoint: NativeOutpoint,
    amount: u64,
    required_fee: u64,
    required_capital: u64,
) -> Result<AssignmentFundingOutputV2, AssignmentFundsErrorV2> {
    bundle.check_quoted_amounts(required_fee, required_capital, amount).map_err(AssignmentFundsErrorV2::Contract)?;
    let allocated = add([bundle.terms.worker_reward, required_fee, required_capital])?;
    let surplus = amount.checked_sub(allocated).ok_or(AssignmentFundsErrorV2::Conservation)?;
    Ok(AssignmentFundingOutputV2 {
        outpoint,
        amount,
        worker: bundle.terms.worker_reward,
        fee: required_fee,
        capital: required_capital,
        surplus,
    })
}

/// Exact initial F/R contract match. Native must derive the funding
/// outpoint and amount from the actual carrier and current UTXO, authenticate
/// the pending R archive, and reserve current-slot custody before binding.
pub fn check_initial_assignment_relay_target_v2(
    terms: &misaka_palw_positive_contract::assignment::funding_relay::FundingRelayTermsV2,
    bundle: &AssignmentAdmissionBundleV2,
    funding: NativeOutpoint,
    amount: u64,
    now: u64,
) -> Result<(), ContractError> {
    use misaka_palw_positive_contract::assignment::funding_relay::{RelayFundingPurposeV2, RelayTargetV2};
    terms.validate_shape()?;
    bundle.validate_shape()?;
    if now >= terms.funding_admission_before_daa || now >= bundle.funding.admission_expiry || now >= bundle.terms.accept_before_daa {
        return Err(ContractError::Range);
    }
    let target = RelayTargetV2::InitialAssignment { bundle: bundle.id(), poster_nonce: bundle.terms.poster_nonce };
    if terms.funding_purpose != RelayFundingPurposeV2::PosterA
        || terms.target != target
        || terms.assignment != bundle.terms.id()
        || terms.contract_network != bundle.terms.network
        || terms.contract_ruleset != bundle.terms.ruleset
        || terms.contract_anchor != bundle.terms.branch_anchor
        || terms.payer_bond != bundle.terms.poster
        || terms.payer != bundle.terms.payer
        || terms.refund_payload != bundle.terms.refund_payload
        || terms.funding_outpoint != funding
        || funding.index != bundle.funding.funding_output_index
        || terms.expected_amount != amount
    {
        return Err(ContractError::Identity);
    }
    Ok(())
}

fn valid_registration_prefix(
    open: misaka_palw_positive_contract::rows::AcceptedOrigin,
    latest: misaka_palw_positive_contract::rows::AcceptedOrigin,
    status: misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2,
    registration: misaka_palw_positive_contract::rows::AcceptedOrigin,
    register_before: u64,
) -> bool {
    use misaka_palw_positive_contract::assignment::rows::AssignmentStatusV2;
    matches!(status, AssignmentStatusV2::Open | AssignmentStatusV2::Consumed { .. })
        && (open == latest || assignment_tx_precedes_v2(open, latest))
        && open.carrier_transaction != registration.carrier_transaction
        && assignment_tx_precedes_v2(latest, registration)
        && registration.accepted_daa < register_before
}

/// Inspect an existing J registration against the actual selected prefix
/// immediately before R. The archive authenticates the contract material,
/// payer bond and signatures at that point. F must still match the complete
/// consent (including its Case), remaining work and current eligibility.
pub fn check_join_relay_registration_assignment_v2(
    terms: &misaka_palw_positive_contract::assignment::funding_relay::FundingRelayTermsV2,
    assignment: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    origin: misaka_palw_positive_contract::rows::AcceptedOrigin,
    payer_key: &[u8; PUBKEY_BYTES],
) -> Result<(), ContractError> {
    use misaka_palw_positive_contract::assignment::funding_relay::{RelayFundingPurposeV2, RelayTargetV2};
    terms.validate_shape()?;
    assignment.validate_shape()?;
    let RelayTargetV2::InitialProver { prover, .. } = terms.target else {
        return Err(ContractError::Identity);
    };
    let t = &assignment.bundle.terms;
    if terms.funding_purpose != RelayFundingPurposeV2::ProverJoin
        || terms.assignment != assignment.id()
        || terms.contract_network != t.network
        || terms.contract_ruleset != t.ruleset
        || terms.contract_anchor != t.branch_anchor
        || terms.payer_bond != prover
        || prover == t.prover
        || terms.payer != principal(payer_key)
        || terms.refund_payload.0 != kaspa_hashes::blake2b_512_address_payload(payer_key).as_bytes()
    {
        return Err(ContractError::Identity);
    }
    if !valid_registration_prefix(assignment.origin, assignment.last_event, assignment.status, origin, terms.register_before_daa) {
        return Err(ContractError::Range);
    }
    Ok(())
}

/// The rollback tail cannot also cover a refund. A structural reader without
/// the original policy can only enforce a nonempty window after retention.
/// Actual payment and full replay must supply the original exclusive end.
pub(crate) fn relay_covers_refund_v2(custody_until: u64, rollback_margin: u64, refund_at: u64, refund_before: Option<u64>) -> bool {
    let Some(cutoff) = custody_until.checked_sub(rollback_margin) else { return false };
    cutoff > refund_at && refund_before.is_none_or(|end| end > refund_at && cutoff >= end)
}

/// Checks the already accepted contract at the Case relay's own prefix.
pub fn check_case_relay_registration_assignment_v2(
    terms: &misaka_palw_positive_contract::assignment::funding_relay::FundingRelayTermsV2,
    assignment: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    origin: misaka_palw_positive_contract::rows::AcceptedOrigin,
) -> Result<(), ContractError> {
    use misaka_palw_positive_contract::assignment::{
        funding_relay::{RelayFundingPurposeV2, RelayTargetV2},
        rows::AssignmentStatusV2,
    };
    terms.validate_shape()?;
    assignment.validate_shape()?;
    let bundle = &assignment.bundle;
    let bounds = bundle.future_case;
    if assignment.status != AssignmentStatusV2::Open
        || !valid_registration_prefix(assignment.origin, assignment.last_event, assignment.status, origin, terms.register_before_daa)
        || terms.funding_admission_before_daa > bounds.case_admission_before_daa
    {
        return Err(ContractError::Range);
    }
    if terms.funding_purpose != RelayFundingPurposeV2::CaseC
        || !matches!(terms.target, RelayTargetV2::InitialCase { .. })
        || terms.assignment != assignment.id()
        || terms.contract_network != bundle.terms.network
        || terms.contract_ruleset != bundle.terms.ruleset
        || terms.contract_anchor != bundle.terms.branch_anchor
        || terms.payer_bond != bundle.terms.poster
        || terms.payer != bounds.payer
        || terms.refund_payload != bounds.refund_payload
    {
        return Err(ContractError::Identity);
    }
    if terms.expected_amount > bounds.max_case_locked {
        return Err(ContractError::Budget);
    }
    Ok(())
}

/// The first partial spends F itself. Subsequent partials each consume
/// a different transaction. Changing an output index cannot make the
/// registration carrier a spend, or make a spend its own predecessor.
pub(crate) fn check_rotation_carriers_v2(
    terms: &misaka_palw_positive_contract::assignment::funding_relay::FundingRelayTermsV2,
    registration: misaka_palw_positive_contract::rows::AcceptedOrigin,
) -> Result<(), ContractError> {
    use misaka_palw_positive_contract::assignment::funding_relay::RelayTargetV2;
    let RelayTargetV2::Continuation { original_funding, predecessor, parent_spend, .. } = terms.target else {
        return Err(ContractError::Identity);
    };
    if (original_funding.transaction == predecessor.transaction && original_funding != predecessor)
        || [original_funding.transaction, predecessor.transaction].contains(&parent_spend)
        || [original_funding.transaction, predecessor.transaction, parent_spend].contains(&registration.carrier_transaction)
    {
        return Err(ContractError::Identity);
    }
    Ok(())
}

/// Reopen both halves of the current R at the precise R2 registration
/// prefix. A later binding or a still-pending pair is not custody here.
/// The caller independently checks the live account and successor terms.
pub fn check_predecessor_package_v2(
    next: &misaka_palw_positive_contract::assignment::funding_relay::FundingRelayTermsV2,
    previous: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayAuthorizationRowV2,
    custody: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayCustodyRowV2,
    key: &[u8; PUBKEY_BYTES],
    at: misaka_palw_positive_contract::rows::AcceptedOrigin,
    balance: u64,
) -> Result<(), ContractError> {
    use misaka_palw_positive_contract::assignment::funding_relay::RelayTargetV2;
    let RelayTargetV2::Continuation { original_funding, predecessor, original_contract, .. } = next.target else {
        return Err(ContractError::Identity);
    };
    custody.check_pair(previous)?;
    if previous.terms.funding_outpoint != predecessor
        || previous.terms.funding_purpose != next.funding_purpose
        || previous.terms.assignment != next.assignment
        || previous.terms.payer != next.payer
        || previous.terms.payer_bond != next.payer_bond
        || previous.terms.refund_payload != next.refund_payload
        || previous.terms.contract_network != next.contract_network
        || previous.terms.contract_ruleset != next.contract_ruleset
        || previous.terms.contract_anchor != next.contract_anchor
        || &previous.payer_key != key
        || previous.terms.expected_amount != balance
        || next.expected_amount >= balance
        || custody
            .binding
            .is_none_or(|b| b.origin != at || b.original_funding != original_funding || b.original_contract != original_contract)
    {
        return Err(ContractError::Identity);
    }
    Ok(())
}

/// The output after the last payee must still exist at the current
/// prefix. This comparison alone does not establish an A or C obligation.
pub fn matches_funding_continuation_v2(
    outputs: &[crate::tx::TransactionOutput],
    index: u32,
    expected: u64,
    current: Option<&crate::tx::UtxoEntry>,
) -> bool {
    index != 0
        && expected != 0
        && current.is_some_and(|entry| {
            !entry.is_coinbase
                && entry.amount == expected
                && outputs
                    .get(index as usize)
                    .is_some_and(|output| output.value == expected && output.script_public_key == entry.script_public_key)
        })
}

pub fn case_cursor_value_v2(funding: &misaka_palw_positive_contract::rows::FundingRow) -> Result<u64, ContractError> {
    [funding.fee.remaining, funding.capital.remaining, funding.surplus.remaining]
        .into_iter()
        .try_fold(0u64, u64::checked_add)
        .ok_or(ContractError::Budget)
}

/// The provider read and local preflight must refer to the same live
/// Case output. Only a subsequent history replay can qualify the spend.
pub fn case_funding_coin_matches_v2(
    row: &misaka_palw_positive_contract::rows::FundingRow,
    current: TransactionOutpoint,
    entry: &UtxoEntry,
) -> bool {
    row.current_outpoint.map(native_assignment_outpoint_v2) == Some(current)
        && case_cursor_value_v2(row).is_ok_and(|amount| {
            conditional::locked_coin(
                entry,
                current,
                row.last_settlement.map_or(row.funding_origin, |s| s.origin),
                amount,
                &row.consent.refund_payload.0,
            )
        })
}

// A, C and J use the same accepted R2 position. Validate the carrier
// separately so a re-used outpoint still reports an identity mismatch.
pub(crate) fn check_rotation_registration(
    terms: &misaka_palw_positive_contract::assignment::funding_relay::FundingRelayTermsV2,
    previous: misaka_palw_positive_contract::rows::AcceptedOrigin,
    registration: misaka_palw_positive_contract::rows::AcceptedOrigin,
) -> Result<(), ContractError> {
    if registration.accepted_daa >= terms.register_before_daa || !earlier_tx_position(previous, registration) {
        return Err(ContractError::Range);
    }
    check_rotation_carriers_v2(terms, registration)
}

/// Check the actual A cursor both at R2 and on historical replay. This
/// declaration cannot itself authorize a future native debit.
pub fn check_assignment_relay_continuation_account_v2(
    terms: &misaka_palw_positive_contract::assignment::funding_relay::FundingRelayTermsV2,
    assignment: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    funding: &AssignmentFundingRow,
    registration: misaka_palw_positive_contract::rows::AcceptedOrigin,
) -> Result<(), ContractError> {
    use misaka_palw_positive_contract::assignment::funding_relay::{RelayFundingPurposeV2, RelayTargetV2};
    terms.validate_shape()?;
    assignment.validate_shape()?;
    funding.validate_shape()?;
    let RelayTargetV2::Continuation { original_funding, predecessor, original_contract, .. } = terms.target else {
        return Err(ContractError::Identity);
    };
    let before = funding.last_settlement.map_or(funding.funding_origin, |material| material.origin);
    check_rotation_registration(terms, before, registration)?;
    let contract = &assignment.bundle;
    let signed = &contract.terms;
    if terms.funding_purpose != RelayFundingPurposeV2::PosterA
        || terms.assignment != assignment.id()
        || terms.contract_network != signed.network
        || terms.contract_ruleset != signed.ruleset
        || terms.contract_anchor != signed.branch_anchor
        || terms.payer_bond != signed.poster
        || terms.payer != signed.payer
        || terms.refund_payload != signed.refund_payload
        || funding.authorization != contract.funding
        || funding.funding_origin != assignment.origin
        || funding.reservation != assignment.reservation
        || original_funding != funding.original_outpoint
        || Some(predecessor) != funding.current_outpoint
        || original_contract != contract.id()
    {
        return Err(ContractError::Identity);
    }
    if terms.expected_amount >= funding.remaining()? {
        return Err(ContractError::Budget);
    }
    Ok(())
}

/// Preserve the original A reservation and the exact pending package.
pub(crate) fn assignment_relay_rotation_reservation_v2(
    origin: misaka_palw_positive_contract::rows::AcceptedOrigin,
    original: AcceptedMaterial,
    pending: AcceptedMaterial,
) -> AcceptedMaterial {
    let mut bytes = [0u8; 128];
    bytes[..64].copy_from_slice(&original.digest.0);
    bytes[64..].copy_from_slice(&pending.digest.0);
    AcceptedMaterial { origin, digest: crate::palw_positive_assignment_material_v2::assignment_custody_bytes_id_v2(&bytes) }
}

/// The previous Case cursor already exists at the relay registration prefix.
/// The proposed successor output is deliberately absent until its own spend.
pub fn check_case_relay_continuation_account_v2(
    terms: &misaka_palw_positive_contract::assignment::funding_relay::FundingRelayTermsV2,
    assignment: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    funding: &misaka_palw_positive_contract::rows::FundingRow,
    origin: misaka_palw_positive_contract::rows::AcceptedOrigin,
) -> Result<(), ContractError> {
    use misaka_palw_positive_contract::{
        assignment::{
            funding_relay::{RelayFundingPurposeV2, RelayTargetV2},
            rows::AssignmentStatusV2,
        },
        identity::principal,
    };
    terms.validate_shape()?;
    assignment.validate_shape()?;
    let AssignmentStatusV2::Consumed { case, .. } = assignment.status else {
        return Err(ContractError::Range);
    };
    let RelayTargetV2::Continuation { original_funding, predecessor, original_contract, .. } = terms.target else {
        return Err(ContractError::Identity);
    };
    let accepted = funding.last_settlement.map_or(funding.funding_origin, |material| material.origin);
    check_rotation_registration(terms, accepted, origin)?;
    let signed = &assignment.bundle.terms;
    if terms.funding_purpose != RelayFundingPurposeV2::CaseC
        || terms.assignment != assignment.id()
        || terms.contract_network != signed.network
        || terms.contract_ruleset != signed.ruleset
        || terms.contract_anchor != signed.branch_anchor
        || terms.payer_bond != signed.poster
        || terms.payer != signed.payer
        || terms.payer != funding.consent.payer
        || terms.payer != principal(&funding.payer_key)
        || terms.refund_payload != signed.refund_payload
        || terms.refund_payload != funding.consent.refund_payload
        || funding.consent.case != case
        || original_funding != funding.original_outpoint
        || Some(predecessor) != funding.current_outpoint
        || original_contract != funding.consent.id().0
    {
        return Err(ContractError::Identity);
    }
    // A partial must consume a positive receipt. External fees cannot
    // consume this balance, and a terminal payment has no successor.
    if terms.expected_amount >= case_cursor_value_v2(funding)? {
        return Err(ContractError::Budget);
    }
    Ok(())
}

/// Checks a pending C registration against the original accepted Assignment
/// and the signed Case consent. The writer must qualify the real coin and
/// authenticate the archived registration before it can bind either row.
pub fn check_initial_case_relay_target_v2(
    terms: &misaka_palw_positive_contract::assignment::funding_relay::FundingRelayTermsV2,
    bundle: &AssignmentAdmissionBundleV2,
    result: misaka_palw_positive_contract::identity::ResultId,
    consent: &misaka_palw_positive_contract::funding::FundingConsent,
    funding: NativeOutpoint,
    amount: u64,
    now: u64,
) -> Result<(), ContractError> {
    use misaka_palw_positive_contract::assignment::funding_relay::{RelayFundingPurposeV2, RelayTargetV2};
    terms.validate_shape()?;
    let bounds = bundle.future_case;
    if now >= terms.funding_admission_before_daa
        || now >= consent.admission_expiry
        || terms.funding_admission_before_daa > bounds.case_admission_before_daa
        || now >= bounds.case_admission_before_daa
        || now >= bundle.terms.result_before_daa
    {
        return Err(ContractError::Range);
    }
    let target = RelayTargetV2::InitialCase { result, funding_scope: consent.scope, consent: consent.id() };
    if terms.funding_purpose != RelayFundingPurposeV2::CaseC
        || terms.target != target
        || terms.assignment != bundle.terms.id()
        || terms.assignment != bounds.assignment
        || terms.contract_network != bundle.terms.network
        || terms.contract_ruleset != bundle.terms.ruleset
        || terms.contract_anchor != bundle.terms.branch_anchor
        || terms.payer_bond != bundle.terms.poster
        || terms.payer != bundle.terms.payer
        || terms.payer != bounds.payer
        || terms.payer != consent.payer
        || terms.refund_payload != bundle.terms.refund_payload
        || terms.refund_payload != bounds.refund_payload
        || terms.refund_payload != consent.refund_payload
        || terms.funding_outpoint != funding
        || funding.index != consent.funding_output_index
        || terms.expected_amount != amount
    {
        return Err(ContractError::Identity);
    }
    if amount > consent.max_locked || amount > bounds.max_case_locked {
        return Err(ContractError::Budget);
    }
    Ok(())
}

/// Reopen the initial C registration after Assignment consumption. Its
/// prefix must still follow Open, but today's status need not be Open.
pub(crate) fn check_bound_initial_case_relay_v2(
    auth: &misaka_palw_positive_contract::assignment::funding_relay_rows::FundingRelayAuthorizationRowV2,
    assignment: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    result: misaka_palw_positive_contract::identity::ResultId,
    funds: &misaka_palw_positive_contract::rows::FundingRow,
) -> Result<(), ContractError> {
    if !assignment_tx_precedes_v2(assignment.origin, auth.origin)
        || !relay_registered_before_funding_v2(auth.origin, funds.funding_origin)
    {
        return Err(ContractError::Range);
    }
    check_initial_case_relay_target_v2(
        &auth.terms,
        &assignment.bundle,
        result,
        &funds.consent,
        funds.original_outpoint,
        funds.initial_locked,
        funds.funding_origin.accepted_daa,
    )
}

/// Reads the carrier's own output and the CURRENT composed UTXO entry for that
/// same outpoint. A spent output, another transaction's entry, another payer,
/// an incorrect native refund script, expired consent and cap overflow refuse.
/// The `current_entry` lookup and accepted-carrier authentication belong to the
/// native exclusive writer; public transaction/entry DTOs alone authorize none.
pub fn qualify_assignment_funding_output_v2(
    bundle: &AssignmentAdmissionBundleV2,
    transaction: &Transaction,
    payer_key: &[u8; PUBKEY_BYTES],
    current_entry: Option<&UtxoEntry>,
    required_fee: u64,
    required_capital: u64,
    now: u64,
) -> Result<AssignmentFundingOutputV2, AssignmentFundsErrorV2> {
    let (outpoint, amount) = check_assignment_funding_carriage_v2(bundle, transaction, payer_key, current_entry, now)?;
    bundle.check_quoted_amounts(required_fee, required_capital, amount)?;
    let allocated = add([bundle.terms.worker_reward, required_fee, required_capital])?;
    let surplus = amount.checked_sub(allocated).ok_or(AssignmentFundsErrorV2::Conservation)?;
    Ok(AssignmentFundingOutputV2 {
        outpoint,
        amount,
        worker: bundle.terms.worker_reward,
        fee: required_fee,
        capital: required_capital,
        surplus,
    })
}

/// Validate a joined prover's own composed coin before deriving the priced
/// capacity requirement. This creates no lock or qualifying admission.
pub(crate) fn check_assignment_prover_funding_carriage_v2(
    bundle: &AssignmentAdmissionBundleV2,
    join: &misaka_palw_positive_contract::assignment::role_actions::AssignmentProverJoinV2,
    payer_key: &[u8; PUBKEY_BYTES],
    transaction: &Transaction,
    current_entry: Option<&UtxoEntry>,
    now: u64,
) -> Result<(NativeOutpoint, u64), AssignmentFundsErrorV2> {
    join.check(bundle, now)?;
    let refund = Digest(kaspa_hashes::blake2b_512_address_payload(payer_key).as_bytes());
    if principal(payer_key) != join.payer {
        return Err(AssignmentFundsErrorV2::Payer);
    }
    let output = transaction.outputs.get(join.funding_output_index as usize).ok_or(AssignmentFundsErrorV2::Output)?;
    if output.value == 0 || output.value > join.max_locked {
        return Err(AssignmentFundsErrorV2::Contract(ContractError::Budget));
    }
    let entry = current_entry.ok_or(AssignmentFundsErrorV2::CurrentUtxo)?;
    if output.value != entry.amount
        || output.script_public_key != entry.script_public_key
        || entry.is_coinbase
        || payload(output) != Some(refund)
    {
        return Err(AssignmentFundsErrorV2::CurrentUtxo);
    }
    Ok((point(TransactionOutpoint::new(transaction.id(), join.funding_output_index)), output.value))
}

/// Additional prover's OWN funded op13 purpose, with no worker-success leg.
/// Current native registration and the literal join signature are mandatory at
/// the native writer; this function qualifies only the actual separate coins.
#[allow(clippy::too_many_arguments)]
pub fn qualify_assignment_prover_funding_output_v2(
    bundle: &AssignmentAdmissionBundleV2,
    join: &misaka_palw_positive_contract::assignment::role_actions::AssignmentProverJoinV2,
    payer_key: &[u8; PUBKEY_BYTES],
    transaction: &Transaction,
    current_entry: Option<&UtxoEntry>,
    required_fee: u64,
    required_capital: u64,
    now: u64,
) -> Result<AssignmentFundingOutputV2, AssignmentFundsErrorV2> {
    let (outpoint, amount) = check_assignment_prover_funding_carriage_v2(bundle, join, payer_key, transaction, current_entry, now)?;
    let required = add([required_fee, required_capital])?;
    if required_fee > join.max_fee || required_capital > join.max_capital || amount < required || amount > join.max_locked {
        return Err(AssignmentFundsErrorV2::Contract(ContractError::Budget));
    }
    Ok(AssignmentFundingOutputV2 {
        outpoint,
        amount,
        worker: 0,
        fee: required_fee,
        capital: required_capital,
        surplus: amount - required,
    })
}

/// Fresh output-dependent C funding. This preserves the literal r1 two-field
/// projection and requires BOTH the actual r1 payer consent and A's signed
/// future-C bounds. It never transfers or recounts the existing A outpoint.
#[allow(clippy::too_many_arguments)]
pub fn qualify_assigned_case_funding_output_v2(
    assignment: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    assignment_funding: &AssignmentFundingRow,
    result: &misaka_palw_positive_contract::messages::MinerResultCommit,
    service: &misaka_palw_positive_contract::messages::MinerServiceContract,
    basis: &misaka_palw_positive_contract::funding::FundingPlanBasis,
    consent: &misaka_palw_positive_contract::funding::FundingConsent,
    payer_key: &[u8; PUBKEY_BYTES],
    transaction: &Transaction,
    current_entry: Option<&UtxoEntry>,
    now: u64,
) -> Result<AssignmentFundingOutputV2, AssignmentFundsErrorV2> {
    let qualified = qualify_accepted_case_funding_output_v2(
        assignment,
        assignment_funding,
        result,
        service,
        basis,
        consent,
        payer_key,
        transaction,
        now,
    )?;
    let output = &transaction.outputs[consent.funding_output_index as usize];
    let entry = current_entry.ok_or(AssignmentFundsErrorV2::CurrentUtxo)?;
    if output.value != entry.amount || output.script_public_key != entry.script_public_key || entry.is_coinbase {
        return Err(AssignmentFundsErrorV2::CurrentUtxo);
    }
    Ok(qualified)
}

/// Common signed output qualification. In cold replay the caller supplies the
/// original transaction from the authenticated accepting prefix. Live intake
/// additionally compares the current UTXO through its own entry point.
#[allow(clippy::too_many_arguments)]
pub(crate) fn qualify_accepted_case_funding_output_v2(
    assignment: &misaka_palw_positive_contract::assignment::rows::AssignmentRow,
    assignment_funding: &AssignmentFundingRow,
    result: &misaka_palw_positive_contract::messages::MinerResultCommit,
    service: &misaka_palw_positive_contract::messages::MinerServiceContract,
    basis: &misaka_palw_positive_contract::funding::FundingPlanBasis,
    consent: &misaka_palw_positive_contract::funding::FundingConsent,
    payer_key: &[u8; PUBKEY_BYTES],
    transaction: &Transaction,
    now: u64,
) -> Result<AssignmentFundingOutputV2, AssignmentFundsErrorV2> {
    assignment.validate_shape()?;
    assignment_funding.validate_shape()?;
    consent.validate(result, service, basis, now)?;
    let bundle = &assignment.bundle;
    let bounds = bundle.future_case;
    let point = point(TransactionOutpoint::new(transaction.id(), consent.funding_output_index));
    if assignment_funding.assignment != assignment.id()
        || assignment_funding.authorization != bundle.funding
        || consent.payer != bundle.terms.payer
        || consent.payer != bounds.payer
        || principal(payer_key) != consent.payer
        || !distinct_case_source_v2(assignment_funding, payer_key, point)
        || result.miner != principal(&assignment.worker_key)
        || consent.refund_payload != bundle.terms.refund_payload
        || consent.refund_payload != bounds.refund_payload
        || Digest(kaspa_hashes::blake2b_512_address_payload(payer_key).as_bytes()) != consent.refund_payload
    {
        return Err(AssignmentFundsErrorV2::Payer);
    }
    if now >= bounds.case_admission_before_daa
        || now >= bundle.terms.result_before_daa
        || consent.admission_expiry > bounds.case_admission_before_daa
        || service.deadline > bounds.service_before_daa
    {
        return Err(AssignmentFundsErrorV2::Expired);
    }
    let output = transaction.outputs.get(consent.funding_output_index as usize).ok_or(AssignmentFundsErrorV2::Output)?;
    if payload(output) != Some(consent.refund_payload) {
        return Err(AssignmentFundsErrorV2::CurrentUtxo);
    }
    let required = add([basis.required_fee, basis.required_capital])?;
    if basis.required_fee > bounds.max_case_fee
        || basis.required_capital > bounds.max_case_capital
        || consent.max_fees > bounds.max_case_fee
        || consent.max_locked > bounds.max_case_locked
        || output.value < required
        || output.value > consent.max_locked
        || output.value > bounds.max_case_locked
    {
        return Err(AssignmentFundsErrorV2::Contract(ContractError::Budget));
    }
    Ok(AssignmentFundingOutputV2 {
        outpoint: point,
        amount: output.value,
        worker: 0,
        fee: basis.required_fee,
        capital: basis.required_capital,
        surplus: output.value - required,
    })
}

/// One explicit debit from one of the four independently conserved legs.
/// This is an internal money intent, never evidence that a service was earned
/// or WorkerPayment was certified. The root owner resolves those predicates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AssignmentLegDebitV2 {
    pub paid: u64,
    pub burned: u64,
    pub refunded: u64,
}
pub fn debit_assignment_leg_v2(
    before: BalanceLeg,
    debit: AssignmentLegDebitV2,
    protected_after: u64,
) -> Result<BalanceLeg, AssignmentFundsErrorV2> {
    before.validate()?;
    let remaining = conditional::remaining(before.remaining, debit.paid, debit.refunded, debit.burned)
        .ok_or(AssignmentFundsErrorV2::Conservation)?;
    if remaining < protected_after {
        return Err(AssignmentFundsErrorV2::ProtectedFloor);
    }
    let after = BalanceLeg {
        initial: before.initial,
        paid: add([before.paid, debit.paid])?,
        burned: add([before.burned, debit.burned])?,
        refunded: add([before.refunded, debit.refunded])?,
        remaining,
    };
    after.validate()?;
    Ok(after)
}

/// A rooted native entitlement selected by the actual P/service/liability
/// session. Fields are Core-private: this is never a public success DTO.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssignmentAuthorizedDueV2 {
    pub(crate) source_leg: u8,
    pub(crate) kind: misaka_palw_positive_contract::assignment::rows::AssignmentSettlementLegV2,
    pub(crate) party: misaka_palw_positive_contract::identity::PrincipalId,
    pub(crate) recipient: Digest,
    pub(crate) amount: u64,
    pub(crate) receipt: AcceptedMaterial,
}
impl AssignmentAuthorizedDueV2 {
    pub(crate) fn debit(&self) -> Result<AssignmentLegDebitV2, AssignmentFundsErrorV2> {
        use misaka_palw_positive_contract::assignment::rows::AssignmentSettlementLegV2 as L;
        if self.amount == 0 || self.source_leg >= 4 || self.receipt.digest == Digest([0; 64]) {
            return Err(AssignmentFundsErrorV2::Due);
        }
        match self.kind {
            L::WorkerPayment if self.source_leg == 0 => Ok(AssignmentLegDebitV2 { paid: self.amount, ..Default::default() }),
            L::ServiceFee if self.source_leg == 1 => Ok(AssignmentLegDebitV2 { paid: self.amount, ..Default::default() }),
            L::CapitalReturn if self.source_leg == 2 => Ok(AssignmentLegDebitV2 { refunded: self.amount, ..Default::default() }),
            L::Refund if self.source_leg != 2 => Ok(AssignmentLegDebitV2 { refunded: self.amount, ..Default::default() }),
            L::Burn if self.recipient == Digest([0; 64]) => Ok(AssignmentLegDebitV2 { burned: self.amount, ..Default::default() }),
            _ => Err(AssignmentFundsErrorV2::Due),
        }
    }
}

/// Tentative entitlement has NO accepting origin. Native derives it for the
/// exact candidate and current rooted generation. Mempool/template previews do
/// not invent accepted material. The final writer repeats that derivation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssignmentSpendAuthorizationV2 {
    pub(crate) before: AssignmentFundingRow,
    pub(crate) dues: Vec<AssignmentAuthorizedDueV2>,
    pub(crate) protected_after: [u64; 4],
    pub(crate) daa: u64,
    pub(crate) max_frame_bytes: u64,
    pub(crate) max_history_frames: u32,
    pub(crate) payload: Vec<u8>,
}

/// Monetary projection only, deliberately not a serializable FundingRow. It
/// cannot pass row restore or acquire a fake last_settlement before acceptance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssignmentFundingProjectionV2 {
    pub worker: BalanceLeg,
    pub fee: BalanceLeg,
    pub capital: BalanceLeg,
    pub surplus: BalanceLeg,
    pub worker_reserve: u64,
    pub earned_service_due: u64,
    pub liability_floor: u64,
    pub current_outpoint: Option<NativeOutpoint>,
}

impl From<&AssignmentFundingRow> for AssignmentFundingProjectionV2 {
    fn from(row: &AssignmentFundingRow) -> Self {
        Self {
            worker: row.worker,
            fee: row.fee,
            capital: row.capital,
            surplus: row.surplus,
            worker_reserve: row.worker_reserve,
            earned_service_due: row.earned_service_due,
            liability_floor: row.liability_floor,
            current_outpoint: row.current_outpoint,
        }
    }
}

/// Identical reserve transitions for the tentative spend and the selected
/// journal. A service claim is discharged only by a payment, never by
/// refunding or burning its backing. Later service can increase a floor.
pub(crate) fn poster_reserves_preserved_v2(
    before: &AssignmentFundingRow,
    worker: BalanceLeg,
    fee: BalanceLeg,
    capital: BalanceLeg,
    protected: [u64; 3],
) -> bool {
    reserve_covered_v2(before.worker_reserve, protected[0], before.worker.remaining.checked_sub(worker.remaining))
        && reserve_covered_v2(before.earned_service_due, protected[1], fee.paid.checked_sub(before.fee.paid))
        && reserve_covered_v2(before.liability_floor, protected[2], before.capital.remaining.checked_sub(capital.remaining))
}

/// At one r1 service debit there is no simultaneous admission or new
/// retention receipt. Discharge the exact paid amount once. A worker
/// decision with no service debit, or a comparison spanning several
/// journal frames, has separate reserve rules.
pub(crate) fn r1_service_reserve_v2(before: &AssignmentFundingRow, paid_after: u64, due_after: u64) -> bool {
    match paid_after.checked_sub(before.fee.paid) {
        None => false,
        Some(0) => true,
        Some(amount) => before.earned_service_due.checked_sub(amount) == Some(due_after),
    }
}

pub(crate) fn reserve_covered_v2(floor: u64, retained: u64, released: Option<u64>) -> bool {
    released.is_some_and(|amount| retained >= floor.saturating_sub(amount))
}

/// Actual populated UTXO data for one accepted transaction. This stays
/// in the transition workspace. The native writer has its own Full carrier
/// and produces the persistent boundary independently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AssignmentUtxoDebitV2 {
    pub(crate) parent: NativeHash64,
    // Only Full acceptance supplies the carrier. Ordinal zero is a valid first spend.
    pub(crate) carrier_block: Option<NativeHash64>,
    pub(crate) ordinal: u32,
    pub(crate) carrier_hash: crate::TransactionHash,
    pub(crate) inputs: Digest,
    pub(crate) count: u32,
    pub(crate) fee: u64,
}

impl AssignmentUtxoDebitV2 {
    /// Amounts come from the composed view. Neither a quote nor an input
    /// digest supplies the carrier position decided by the UTXO pass.
    pub(crate) fn populated(
        parent: crate::BlockHash,
        transaction: &Transaction,
        entries: &[UtxoEntry],
    ) -> Result<Self, AssignmentFundsErrorV2> {
        use crate::palw_positive_assignment_case_material_v2::assigned_case_inputs_id_v2;
        if entries.is_empty() || entries.len() != transaction.inputs.len() || !transaction.id_is_current() {
            return Err(AssignmentFundsErrorV2::Input);
        }
        let input = add(entries.iter().map(|e| e.amount))?;
        let output = add(transaction.outputs.iter().map(|o| o.value))?;
        Ok(Self {
            parent: NativeHash64(parent.as_bytes()),
            carrier_block: None,
            ordinal: 0,
            carrier_hash: crate::hashing::tx::hash(transaction),
            inputs: assigned_case_inputs_id_v2(transaction.id(), entries)?,
            count: u32::try_from(entries.len()).map_err(|_| AssignmentFundsErrorV2::Input)?,
            fee: input.checked_sub(output).ok_or(AssignmentFundsErrorV2::Conservation)?,
        })
    }

    pub(crate) fn accepted(
        mut self,
        parent: crate::BlockHash,
        carrier_block: crate::BlockHash,
        ordinal: usize,
        fee: u64,
    ) -> Result<Self, AssignmentFundsErrorV2> {
        if self.carrier_block.is_some() || self.parent.0 != parent.as_bytes() {
            return Err(AssignmentFundsErrorV2::Input);
        }
        if self.fee != fee {
            return Err(AssignmentFundsErrorV2::Conservation);
        }
        self.ordinal = u32::try_from(ordinal).map_err(|_| AssignmentFundsErrorV2::Input)?;
        self.carrier_block = Some(NativeHash64(carrier_block.as_bytes()));
        Ok(self)
    }

    /// Compare the independent native writer's original A or C boundary.
    pub(crate) fn matches_boundary(
        &self,
        parent: NativeHash64,
        at: misaka_palw_positive_contract::rows::AcceptedOrigin,
        inputs: Digest,
        count: u32,
        fee: u64,
    ) -> bool {
        self.carrier_block == Some(at.carrier_block)
            && self.ordinal == at.accepted_tx_ordinal
            && at.event_ordinal == 0
            && self.parent == parent
            && self.inputs == inputs
            && self.count == count
            && self.fee == fee
    }
}

/// Exact tentative money plan. Its private authorization prevents construction
/// from arbitrary before/after row DTOs; final commit still requalifies against
/// the current native session and actual accepted transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssignmentSpendPlanV2 {
    pub old: AssignmentFundingRow,
    pub new: AssignmentFundingProjectionV2,
    pub transaction: crate::TransactionId,
    pub daa: u64,
    pub body_digest: Digest,
    pub burned_now: u64,
    pub paid_now: u64,
    pub returned_now: u64,
    pub continued_now: u64,
    pub(crate) external_fee: u64,
    pub(crate) authorization: AssignmentSpendAuthorizationV2,
    pub(crate) accepted_debit: Option<AssignmentUtxoDebitV2>,
}
impl AssignmentSpendPlanV2 {
    /// A matching populated-data digest alone cannot establish that
    /// input zero was the selected owner's coin at the recorded DAA.
    pub(crate) fn check_populated_debit_v2(
        &self,
        transaction: &Transaction,
        entries: &[UtxoEntry],
        fee: u64,
    ) -> Result<(), AssignmentFundsErrorV2> {
        let current = self.old.current_outpoint.ok_or(AssignmentFundsErrorV2::Input)?;
        if transaction.id() != self.transaction
            || !conditional::locked_input(
                transaction,
                entries,
                native_assignment_outpoint_v2(current),
                self.old.last_settlement.map_or(self.old.funding_origin, |s| s.origin),
                self.old.remaining()?,
                &self.old.authorization.refund_payload.0,
            )
        {
            return Err(AssignmentFundsErrorV2::Input);
        }
        if self.external_fee.checked_add(self.burned_now) != Some(fee) {
            return Err(AssignmentFundsErrorV2::Conservation);
        }
        Ok(())
    }

    /// Attach the exact acceptance position and populated entries only
    /// after the UTXO verifier has accepted the spend. A preview alone
    /// cannot stand in for this comparison at the native checkpoint.
    pub fn with_accepted_utxo_v2(
        mut self,
        parent: crate::BlockHash,
        carrier_block: crate::BlockHash,
        ordinal: usize,
        transaction: &Transaction,
        entries: &[UtxoEntry],
        fee: u64,
    ) -> Result<Self, AssignmentFundsErrorV2> {
        if self.accepted_debit.is_some() {
            return Err(AssignmentFundsErrorV2::Input);
        }
        self.check_populated_debit_v2(transaction, entries, fee)?;
        self.accepted_debit =
            Some(AssignmentUtxoDebitV2::populated(parent, transaction, entries)?.accepted(parent, carrier_block, ordinal, fee)?);
        Ok(self)
    }

    /// Rebind a preview to the actual populated inputs before admitting the spend.
    pub fn matches_populated_spend_v2(
        &self,
        row: &AssignmentFundingRow,
        transaction: &Transaction,
        amounts: &[u64],
        daa: u64,
    ) -> bool {
        &self.old == row
            && self.transaction == transaction.id()
            && self.daa == daa
            && qualify_assignment_spend_v2(row, &self.authorization, transaction, amounts, daa).is_ok_and(|checked| checked == *self)
    }

    pub fn matches_cooperative_refund_v2(&self, row: &AssignmentFundingRow, tx: &Transaction, amounts: &[u64], daa: u64) -> bool {
        self.burned_now == 0
            && self.paid_now == 0
            && qualify_assignment_spend_v2(row, &self.authorization, tx, amounts, daa).is_ok_and(|expected| expected == *self)
    }

    /// Called only after native accepted-prefix provenance has supplied the
    /// actual op12 material. A tentative preview cannot manufacture this row.
    pub(crate) fn accepted_funding_row_v2(
        &self,
        frame: &AssignmentJournalFrameRow,
        control_payload: &[u8],
    ) -> Result<AssignmentFundingRow, AssignmentFundsErrorV2> {
        use misaka_palw_positive_contract::assignment::rows::AssignmentSettlementLegV2;
        let header = &frame.header;
        let accepted = frame.payload;
        let prior = self.old.last_settlement.map_or(self.old.funding_origin, |m| m.origin);
        if header.kind != AssignmentJournalEventKindV2::Settlement
            || header.assignment != self.old.assignment
            || accepted.origin != header.origin
            || accepted.digest != header.payload_digest
            || accepted.origin.carrier_transaction.0 != self.transaction.as_bytes()
            || accepted.origin.accepted_daa != self.daa
            || accepted.origin.event_ordinal != 0
            || accepted.origin.carrier_transaction == prior.carrier_transaction
            || !relay_origin_precedes_v2(prior, accepted.origin)
        {
            return Err(AssignmentFundsErrorV2::Input);
        }
        // Only the selected frame knows the exact native position of the spend.
        // A quote with the same DAA cannot authorize a later service event.
        if self.authorization.dues.iter().any(|due| {
            due.kind == AssignmentSettlementLegV2::ServiceFee
                && !service_belongs_to_interval_v2(self.old.funding_origin, due.receipt.origin, accepted.origin)
        }) {
            return Err(AssignmentFundsErrorV2::Due);
        }
        header.check_payload(control_payload, self.authorization.max_frame_bytes)?;
        let control = AssignmentControlViewV2::decode(control_payload, self.authorization.max_frame_bytes)?;
        if Some(control.inner()) != self.authorization.payload.get(3..)
            || assignment_payload_digest_v2(control.inner()) != self.body_digest
        {
            return Err(AssignmentFundsErrorV2::Payload);
        }
        self.project_funding_v2(accepted)
    }

    /// Arithmetic projection only. Native admission separately checks
    /// the frame envelope and exact pre-event boundary above.
    pub(crate) fn project_funding_v2(&self, accepted: AcceptedMaterial) -> Result<AssignmentFundingRow, AssignmentFundsErrorV2> {
        let mut new = self.old.clone();
        new.worker = self.new.worker;
        new.fee = self.new.fee;
        new.capital = self.new.capital;
        new.surplus = self.new.surplus;
        new.worker_reserve = self.new.worker_reserve;
        new.earned_service_due = self.new.earned_service_due;
        new.liability_floor = self.new.liability_floor;
        new.current_outpoint = self.new.current_outpoint;
        new.last_settlement = Some(accepted);
        new.validate_shape()?;
        Ok(new)
    }
}

/// Partial A receipts and the dedicated closing slots have separate
/// owners. Before the single r1 decision only a fixed fee can have moved.
/// Later fixed fees decrease their own balance without releasing capital
/// or rewriting the decision. This checks money only, never entitlement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkerFundingStageV2 {
    Pending,
    Paid,
    Returned,
}

impl WorkerFundingStageV2 {
    pub(crate) fn matches(self, f: &AssignmentFundingRow) -> bool {
        // FundingRow::validate_shape checks each leg's conservation.
        // In particular, remaining == initial excludes any earlier debit.
        if f.validate_shape().is_err()
            || !poster_floors_match_v2(f)
            || f.capital.remaining != f.capital.initial
            || f.fee.refunded != 0
            || f.fee.burned != 0
        {
            return false;
        }
        match self {
            Self::Pending => f.worker.remaining == f.worker.initial && f.surplus.remaining == f.surplus.initial,
            Self::Paid => {
                f.worker.paid != 0
                    && f.worker.paid == f.worker.initial
                    && f.surplus.remaining == f.surplus.initial
                    && f.earned_service_due == f.fee.remaining
            }
            Self::Returned => {
                (f.worker.initial != 0 || f.surplus.initial != 0)
                    && f.worker.refunded == f.worker.initial
                    && f.surplus.refunded == f.surplus.initial
            }
        }
    }
}

/// The cooperative r1 worker payment leaves the entire fee and
/// capital locked. The unsuccessful or unused return keeps the existing
/// reserves. Neither operation proves a service or discharges a liability.
pub(crate) fn r1_worker_reserves_v2(before: &AssignmentFundingRow, success: bool) -> [u64; 4] {
    if success {
        [0, before.fee.remaining, before.capital.remaining, 0]
    } else {
        [0, before.earned_service_due, before.liability_floor, 0]
    }
}

/// Both r1 returns use one owner output, with an independent once
/// identity per nonempty source leg. No fee or liability capital is freed.
pub(crate) fn poster_return_dues_v2(
    funding: &AssignmentFundingRow,
    receipt: AcceptedMaterial,
) -> impl Iterator<Item = AssignmentAuthorizedDueV2> + '_ {
    use misaka_palw_positive_contract::assignment::rows::AssignmentSettlementLegV2;
    [(0, funding.worker.remaining), (3, funding.surplus.remaining)].into_iter().filter(|&(_, amount)| amount != 0).map(
        move |(source_leg, amount)| AssignmentAuthorizedDueV2 {
            source_leg,
            kind: AssignmentSettlementLegV2::Refund,
            party: funding.authorization.payer,
            recipient: funding.authorization.refund_payload,
            amount,
            receipt,
        },
    )
}

/// Qualifies exactly one current native Assignment A input at index zero.
/// Native authorizes exact op12 receipts, not arbitrary payload bytes. Ordinary
/// scripts remain mandatory. All fees/change outside this account use foreign
/// inputs and the shared spend classifier rejects any second locked input.
pub(crate) fn qualify_unconsumed_assignment_refund_v2(
    funding: AssignmentFundingRow,
    receipt: AcceptedMaterial,
    tx: &Transaction,
    amounts: &[u64],
    now: u64,
    max_frame_bytes: u64,
    max_history_frames: u32,
) -> Result<AssignmentSpendPlanV2, AssignmentFundsErrorV2> {
    if !WorkerFundingStageV2::Pending.matches(&funding) {
        return Err(AssignmentFundsErrorV2::Due);
    }
    let dues = poster_return_dues_v2(&funding, receipt).collect();
    let authorization = AssignmentSpendAuthorizationV2 {
        protected_after: r1_worker_reserves_v2(&funding, false),
        before: funding,
        dues,
        daa: now,
        max_frame_bytes,
        max_history_frames,
        payload: tx.payload.clone(),
    };
    qualify_assignment_spend_v2(&authorization.before, &authorization, tx, amounts, now)
}

pub fn qualify_assignment_spend_v2(
    row: &AssignmentFundingRow,
    authorization: &AssignmentSpendAuthorizationV2,
    transaction: &Transaction,
    input_amounts: &[u64],
    now: u64,
) -> Result<AssignmentSpendPlanV2, AssignmentFundsErrorV2> {
    use misaka_palw_positive_contract::assignment::rows::AssignmentSettlementLegV2 as L;
    row.validate_shape()?;
    if &authorization.before != row
        || authorization.protected_after[3] != 0
        || authorization.daa != now
        || authorization.max_frame_bytes == 0
        || authorization.max_frame_bytes == u64::MAX
        || authorization.max_history_frames == 0
        || authorization.max_history_frames == u32::MAX
        || authorization.dues.len() as u64 > u64::from(authorization.max_history_frames)
        || authorization
            .payload
            .len()
            .checked_sub(3)
            .and_then(|bytes| bytes.checked_add(ASSIGNMENT_CONTROL_OVERHEAD_BYTES_V2))
            .is_none_or(|bytes| bytes as u64 > authorization.max_frame_bytes || bytes as u64 > u64::from(u32::MAX))
    {
        return Err(AssignmentFundsErrorV2::Input);
    }
    if authorization.payload.is_empty()
        || transaction.payload != authorization.payload
        || !transaction.id_is_current()
        || transaction.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        || !crate::palw_lifecycle_objects_v2::palw_positive_lifecycle_payload_v2(&transaction.payload)
        || transaction.payload.get(7) != Some(&12)
    {
        return Err(AssignmentFundsErrorV2::Payload);
    }
    let current = native_assignment_outpoint_v2(row.current_outpoint.ok_or(AssignmentFundsErrorV2::Input)?);
    if input_amounts.len() != transaction.inputs.len()
        || transaction.inputs.first().is_none_or(|i| i.previous_outpoint != current)
        || transaction.inputs.iter().filter(|i| i.previous_outpoint == current).count() != 1
        || input_amounts[0] != row.remaining()?
        || now < row.last_settlement.map_or(row.funding_origin, |m| m.origin).accepted_daa
    {
        return Err(AssignmentFundsErrorV2::Input);
    }
    let mut debits = [AssignmentLegDebitV2::default(); 4];
    let mut spend = conditional::Spend::new(transaction);
    let spend_error = |error| match error {
        conditional::SpendError::Output => AssignmentFundsErrorV2::Output,
        conditional::SpendError::Conservation => AssignmentFundsErrorV2::Conservation,
    };
    let mut burned_now = 0u64;
    let mut returned_now = 0u64;
    let mut seen = std::collections::BTreeSet::new();
    for due in &authorization.dues {
        if due.kind == L::WorkerPayment
            && (due.amount != row.worker.initial || row.worker.paid != 0 || row.worker.refunded != 0 || row.worker.burned != 0)
        {
            return Err(AssignmentFundsErrorV2::Due);
        }
        let debit = due.debit()?;
        // Refund tranches are identified by the original coin and the
        // previous returned amount. Changing a receipt cannot split one
        // tranche. A burn cannot be repeated under another source leg.
        let once = due.obligation(row).map_err(|_| AssignmentFundsErrorV2::Due)?;
        if due.receipt.origin.accepted_daa > now || !seen.insert(once.id_v1()) {
            return Err(AssignmentFundsErrorV2::Due);
        }
        let leg = &mut debits[due.source_leg as usize];
        leg.paid = add([leg.paid, debit.paid])?;
        leg.burned = add([leg.burned, debit.burned])?;
        leg.refunded = add([leg.refunded, debit.refunded])?;
        match due.kind {
            L::WorkerPayment | L::ServiceFee => {
                spend.pay(&due.recipient.0, due.amount).map_err(spend_error)?;
            }
            L::Burn => {
                burned_now = add([burned_now, due.amount])?;
            }
            L::CapitalReturn | L::Refund => {
                if due.party != row.authorization.payer || due.recipient != row.authorization.refund_payload {
                    return Err(AssignmentFundsErrorV2::Due);
                }
                returned_now = add([returned_now, due.amount])?;
            }
        }
    }
    let paid_now = spend.paid();
    if add([paid_now, burned_now, returned_now])? == 0 {
        return Err(AssignmentFundsErrorV2::NoMovement);
    }
    let worker = debit_assignment_leg_v2(row.worker, debits[0], authorization.protected_after[0])?;
    let fee = debit_assignment_leg_v2(row.fee, debits[1], authorization.protected_after[1])?;
    let capital = debit_assignment_leg_v2(row.capital, debits[2], authorization.protected_after[2])?;
    let surplus = debit_assignment_leg_v2(row.surplus, debits[3], authorization.protected_after[3])?;
    let [reward_floor, service_floor, liability_floor, _] = authorization.protected_after;
    if !r1_service_reserve_v2(row, fee.paid, service_floor)
        || !poster_reserves_preserved_v2(row, worker, fee, capital, [reward_floor, service_floor, liability_floor])
    {
        return Err(AssignmentFundsErrorV2::ProtectedFloor);
    }
    let tail = spend
        .finish(input_amounts.iter().copied(), &row.authorization.refund_payload.0, returned_now, burned_now)
        .map_err(spend_error)?;
    let continued_now = add([worker.remaining, fee.remaining, capital.remaining, surplus.remaining])?;
    if tail.continued != continued_now {
        return Err(AssignmentFundsErrorV2::Conservation);
    }
    let current_outpoint = tail.continuation.map(|index| point(TransactionOutpoint::new(transaction.id(), index)));
    let projection = AssignmentFundingProjectionV2 {
        worker,
        fee,
        capital,
        surplus,
        worker_reserve: authorization.protected_after[0],
        earned_service_due: authorization.protected_after[1],
        liability_floor: authorization.protected_after[2],
        current_outpoint,
    };
    let body_digest = assignment_payload_digest_v2(&transaction.payload[3..]);
    Ok(AssignmentSpendPlanV2 {
        old: row.clone(),
        new: projection,
        transaction: transaction.id(),
        daa: now,
        body_digest,
        burned_now,
        paid_now,
        returned_now,
        continued_now,
        external_fee: tail.external_fee,
        authorization: authorization.clone(),
        accepted_debit: None,
    })
}

#[cfg(test)]
#[path = "palw_positive_assignment_funds_v2/tentative_tests.rs"]
pub(crate) mod tentative_tests;
