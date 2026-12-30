// The bundle and roles use actual test signatures. Exercise the cross-row
// restore pass separately from the archive's Case replay and live op13 gate.
use super::*;
use libcrux_ml_dsa::ml_dsa_87 as ml;
use misaka_palw_positive_contract::assignment::role_actions::{ASSIGNMENT_PROVER_JOIN_CONTEXT_V2, AssignmentProverJoinV2};

fn position(open: AcceptedOrigin, ordinal: u32) -> AcceptedOrigin {
    AcceptedOrigin { accepted_tx_ordinal: ordinal, carrier_transaction: NativeHash64([ordinal as u8; 64]), ..open }
}

struct History {
    assignment: AssignmentRow,
    used: AssignmentUseRow,
    case: CaseRow,
    result: ResultRow,
    initial: AssignmentRoleRow,
    replacement: AssignmentRoleRow,
    first: WitnessRow,
    prior: Option<CoverageRow>,
    second: WitnessRow,
    completed: CoverageRow,
}

fn move_opening(row: &mut WitnessRow, at: AcceptedOrigin) {
    row.origin = at;
    row.record_header.origin = at;
    row.generated_tokens.origin = at;
}

fn history(service_before_daa: u64) -> History {
    history_with_retry(service_before_daa, false)
}

fn history_with_retry(service_before_daa: u64, same_prover: bool) -> History {
    history_with_shortfall(service_before_daa, same_prover, 0)
}

fn history_with_shortfall(service_before_daa: u64, same_prover: bool, shortfall: u64) -> History {
    let (_, mut result, mut case, _, mut first, mut prior) = crate::palw_positive_rows_v2::tests::signed_bundle_for_relations(1);
    let signed = prior.frame_bytes + SIGNATURE_BYTES as u64;
    let submitted = signed + wire_size(result.result.decode).unwrap();
    let (mut a, ..) = crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture();
    // Bind the actual record and packet allowances into both signatures.
    a.prover_consent.max_submitted_bytes = submitted * 2 - shortfall;
    a.bundle.prover_consent = a.prover_consent.id();
    a.source_consent.budget.transmitted_bytes = case.service.budget.transmitted_bytes;
    a.bundle.source_consent = a.source_consent.id();
    let id = a.id();
    let binding = position(a.origin, 2);
    let join = position(a.origin, if same_prover { 7 } else { 4 });
    a.status = AssignmentStatusV2::Consumed { case: case.case, result: case.result };
    a.last_event = join;
    result.role_assignment = AcceptedMaterial { origin: a.origin, digest: id.0 };
    result.origin = binding;
    let used = AssignmentUseRow {
        assignment: id,
        case: case.case,
        result: case.result,
        origin: binding,
        binding: AcceptedMaterial { origin: binding, digest: Digest([33; 64]) },
    };
    let keys = ml::generate_key_pair([3; 32]);
    let role = AssignmentRoleV2::Prover;
    let initial = AssignmentRoleRow {
        assignment: id,
        role,
        bond: a.bundle.terms.prover,
        key: first.panel_key,
        signature: *ml::sign(&keys.signing_key, &a.bundle.id().0, role.signing_context(), [3; 32]).unwrap().as_ref(),
        bundle: a.bundle.id(),
        authorization: AssignmentRoleAuthorizationV2::Initial,
        admission: a.admission_material,
        funding: None,
        lease: a.reservation,
        origin: a.origin,
        retired: true,
    };
    let bond = NativeOutpoint { transaction: NativeHash64([88; 64]), index: 1 };
    // Same registered key on two bonds: the admission, not the author
    // alone, distinguishes consecutive tenures.
    let consent = AssignmentProverJoinV2 {
        version: 2,
        revision: 1,
        assignment: id,
        original_bundle: a.bundle.id(),
        case: Some((case.case, case.result)),
        prover: bond,
        payer: principal(&first.panel_key),
        funding_output_index: 0,
        max_fee: 5,
        max_capital: 10,
        max_locked: 20,
        max_attempts: 1,
        max_build_work: 10,
        max_submitted_bytes: submitted,
        max_retained_bytes: 10,
        admission_before_daa: 20,
        service_before_daa,
        retention_until_daa: a.bundle.terms.reserve_until_daa,
        cancellation_policy: a.bundle.cancellation_policy,
    };
    let admission = AcceptedMaterial { origin: join, digest: Digest([61; 64]) };
    let replacement = AssignmentRoleRow {
        bond,
        signature: *ml::sign(&keys.signing_key, &consent.id().0, ASSIGNMENT_PROVER_JOIN_CONTEXT_V2, [3; 32]).unwrap().as_ref(),
        authorization: AssignmentRoleAuthorizationV2::Joined(consent),
        admission,
        funding: Some(AcceptedMaterial { origin: join, digest: consent.id() }),
        lease: admission,
        origin: join,
        retired: false,
        ..initial.clone()
    };
    initial.authenticate(&a).unwrap();
    replacement.authenticate(&a).unwrap();
    first.role_assignment = initial.admission;
    move_opening(&mut first, position(a.origin, 3));
    let mut second = first.clone();
    let mut completed = prior;
    // One charged rejection, no checked packet. The former prover may
    // submit it after the next admission, before a fresh attempt begins.
    prior.state = CoverageState::EndedUnverified;
    prior.next_relation = 0;
    prior.last_event = position(a.origin, 5);
    move_opening(&mut second, position(a.origin, 6));
    second.witness.attempt = 1;
    second.role_assignment = if same_prover { initial.admission } else { admission };
    second.panel_signature = *ml::sign(&keys.signing_key, &second.witness.id().0.0, WITNESS_SIGN_CONTEXT, [3; 32]).unwrap().as_ref();
    case.positive_witness = Some(second.witness.id());
    case.usage = AggregateUsage { witness_attempts: 2, transmitted_bytes: 2 * signed, ..Default::default() };
    case.last_event = position(a.origin, 9);
    completed.witness = second.witness.id();
    completed.last_event = case.last_event;
    History { assignment: a, used, case, result, initial, replacement, first, prior: Some(prior), second, completed }
}

