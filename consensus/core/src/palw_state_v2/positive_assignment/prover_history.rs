//! Historical prover changes are not admission authority. Keep the service
//! recipient fixed at Open, and verify the prover that actually held each
//! Case prefix, independently of the latest retired flags.
use super::*;
use crate::{
    palw_native_resource_v1::reserve_native_pending_requests_v1,
    palw_positive_assignment_funds_v2::relay_origin_precedes_v2 as precedes,
    palw_positive_court_v2::coordinator::assignment_body::{
        PositiveAssignmentNativeOperationV2 as Op, decode_assignment_body_v2, scan_assignment_body_v2,
    },
};
use misaka_palw_positive_contract::rows::MAX_NATIVE_KEY_BYTES;

fn key(id: AssignmentId, bond: NativeOutpoint) -> NativeRowKey {
    NativeRowKey::AssignmentRole { assignment: id, role: AssignmentRoleV2::Prover, bond }
}

fn role_at(rows: &PositiveRowsV2<'_>, id: AssignmentId, bond: NativeOutpoint) -> Result<AssignmentRoleRow, PalwStateV2Error> {
    let Some(NativeRowBody::AssignmentRole(r)) = rows.read(key(id, bond)).map_err(refusal)?.map(|v| v.body) else {
        return Err(missing_assignment_history());
    };
    Ok(r)
}

// Compare all fields including the signed consent, lease and admission.
// A later replacement can only flip retirement, never rewrite the work.
fn active_at(selected: &AssignmentRoleRow, mut before: AssignmentRoleRow, event: AcceptedOrigin) -> bool {
    if before.retired || !precedes(before.origin, event) {
        return false;
    }
    before.retired = selected.retired;
    before == *selected
}

// A Case event and op13 cannot occupy the same transaction position.
// An equal DAA alone is neither a predecessor nor a successor.
fn before_handover(event: AcceptedOrigin, next: Option<AcceptedOrigin>) -> Result<bool, PalwStateV2Error> {
    let Some(join) = next else { return Ok(true) };
    if precedes(event, join) {
        Ok(true)
    } else if precedes(join, event) {
        Ok(false)
    } else {
        Err(refusal("ambiguous prover and Case positions"))
    }
}

// Visit even empty tenures: the caller must still authenticate each
// intervening or trailing join. Never consume the next prover's first event.
fn visit_tenure<I: Iterator>(
    events: &mut std::iter::Peekable<I>,
    mut previous: AcceptedOrigin,
    until: Option<AcceptedOrigin>,
    origin: impl Fn(&I::Item) -> AcceptedOrigin,
    mut check: impl FnMut(&I::Item, AcceptedOrigin) -> Result<(), PalwStateV2Error>,
) -> Result<(), PalwStateV2Error> {
    while let Some(record) = events.peek() {
        let at = origin(record);
        if !before_handover(at, until)? {
            break;
        }
        if !precedes(previous, at) {
            return Err(refusal("Case event outside the accepted prover sequence"));
        }
        check(record, at)?;
        previous = at;
        events.next();
    }
    Ok(())
}

fn exact_count(state: &PalwChainStateV2, key: NativeRowKey, expected: usize) -> Result<(), PalwStateV2Error> {
    let aux = &state.kernel_route_state_v1().ok_or_else(missing_assignment_history)?.aux;
    let mut prefix = key.encode();
    // Both keys end in the bond outpoint. Keep role and Assignment.
    prefix.truncate(prefix.len().checked_sub(64 + 4).ok_or_else(missing_assignment_history)?);
    let n = aux
        .range((KERNEL_AUX_TABLE, prefix.clone())..)
        .take_while(|((table, k), _)| *table == KERNEL_AUX_TABLE && k.starts_with(&prefix))
        .take(expected.checked_add(1).ok_or_else(missing_assignment_history)?)
        .count();
    if n != expected {
        return Err(refusal("selected prover or personal funding has no matching accepted history"));
    }
    Ok(())
}

