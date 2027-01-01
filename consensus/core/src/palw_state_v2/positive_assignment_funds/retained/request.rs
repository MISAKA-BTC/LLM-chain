//! Reopen a retained op3 with the incumbent at the carrier, or an actual
//! drawn verifier. Capital and admission still require the execution prefix.
pub(super) mod seats;
use super::*;
use crate::{
    palw_positive_certification_v2::PositiveCertificationDrawMetaV2,
    palw_state_v2::{
        positive_assignment_case::assigned_prover_rows_v2, positive_assignment_certification::drawn_requester_v2,
        positive_assignment_verifiers::AssignmentVerifierCandidatesV2,
    },
};
use misaka_palw_positive_contract::{
    assignment::{AssignmentRoleV2, rows::AssignmentRoleAuthorizationV2},
    identity::{SIGNATURE_BYTES, principal},
    messages::SourceRequest,
};

pub(super) struct Authority<'a> {
    pub lookup: &'a dyn Fn(&PalwBondKeyV2) -> Option<&'a PalwBondStateV2>,
    pub initial: NativeOutpoint,
    pub limits: ProverLimits,
    pub seats: seats::Seats<'a>,
    pub draw: Option<PositiveCertificationDrawMetaV2>,
    pub decided: Option<u64>,
}

// The role table is ordered by outpoint, not by admission. Never select
// by today's retired bit, or by author before determining the incumbent.
fn replaces(at: AcceptedOrigin, prior: Option<AcceptedOrigin>, candidate: AcceptedOrigin) -> io::Result<bool> {
    if assignment_tx_precedes_v2(at, candidate) {
        return Ok(false);
    }
    if !assignment_tx_precedes_v2(candidate, at) {
        return Err(different());
    }
    match prior {
        None => Ok(true),
        Some(p) if assignment_tx_precedes_v2(p, candidate) => Ok(true),
        Some(p) if assignment_tx_precedes_v2(candidate, p) => Ok(false),
        _ => Err(different()),
    }
}

impl RetainedCaseFundingV2<'_> {
    // Reuse the original roster walk for source requests and witness
    // openings. A later Join cannot extend the prior packet deadline.
    pub(super) fn incumbent(
        &mut self,
        at: AcceptedOrigin,
        signatures: u64,
    ) -> io::Result<(NativeOutpoint, [u8; PUBKEY_BYTES], AcceptedMaterial, ProverLimits)> {
        let auth = &self.authority;
        let assignment = self.binding.assignment;
        let max = self.original.assignment_policy.max_role_candidates;
        let schedule = &self.original.native_preimages.source_policy.work;
        let cost = schedule.court_operation_work(signatures, u64::from(max), 0, 0).map_err(|_| unavailable())?;
        self.work = self.work.checked_sub(cost).ok_or_else(unavailable)?;
        let mut prefix = NativeRowKey::AssignmentRole { assignment, role: AssignmentRoleV2::Prover, bond: auth.initial }.encode();
        prefix.truncate(prefix.len() - 68);
        let mut previous = None;
        let mut active = None;
        for (i, (k, raw)) in assigned_prover_rows_v2(self.aux, prefix).enumerate() {
            if i >= max as usize {
                return Err(different());
            }
            let cost = schedule.court_body_work(raw.len() as u64).map_err(|_| unavailable())?;
            self.work = self.work.checked_sub(cost).ok_or_else(unavailable)?;
            let NativeRowBody::AssignmentRole(role) = NativeRowValue::decode(k, raw).map_err(|_| different())?.body else {
                return Err(different());
            };
            if role.assignment != assignment || role.role != AssignmentRoleV2::Prover {
                return Err(different());
            }
            if replaces(at, previous, role.origin)? {
                previous = Some(role.origin);
                let limits = match &role.authorization {
                    AssignmentRoleAuthorizationV2::Initial if role.bond == auth.initial => auth.limits,
                    AssignmentRoleAuthorizationV2::Joined(j) if role.bond == j.prover => ProverLimits::joined(j),
                    _ => return Err(different()),
                };
                active = Some((role.bond, role.key, role.admission, limits));
            }
        }
        active.ok_or_else(different)
    }

    pub(super) fn request_key(&mut self, at: AcceptedOrigin, requester: PrincipalId) -> io::Result<[u8; PUBKEY_BYTES]> {
        let (bond, key, _, limits) = self.incumbent(at, 1)?;
        let auth = &self.authority;
        if at.accepted_daa < limits.before_daa && principal(&key) == requester {
            let registered = (auth.lookup)(&PalwBondKeyV2(native_assignment_outpoint_v2(bond))).ok_or_else(unavailable)?;
            if registered.pubkey.as_slice() != key.as_slice() {
                return Err(different());
            }
            return Ok(key);
        }

        // A later outcome does not erase an earlier request. The precise
        // order within the decision DAA is enforced by native prefix replay.
        let draw = auth.draw.ok_or_else(different)?;
        if !draw.origin.visible_at_v2(at.accepting_block, at.accepted_daa, at.accepted_blue_score)
            || at.accepted_daa > draw.deadline_daa
            || auth.decided.is_some_and(|daa| daa < at.accepted_daa)
        {
            return Err(different());
        }
        let schedule = &self.original.native_preimages.source_policy.work;
        let work = (auth.seats.len() as u64).checked_mul(schedule.per_control).ok_or_else(unavailable)?;
        self.work = self.work.checked_sub(work).ok_or_else(unavailable)?;
        drawn_requester_v2(auth.seats.members(), requester).map_err(|_| different())
    }
}

pub(super) fn authenticate(
    request: &SourceRequest,
    units: u64,
    requester: PrincipalId,
    key: &[u8; PUBKEY_BYTES],
    signature: &[u8; SIGNATURE_BYTES],
) -> io::Result<()> {
    if principal(key) != requester {
        return Err(different());
    }
    request.authenticate(units, key, signature).map_err(|_| different())
}

#[cfg(test)]
mod tests {
    use super::super::tests::event;
    use super::*;

    #[test]
    fn retained_request_incumbent_follows_transaction_order_even_after_retirement() {
        let at = event(4).origin;
        let first = event(1).origin;
        let joined = event(2).origin;
        assert!(replaces(at, None, joined).unwrap());
        assert!(replaces(at, Some(first), joined).unwrap());
        assert!(!replaces(at, Some(joined), first).unwrap());
        assert!(!replaces(at, Some(first), event(5).origin).unwrap());
        assert!(replaces(at, Some(first), at).is_err());
        let mut sibling = joined;
        sibling.accepting_block.0[0] ^= 1;
        assert!(replaces(at, None, sibling).is_err());
    }
}