impl History {
    fn check(&self, starts: &[&WitnessRow]) -> Result<(), PositiveRowErrorV2> {
        let mut aux = PositiveAuxRowsV2::new();
        let mut put = |body: NativeRowBody| {
            let row = NativeRowValue::new(body).unwrap();
            aux.insert((KERNEL_AUX_TABLE, row.body.key().encode()), row.encode().unwrap());
        };
        put(NativeRowBody::Assignment(self.assignment.clone()));
        put(NativeRowBody::AssignmentUse(self.used));
        put(NativeRowBody::Case(self.case));
        put(NativeRowBody::Coverage(self.completed));
        if let Some(prior) = self.prior {
            put(NativeRowBody::Coverage(prior));
        }
        put(NativeRowBody::AssignmentRole(self.replacement.clone()));
        put(NativeRowBody::AssignmentRole(self.initial.clone()));
        for &row in starts {
            row.witness.authenticate(&self.result.result, &row.panel_key, &row.panel_signature).unwrap();
            put(NativeRowBody::Witness(row.clone()));
        }
        let mut reader = Reader { aux: &aux, report: PositiveRestoreReportV2::default() };
        let mut index = Tenures::default();
        index.role(&self.replacement)?;
        for &row in starts.iter().rev() {
            let coverage = reader.coverage(row.witness.id())?;
            index.witness(&mut reader, &self.result, row, &coverage)?;
        }
        index.binding(&self.used)?;
        index.role(&self.initial)?;
        index.check(&mut reader)
    }
}

#[test]
fn restored_attempts_keep_the_original_admission_across_a_same_key_handover() {
    let h = history(45);
    h.check(&[&h.first, &h.second]).unwrap();
    let mut changed = h.first.clone();
    changed.role_assignment = h.replacement.admission;
    assert!(h.check(&[&changed, &h.second]).is_err());
    changed = h.second.clone();
    changed.role_assignment = h.initial.admission;
    assert!(h.check(&[&h.first, &changed]).is_err());
    changed = h.second.clone();
    changed.role_assignment.digest.0[0] ^= 1;
    assert!(h.check(&[&h.first, &changed]).is_err());
    assert!(h.check(&[&h.first]).is_err());
    assert!(h.check(&[&h.second]).is_err());
    assert!(h.check(&[]).is_err());
    let mut shifted = h.second.clone();
    shifted.record_header.origin = h.first.origin;
    assert!(h.check(&[&h.first, &shifted]).is_err());
    let mut stale = h;
    stale.case.positive_witness = Some(stale.first.witness.id());
    assert!(stale.check(&[&stale.first, &stale.second]).is_err());
}

#[test]
fn assigned_attempts_restore_the_personal_cap_and_exclusive_service_deadline() {
    let h = history(45);
    let mut earlier = h.first.clone();
    move_opening(&mut earlier, AcceptedOrigin { event_ordinal: 1, ..h.replacement.origin });
    assert!(h.check(&[&earlier, &h.second]).is_err());
    move_opening(&mut earlier, position(h.assignment.origin, 5));
    earlier.role_assignment = h.replacement.admission;
    let mut later = h.second.clone();
    move_opening(&mut later, position(h.assignment.origin, 7));
    let mut h = h;
    h.prior.as_mut().unwrap().last_event = position(h.assignment.origin, 6);
    h.case.last_event = later.origin;
    assert!(h.check(&[&earlier, &later]).is_err());
    for (personal, boundary) in [(45, 45), (150, 50)] {
        let mut h = history(personal);
        let mut w = h.second.clone();
        let at = AcceptedOrigin {
            accepting_block: NativeHash64([75; 64]),
            accepted_blue_score: w.origin.accepted_blue_score + 1,
            accepted_daa: boundary - 1,
            ..w.origin
        };
        move_opening(&mut w, at);
        assert!(h.check(&[&h.first, &w]).is_err());
        h.case.last_event = at;
        h.check(&[&h.first, &w]).unwrap();
        h.case.last_event.accepted_daa = boundary;
        move_opening(&mut w, h.case.last_event);
        assert!(h.check(&[&h.first, &w]).is_err());
    }
}