impl NativeAssignmentRulesV2 {
    /// The loader verifies the literal Assignment journal and Case carriers
    /// separately. Merge their selected positions without allocating a roster
    /// or using today's active seat as the author of earlier transactions.
    pub(in crate::palw_state_v2) fn check_prover_history_v2(
        &self,
        state: &PalwChainStateV2,
        backing: &NativeCommittedAssignedCaseV2,
        available: u64,
        remaining: &mut u64,
    ) -> Result<(), PalwStateV2Error> {
        let capacity = || {
            PalwStateV2Error::NativeContextUnavailable(
                crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::CapacityUnavailable,
            )
        };
        let a = backing.assignment();
        let id = a.id();
        let policy = self.assignment_policy();
        let controls = backing.assignment_records();
        let cases = backing.records();
        let schedule = &backing.material().native_preimages.source_policy.work;
        let mut charge = |signatures, reads, bytes| -> Result<(), PalwStateV2Error> {
            let work = schedule.court_operation_work(signatures, reads, 0, 0).map_err(refusal)?;
            let wire = if bytes == 0 { 0 } else { schedule.court_body_work(bytes).map_err(refusal)? };
            *remaining = remaining.checked_sub(work).and_then(|n| n.checked_sub(wire)).ok_or_else(capacity)?;
            Ok(())
        };
        if controls.len() >= policy.max_history_frames as usize || cases.len() > policy.max_history_frames as usize {
            return Err(refusal("prover history exceeds the original journal limits"));
        }
        let reads = (controls.len() as u64).checked_add(cases.len() as u64).and_then(|n| n.checked_add(4)).ok_or_else(capacity)?;
        charge(0, reads, 0)?;
        let workspace = (2 * MAX_NATIVE_KEY_BYTES + 2 * size_of::<NativeRowValue>()) as u64;
        let available = available.checked_sub(workspace).ok_or_else(capacity)?;
        let workspace_lease =
            reserve_native_pending_requests_v1(workspace).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(capacity)?;
        let rows = PositiveRowsV2::new(state);
        let original = a.bundle.terms.prover;
        let mut current = role_at(&rows, id, original)?;
        workspace_lease.materialized_v1();
        let mut count = 0usize;
        let mut events = cases.iter().peekable();
        let bound = cases.first().ok_or_else(missing_assignment_history)?.carriage().origin();
        let mut previous = a.origin;
        let mut verify_until = |role: &AssignmentRoleRow, until: Option<AcceptedOrigin>| {
            visit_tenure(
                &mut events,
                role.origin,
                until,
                |r| r.carriage().origin(),
                |r, at| {
                    let prefix = r.carriage().prefix_state().map_err(|_| missing_assignment_history())?;
                    let prior = role_at(&PositiveRowsV2::new(prefix), id, role.bond)?;
                    if !active_at(role, prior, at) {
                        return Err(refusal("Case prefix and accepted prover tenure differ"));
                    }
                    Ok(())
                },
            )
        };
        for record in controls {
            let c = record.carriage();
            let tx = c.transaction();
            if tx.payload.get(7) != Some(&13) {
                continue;
            }
            count = count.checked_add(1).ok_or_else(capacity)?;
            let at = c.origin();
            if count > policy.max_prover_joins as usize
                || count.checked_add(3).is_none_or(|n| n > policy.max_role_candidates as usize)
                || !current.retired
                || !precedes(previous, at)
            {
                return Err(refusal("prover replacement count, order or retirement differs"));
            }
            verify_until(&current, Some(at))?;
            let prefix = c.prefix_state().map_err(|_| missing_assignment_history())?;
            let before = PositiveRowsV2::new(prefix);
            let relay = self.funding_relay_profile().requires_relay();
            // The funded path also checks the initial R purpose and the
            // retained pair of purpose and relay signatures.
            // Two bounded inventory entries, three role reads, two
            // personal funding reads and the registered key. R also
            // opens its two rows, four Assignment rows, C and four
            // selected/prefix copies of R and its binding.
            charge(if relay { 4 } else { 1 }, if relay { 19 } else { 8 }, tx.payload.len() as u64)?;
            let limits = self.body_limits().map_err(refusal)?;
            let body = tx.payload.strip_prefix(&[1, 0, 176]).ok_or_else(missing_assignment_history)?;
            let scan = scan_assignment_body_v2(body, limits).map_err(refusal)?;
            let spare = available.checked_sub(scan.heap).ok_or_else(capacity)?;
            let lease =
                reserve_native_pending_requests_v1(scan.heap).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(capacity)?;
            let Op::JoinAssignmentProver { consent, signature } = decode_assignment_body_v2(body, limits).map_err(refusal)?.operation
            else {
                return Err(refusal("unexpected prover control body"));
            };
            lease.materialized_v1();
            let next = role_at(&rows, id, consent.prover)?;
            let target = if before_handover(bound, Some(at))? { Some((backing.pin().case, backing.pin().result)) } else { None };
            if consent.case != target
                || !active_at(&current, role_at(&before, id, current.bond)?, at)
                || before.read(key(id, consent.prover)).map_err(refusal)?.is_some()
                || next.origin != at
                || next.signature != signature
                || next.authorization != AssignmentRoleAuthorizationV2::Joined(consent)
            {
                return Err(refusal("prover handover differs from the original accepted control"));
            }
            next.authenticate(a).map_err(refusal)?;
            close::check_join_carriage(self, &rows, prefix, a, &next, tx, spare)?;
            current = next;
            previous = at;
        }
        verify_until(&current, None)?;
        if current.retired {
            return Err(refusal("no remaining active prover at the selected Assignment"));
        }
        exact_count(state, key(id, original), count.checked_add(1).ok_or_else(capacity)?)?;
        exact_count(state, NativeRowKey::AssignmentProverFunding { assignment: id, prover: original }, count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture;
    use misaka_palw_positive_contract::rows::NativeHash64;

    #[test]
    fn same_daa_case_order_preserves_the_predecessor_until_the_actual_handover() {
        let (a, ..) = journal_fixture();
        let position = |n: u8| AcceptedOrigin {
            carrier_transaction: NativeHash64([n; 64]),
            accepted_tx_ordinal: u32::from(n),
            event_ordinal: 0,
            ..a.origin
        };
        let join = Some(position(4));
        assert!(before_handover(position(3), join).unwrap());
        assert!(!before_handover(position(5), join).unwrap());
        assert!(before_handover(position(4), join).is_err());
        assert!(before_handover(AcceptedOrigin { carrier_transaction: NativeHash64([19; 64]), ..position(4) }, join).is_err());
        assert!(before_handover(position(6), None).unwrap());
    }

    #[test]
    fn accepted_tenures_preserve_empty_intervals_and_do_not_consume_a_successors_first_case_event() {
        let (row, ..) = journal_fixture();
        let at = |n: u32| AcceptedOrigin { accepted_tx_ordinal: n, ..row.origin };
        let mut events = [2, 3, 7, 8].into_iter().peekable();
        let mut seen = Vec::new();
        for (seat, until) in [(1, Some(4)), (4, Some(6)), (6, Some(9)), (9, None)] {
            visit_tenure(
                &mut events,
                at(seat),
                until.map(at),
                |n| at(*n),
                |n, _| {
                    seen.push((seat, *n));
                    Ok(())
                },
            )
            .unwrap();
        }
        assert_eq!(seen, [(1, 2), (1, 3), (6, 7), (6, 8)]);
        assert!(events.next().is_none());
        for invalid in [[2, 2], [3, 2], [1, 3], [2, 4]] {
            let mut events = invalid.into_iter().peekable();
            assert!(visit_tenure(&mut events, at(1), Some(at(4)), |n| at(*n), |_, _| Ok(())).is_err());
        }
    }

    #[test]
    fn historical_prover_prefix_allows_later_retirement_but_never_another_lease_or_signer() {
        let (row, ..) = journal_fixture();
        let original = AssignmentRoleRow {
            assignment: row.id(),
            role: AssignmentRoleV2::Prover,
            bond: row.bundle.terms.prover,
            key: [91; PUBKEY_BYTES],
            signature: [92; SIGNATURE_BYTES],
            bundle: row.bundle.id(),
            authorization: AssignmentRoleAuthorizationV2::Initial,
            admission: row.admission_material,
            funding: None,
            lease: row.reservation,
            origin: row.origin,
            retired: false,
        };
        let later = AcceptedOrigin { accepted_tx_ordinal: row.origin.accepted_tx_ordinal + 1, ..row.origin };
        let mut selected = original.clone();
        selected.retired = true;
        assert!(active_at(&selected, original.clone(), later));
        assert!(!active_at(&selected, selected.clone(), later));
        assert!(!active_at(&selected, original.clone(), row.origin));
        let mut wrong = original.clone();
        wrong.lease.digest.0[0] ^= 1;
        assert!(!active_at(&selected, wrong, later));
        let mut wrong = original;
        wrong.key[0] ^= 1;
        assert!(!active_at(&selected, wrong, later));
    }
}
