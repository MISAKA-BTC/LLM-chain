//! Original Open identities. Reconstruct the live writer's three initial
//! rows from the literal carrier and its pre-event registry. No later role,
//! recipient or signature supplied by a settlement can replace these.
use super::*;
use misaka_palw_positive_contract::identity::{PrincipalId, principal};

/// An identity, not a service receipt. Neither a successful Result nor an
/// authenticated legacy Open establishes a fixed metadata fee.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::palw_state_v2) struct OriginalServiceV2 {
    pub provider: PrincipalId,
    pub recipient: Digest,
}

fn role_bond(row: &AssignmentRow, role: AssignmentRoleV2) -> NativeOutpoint {
    let terms = &row.bundle.terms;
    match role {
        AssignmentRoleV2::Poster => terms.poster,
        AssignmentRoleV2::Worker => terms.worker,
        AssignmentRoleV2::Prover => terms.prover,
    }
}

pub(in crate::palw_state_v2) fn role_image(
    row: &AssignmentRow,
    role: AssignmentRoleV2,
    key: &[u8],
    signature: &[u8],
) -> Result<AssignmentRoleRow, PalwStateV2Error> {
    let bond = role_bond(row, role);
    if role == AssignmentRoleV2::Worker && key != row.worker_key.as_slice() {
        return Err(refusal("initial worker differs from the Open registry"));
    }
    Ok(AssignmentRoleRow {
        assignment: row.id(),
        role,
        bond,
        key: key.try_into().map_err(refusal)?,
        signature: signature.try_into().map_err(refusal)?,
        bundle: row.bundle.id(),
        authorization: AssignmentRoleAuthorizationV2::Initial,
        admission: row.admission_material,
        funding: (role == AssignmentRoleV2::Poster).then_some(row.admission_material),
        lease: row.reservation,
        origin: row.origin,
        retired: false,
    })
}

pub(in crate::palw_state_v2) fn original_role(
    prefix: &PalwChainStateV2,
    row: &AssignmentRow,
    role: AssignmentRoleV2,
    signatures: &mut &[u8],
    missing: impl FnOnce() -> PalwStateV2Error,
) -> Result<AssignmentRoleRow, PalwStateV2Error> {
    let bond = role_bond(row, role);
    let bond = prefix.bond(&native_bond(bond)).ok_or_else(missing)?;
    let (signature, rest) = (*signatures).split_at_checked(SIGNATURE_BYTES).ok_or_else(|| refusal("truncated Open signature"))?;
    *signatures = rest;
    role_image(row, role, bond.pubkey.as_slice(), signature)
}

pub(in crate::palw_state_v2) fn check_image(
    mut expected: AssignmentRoleRow,
    selected: &AssignmentRoleRow,
    payer: &AssignmentFundingRow,
) -> Result<(), PalwStateV2Error> {
    // A prover's retirement can advance independently of the original
    // consent. The source and poster never change hands through a join.
    if expected.role == AssignmentRoleV2::Prover {
        expected.retired = selected.retired;
    }
    if expected != *selected
        || (expected.role == AssignmentRoleV2::Poster
            && (expected.signature != payer.payer_signature || expected.key != payer.payer_key))
    {
        return Err(refusal("selected role or payer differs from original Open"));
    }
    Ok(())
}

/// Partial payments advance the balance and cursor, not the original
/// source, immutable limits, split, custody or the poster's consent.
pub(in crate::palw_state_v2) fn same_poster_source_v2(original: &AssignmentFundingRow, now: &AssignmentFundingRow) -> bool {
    original.assignment == now.assignment
        && original.authorization == now.authorization
        && original.payer_key == now.payer_key
        && original.payer_signature == now.payer_signature
        && original.funding_origin == now.funding_origin
        && original.original_outpoint == now.original_outpoint
        && original.initial_locked == now.initial_locked
        && original.worker.initial == now.worker.initial
        && original.fee.initial == now.fee.initial
        && original.capital.initial == now.capital.initial
        && original.surplus.initial == now.surplus.initial
        && original.reservation == now.reservation
        && original.liability == now.liability
}