#[test]
fn assigned_retries_require_a_failed_attempt_between_distinct_start_carriers() {
    let mut h = history(45);
    let end = h.prior.take().unwrap();
    assert!(h.check(&[&h.first, &h.second]).is_err());
    for state in [CoverageState::Checking, CoverageState::Matched] {
        h.prior = Some(CoverageRow { state, next_relation: end.mandatory_relations, ..end });
        assert!(h.check(&[&h.first, &h.second]).is_err());
    }
    for state in [CoverageState::Mismatched, CoverageState::EndedUnverified] {
        h.prior = Some(CoverageRow { state, next_relation: end.mandatory_relations, ..end });
        h.check(&[&h.first, &h.second]).unwrap();
    }
    for last_event in [
        h.first.origin,
        AcceptedOrigin { event_ordinal: 1, ..h.first.origin },
        h.second.origin,
        position(h.assignment.origin, 7),
        AcceptedOrigin { carrier_transaction: h.second.origin.carrier_transaction, ..end.last_event },
        AcceptedOrigin { accepting_block: NativeHash64([74; 64]), ..end.last_event },
    ] {
        h.prior = Some(CoverageRow { last_event, ..end });
        assert!(h.check(&[&h.first, &h.second]).is_err());
    }
}

#[test]
fn assigned_submission_bytes_stay_with_the_opening_even_after_retirement() {
    let mut h = history(45);
    h.check(&[&h.first, &h.second]).unwrap();
    // Same public key, unchanged total. The original allowance covers
    // both attempts but the new admission only covers its own packet.
    h.prior.as_mut().unwrap().frame_bytes += 1;
    h.completed.frame_bytes -= 1;
    h.check(&[&h.first, &h.second]).unwrap();
    h.prior.as_mut().unwrap().frame_bytes -= 2;
    h.completed.frame_bytes += 2;
    assert!(h.check(&[&h.first, &h.second]).is_err());
}

#[test]
fn assigned_handover_reconciles_both_record_charges_and_source_traffic_against_the_original_caps() {
    // Both single attempts fit their personal allowances. The original
    // signed total after the late rejection is nevertheless one byte short.
    let short = history_with_shortfall(45, false, 1);
    assert!(short.check(&[&short.first, &short.second]).is_err());
    let mut h = history(45);
    let actual = h.assignment.prover_consent.max_submitted_bytes;
    let source = h.case.service.budget.transmitted_bytes - actual;
    assert!(source > 0 && source < h.case.service.budget.retained_bytes);
    h.case.usage.retained_bytes = source;
    h.case.usage.transmitted_bytes += source;
    h.check(&[&h.first, &h.second]).unwrap();
    h.case.usage.transmitted_bytes -= 1;
    assert!(h.check(&[&h.first, &h.second]).is_err());
    h.case.usage.transmitted_bytes += 2;
    h.case.usage.retained_bytes += 1;
    assert!(h.check(&[&h.first, &h.second]).is_err());
}

#[test]
fn assigned_retry_consumes_remaining_record_and_signed_packet_allowance() {
    let mut h = history_with_retry(45, true);
    h.check(&[&h.first, &h.second]).unwrap();
    h.completed.frame_bytes += 1;
    assert!(h.check(&[&h.first, &h.second]).is_err());
    h.completed.frame_bytes -= 1;
    h.completed.signatures = u64::MAX;
    assert!(h.check(&[&h.first, &h.second]).is_err());
    h.completed.signatures = 1;
    h.completed.frame_bytes = u64::MAX - SIGNATURE_BYTES as u64;
    assert!(h.check(&[&h.first, &h.second]).is_err());
}