/// The Case checker authenticates the decoded signatures against the
/// original binding. The unused path authenticates the same rows in its
/// role census. Here compare their *exact* bytes and immutable obligations.
pub(in crate::palw_state_v2) fn selected_service_v2(
    selected: &PalwChainStateV2,
    prefix: &PalwChainStateV2,
    row: &AssignmentRow,
    funding: &AssignmentFundingRow,
    mut signatures: &[u8],
) -> Result<(OriginalServiceV2, AssignmentRoleRow), PalwStateV2Error> {
    let rows = PositiveRowsV2::new(selected);
    let mut read = |role| {
        let expected = original_role(prefix, row, role, &mut signatures, missing_assignment_history)?;
        let key = NativeRowKey::AssignmentRole { assignment: row.id(), role, bond: expected.bond };
        let Some(NativeRowBody::AssignmentRole(original)) = rows.read(key).map_err(refusal)?.map(|v| v.body) else {
            return Err(missing_assignment_history());
        };
        check_image(expected, &original, funding)?;
        Ok(original)
    };
    read(AssignmentRoleV2::Poster)?;
    read(AssignmentRoleV2::Worker)?;
    let prover = read(AssignmentRoleV2::Prover)?;
    Ok((
        OriginalServiceV2 {
            provider: principal(&row.worker_key),
            recipient: Digest(kaspa_hashes::blake2b_512_address_payload(&row.worker_key).as_bytes()),
        },
        prover,
    ))
}

/// The role census of the closing fold has checked each signature. Bind
/// those selected rows to the literal Open once more, including after any
/// partial payment that may have advanced the poster's current outpoint.
pub(in crate::palw_state_v2) fn closing_service_v2(
    state: &PalwChainStateV2,
    row: &AssignmentRow,
    funding: &AssignmentFundingRow,
    material: &AssignmentAdmissionMaterialV2,
    open: &NativeAcceptedCaseCarriageV2,
) -> Result<OriginalServiceV2, PalwStateV2Error> {
    let tx = open.transaction();
    let body = tx.payload.strip_prefix(&[1, 0, 176]).ok_or_else(missing_assignment_history)?;
    let prefix = open.prefix_state().map_err(|_| missing_assignment_history())?;
    NativeAssignmentRulesV2::from_original_material_data_v2(row, material).map_err(refusal)?;
    let signatures = material.priced_role_signatures_v2(row, body).map_err(refusal)?;
    check_poster_open_v2(state, open, row, funding)?;
    crate::palw_positive_assignment_funds_v2::check_archived_assignment_funding_v2(&row.bundle, funding, tx, &material.money)
        .map_err(refusal)?;
    selected_service_v2(state, prefix, row, funding, signatures).map(|(service, _)| service)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture;

    #[test]
    fn poster_identity_survives_a_new_cursor_but_never_a_resplit_or_another_source() {
        let (_, original, ..) = journal_fixture();
        let mut now = original.clone();
        now.current_outpoint = None;
        now.last_settlement = Some(original.reservation);
        assert!(same_poster_source_v2(&original, &now));
        now.original_outpoint.index ^= 1;
        assert!(!same_poster_source_v2(&original, &now));
        now.original_outpoint = original.original_outpoint;
        now.worker.initial -= 1;
        now.fee.initial += 1;
        assert!(!same_poster_source_v2(&original, &now));
    }

    #[test]
    fn original_worker_requires_the_open_key_signature_and_reservation_even_after_rotation() {
        let (row, funding, ..) = journal_fixture();
        let signature = [9; SIGNATURE_BYTES];
        let worker = |key: &[u8]| role_image(&row, AssignmentRoleV2::Worker, key, &signature);
        let actual = worker(&row.worker_key).unwrap();
        assert!(worker(&funding.payer_key).is_err());
        assert!(check_image(actual.clone(), &actual, &funding).is_ok());
        let mut wrong = actual.clone();
        wrong.signature[0] ^= 1;
        assert!(check_image(actual.clone(), &wrong, &funding).is_err());
        let mut wrong = actual.clone();
        wrong.lease.digest.0[0] ^= 1;
        assert!(check_image(actual.clone(), &wrong, &funding).is_err());
        let mut wrong = actual.clone();
        wrong.retired = true;
        assert!(check_image(actual, &wrong, &funding).is_err());
    }

    #[test]
    fn only_initial_prover_retirement_can_change_without_replacing_the_consent() {
        let (row, mut funding, ..) = journal_fixture();
        let prover = role_image(&row, AssignmentRoleV2::Prover, &[8; PUBKEY_BYTES], &[7; SIGNATURE_BYTES]).unwrap();
        let mut retired = prover.clone();
        retired.retired = true;
        assert!(check_image(prover.clone(), &retired, &funding).is_ok());
        retired.admission.digest.0[0] ^= 1;
        assert!(check_image(prover, &retired, &funding).is_err());
        let payer = role_image(&row, AssignmentRoleV2::Poster, &funding.payer_key, &funding.payer_signature).unwrap();
        assert!(check_image(payer.clone(), &payer, &funding).is_ok());
        funding.payer_signature[0] ^= 1;
        assert!(check_image(payer.clone(), &payer, &funding).is_err());
    }
}