#[test]
fn replay_uses_the_witness_predecessor_on_both_sides_of_a_role_change() {
    use misaka_palw_positive_contract::messages::WitnessStatus;
    let h = history(45);
    let mut aux = PositiveAuxRowsV2::new();
    let put = |aux: &mut PositiveAuxRowsV2, body: NativeRowBody| {
        let row = NativeRowValue::new(body).unwrap();
        aux.insert((KERNEL_AUX_TABLE, row.body.key().encode()), row.encode().unwrap());
    };
    let id = h.assignment.id();
    let mut case = h.case;
    case.status = ClaimStatus::ResultCommitted;
    case.witness_status = WitnessStatus::Building;
    case.usage = AggregateUsage::default();
    case.positive_witness = None;
    case.last_event = h.used.origin;
    let mut a = h.assignment.clone();
    a.last_event = h.used.origin;
    let mut head = AssignmentJournalHeadRow {
        assignment: id,
        next_ordinal: 2,
        last_frame: h.used.binding.digest,
        origin: a.last_event,
        retention_until_daa: 500,
    };
    put(&mut aux, NativeRowBody::Assignment(a));
    put(&mut aux, NativeRowBody::AssignmentUse(h.used));
    put(&mut aux, NativeRowBody::AssignmentJournalHead(head));
    put(&mut aux, NativeRowBody::AssignmentRole(AssignmentRoleRow { retired: false, ..h.initial.clone() }));
    put(&mut aux, NativeRowBody::Result(h.result.clone()));
    put(&mut aux, NativeRowBody::Case(case));
    check_replayed_witness_v2(&aux, &h.first).unwrap();
    put(&mut aux, NativeRowBody::Witness(h.first.clone()));
    check_replayed_witness_v2(&aux, &h.first).unwrap();
    assert!(check_replayed_witness_v2(&aux, &h.second).is_err());

    case.status = ClaimStatus::Pending;
    case.witness_status = WitnessStatus::Rejected;
    case.usage.witness_attempts = 1;
    case.usage.transmitted_bytes = h.prior.unwrap().frame_bytes + SIGNATURE_BYTES as u64;
    case.last_event = h.prior.unwrap().last_event;
    head.origin = h.replacement.origin;
    head.next_ordinal += 1;
    head.last_frame = h.replacement.admission.digest;
    put(&mut aux, NativeRowBody::Case(case));
    put(&mut aux, NativeRowBody::Assignment(h.assignment.clone()));
    put(&mut aux, NativeRowBody::AssignmentJournalHead(head));
    put(&mut aux, NativeRowBody::AssignmentRole(h.initial.clone()));
    put(&mut aux, NativeRowBody::AssignmentRole(h.replacement.clone()));
    check_replayed_witness_v2(&aux, &h.second).unwrap();
    // The new record fits the replacement in isolation. All old frames
    // and records still count when undo or redo reaches this Witness.
    let mut exhausted = case;
    exhausted.usage.transmitted_bytes = h.assignment.prover_consent.max_submitted_bytes
        - 2 * wire_size(h.result.result.decode).unwrap()
        + 1;
    put(&mut aux, NativeRowBody::Case(exhausted));
    assert!(check_replayed_witness_v2(&aux, &h.second).is_err());
    put(&mut aux, NativeRowBody::Case(case));
    // The Witness delta precedes Coverage. Even the record alone must
    // fit under the actual admission's signed limit at this point.
    let mut narrow = h.replacement.clone();
    let AssignmentRoleAuthorizationV2::Joined(mut consent) = narrow.authorization else { unreachable!() };
    consent.max_submitted_bytes = wire_size(h.result.result.decode).unwrap() - 1;
    narrow.authorization = AssignmentRoleAuthorizationV2::Joined(consent);
    narrow.funding.as_mut().unwrap().digest = consent.id();
    let keys = ml::generate_key_pair([3; 32]);
    narrow.signature = *ml::sign(&keys.signing_key, &consent.id().0, ASSIGNMENT_PROVER_JOIN_CONTEXT_V2, [3; 32]).unwrap().as_ref();
    narrow.authenticate(&h.assignment).unwrap();
    put(&mut aux, NativeRowBody::AssignmentRole(narrow));
    assert!(check_replayed_witness_v2(&aux, &h.second).is_err());
    put(&mut aux, NativeRowBody::AssignmentRole(h.replacement.clone()));
    let active = CaseRow { witness_status: WitnessStatus::Checking, ..case };
    put(&mut aux, NativeRowBody::Case(active));
    assert!(check_replayed_witness_v2(&aux, &h.second).is_err());
    put(&mut aux, NativeRowBody::Case(case));
    put(&mut aux, NativeRowBody::Witness(h.second.clone()));
    check_replayed_witness_v2(&aux, &h.second).unwrap();
    let mut stale = h.second.clone();
    stale.role_assignment = h.initial.admission;
    assert!(check_replayed_witness_v2(&aux, &stale).is_err());
    assert!(check_replayed_witness_v2(&aux, &h.first).is_err());
    put(&mut aux, NativeRowBody::Case(h.case));
    assert!(check_replayed_witness_v2(&aux, &h.second).is_err());
}
