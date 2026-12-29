//! Object 176 follow-ups. Borrow only the fixed address of an operation
//! after native_static has walked its entire canonical body. The original
//! contract and the accepted carriages determine the rest of the cost.
use super::*;
use borsh::BorshDeserialize;
use misaka_palw_positive_contract::{
    assignment::AssignmentId,
    identity::{CaseId, PrincipalId, ResultId, principal},
    messages::{PanelWitnessCommit, SourceRequest},
};

// Parent pin + prepare_case_subject each read a signed bundle. Rebuilding
// the checker authenticates the three Open roles, payer, and miner twice
// (PreparedCheck::authenticate and ContractCourtV2::new).
pub(super) const INITIAL_CHECKS: u64 = 2 + 2 + 3 + 1 + 2;
const INITIAL_FULL_MIN: u64 = 1 + 2; // Open, BindResult in both journals
// Loading each subsequent carriage checks a prefix pin and Full inputs.
// NativeAssignedArchiveV2::check_carriage reopens that signed prefix.
const LATER_EVENT_MIN: u64 = 2 + 1 + 2;
// Two certification sessions, each opening the bundle at creation,
// ensure_current, and check_session. Attest reads one more bundle and
// advance rechecks the newly accepted vote. Excludes any old votes.
const ATTEST_EXTRA_MIN: u64 = 2 * (2 + 2 + 2) + 2 + 1;

fn replay_floor(sequence: u64) -> Option<u64> {
    sequence.checked_sub(1)?.checked_mul(LATER_EVENT_MIN)?.checked_add(INITIAL_CHECKS + INITIAL_FULL_MIN)
}

fn initial_usage(direct: Usage, relay: bool, open: Usage, result: Usage) -> Option<Usage> {
    let base = Scheme::MlDsa87.cost().times(INITIAL_CHECKS + if relay { 2 } else { 0 }).ok()?;
    let used = add(direct, base, open, 1)?;
    add(direct, used, result, 2)
}

// BindResult is already included in the two journal reads above (or
// in draw_usage for scheduled draws). Keep a single cross-check for both
// paths. Each accepted Join carries its own Full inputs.
pub(super) fn controls(
    state: &PalwChainStateV2,
    id: AssignmentId,
    result: AcceptedOrigin,
    next: u64,
    limit: impl Fn() -> RuleError,
    mut visit: impl FnMut(AcceptedOrigin) -> Result<(), RuleError>,
) -> Result<(), RuleError> {
    let mut bound = false;
    for ordinal in 1..next {
        let key = Key::AssignmentJournalFrame { assignment: id, ordinal };
        let Row::AssignmentJournalFrame(frame) =
            PositiveRowsV2::new(state).read(key).map_err(|_| unavailable())?.ok_or_else(unavailable)?.body
        else {
            return Err(unavailable());
        };
        if frame.header.assignment != id || frame.header.ordinal != ordinal {
            return Err(unavailable());
        }
        match frame.header.kind {
            Kind::BindResult => {
                if bound || frame.header.origin != result {
                    return Err(unavailable());
                }
                bound = true;
            }
            Kind::JoinProver => visit(frame.header.origin)?,
            // Keep the same unassigned carriage boundary as
            // load_positive_assignment_carriage_v2.
            Kind::MetadataReceipt => return Err(unavailable()),
            _ => return Err(limit()),
        }
    }
    if !bound {
        return Err(unavailable());
    }
    Ok(())
}

struct First {
    case: CaseId,
    result: Option<ResultId>,
    actor: Option<PrincipalId>,
}

fn first(kind: u8, mut bytes: &[u8]) -> Option<First> {
    Some(match kind {
        1 => {
            let w = PanelWitnessCommit::deserialize(&mut bytes).ok()?;
            First { case: w.case, result: Some(w.result), actor: Some(w.author) }
        }
        3 => {
            let request = SourceRequest::deserialize(&mut bytes).ok()?;
            First { case: request.case, result: None, actor: Some(PrincipalId::deserialize(&mut bytes).ok()?) }
        }
        6 => First { case: CaseId::deserialize(&mut bytes).ok()?, result: Some(ResultId::deserialize(&mut bytes).ok()?), actor: None },
        _ => return None,
    })
}

impl Quote<'_> {
    pub(super) fn case(&mut self, kind: u8, raw: &[u8]) -> Result<(), RuleError> {
        // Every valid native spender contributes at least one ML input.
        if self.tx.inputs.is_empty() {
            return Err(self.refuse());
        }
        match kind {
            2 | 4 | 5 => {
                // A frame or Finish requires a committed witness. A response
                // requires a committed request. Both carry two prior checks.
                // The frame also reauthenticates the retained panel witness.
                self.ml(replay_floor(2).ok_or_else(|| self.refuse())? + 2 + u64::from(kind == 2))?;
                return Err(self.refuse());
            }
            7 => {
                self.ml(INITIAL_CHECKS + INITIAL_FULL_MIN + ATTEST_EXTRA_MIN)?;
                return Err(self.refuse());
            }
            _ => {}
        }
        let First { case, result, actor } = first(kind, raw.get(5..).ok_or_else(|| self.refuse())?).ok_or_else(|| self.refuse())?;
        let Row::Case(c) = self.row(Key::Case(case))? else { return Err(unavailable()) };
        if result.is_some_and(|expected| c.result != expected) {
            return Err(self.refuse());
        }
        let Row::JournalHead(head) = self.row(Key::JournalHead(case)).map_err(|_| unavailable())? else { return Err(unavailable()) };
        if head.case != case || head.history.origin != c.last_event || head.sequence == 0 {
            return Err(unavailable());
        }
        if head.sequence != 1 {
            // Not even one extra event fits. A future larger limit must
            // account for each historical operation, not only this floor.
            self.ml(replay_floor(head.sequence).ok_or_else(|| self.refuse())?)?;
            return Err(self.refuse());
        }
        let Row::Result(r) = self.row(Key::Result(c.result)).map_err(|_| unavailable())? else { return Err(unavailable()) };
        let id = AssignmentId(r.role_assignment.digest);
        let Row::Assignment(a) = self.row(Key::Assignment(id))? else { return Err(unavailable()) };
        let Row::AssignmentJournalHead(history) = self.row(Key::AssignmentJournalHead(id)).map_err(|_| unavailable())? else {
            return Err(unavailable());
        };
        if a.status != (AssignmentStatusV2::Consumed { case, result: c.result })
            || r.result.id() != c.result
            || r.origin != head.history.origin
            || a.origin != r.role_assignment.origin
            || history.assignment != id
            || history.next_ordinal < 2
        {
            return Err(unavailable());
        }
        if history.next_ordinal > TX_MAX.checks {
            return Err(self.refuse());
        }
        let (relay, work) = original(self.processor, self.state, &a)?;
        let open = self.archived_input_cost(a.origin, work)?;
        let result = self.archived_input_cost(r.origin, work)?;
        self.extra = initial_usage(self.direct, relay, open, result).ok_or_else(|| self.refuse())?;
        let txid = self.tx.id();
        let state = self.state;
        controls(
            state,
            id,
            r.origin,
            history.next_ordinal,
            || RuleError::TxInIsolationValidationFailed(txid, TxRuleError::AuthorizationResourceLimit),
            |at| self.full(at, work, 1),
        )?;
        if let Some(actor) = actor {
            self.prover(&a, actor, history.next_ordinal, relay)?;
        }
        Ok(())
    }

    fn prover(&mut self, a: &AssignmentRow, actor: PrincipalId, bound: u64, relay: bool) -> Result<(), RuleError> {
        // Match find_prover_step. A requester may instead be a drawn
        // verifier. Only matching roles authenticate, even if retired.
        let assignment = a.id();
        let mut prefix = Key::AssignmentRole { assignment, role: AssignmentRoleV2::Prover, bond: a.bundle.terms.prover }.encode();
        prefix.truncate(prefix.len().checked_sub(64 + 4).ok_or_else(unavailable)?);
        let state = self.state;
        let route = state.kernel_route_state_v1().ok_or_else(unavailable)?;
        let mut remaining = bound; // at most one original + one per Join
        for ((table, key), value) in route.aux.range((KERNEL_AUX_TABLE, prefix.clone())..) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            remaining = remaining.checked_sub(1).ok_or_else(unavailable)?;
            let Row::AssignmentRole(role) = NativeRowValue::decode(key, value).map_err(|_| unavailable())?.body else {
                return Err(unavailable());
            };
            if role.assignment != assignment || role.role != AssignmentRoleV2::Prover {
                return Err(unavailable());
            }
            if principal(&role.key) != actor {
                continue;
            }
            self.ml(1)?;
            if relay && !role.retired && matches!(role.authorization, AssignmentRoleAuthorizationV2::Joined(_)) {
                let Row::AssignmentProverFunding(f) =
                    self.row(Key::AssignmentProverFunding { assignment, prover: role.bond }).map_err(|_| unavailable())?
                else {
                    return Err(unavailable());
                };
                self.ml(1 + u64::from(f.last_settlement.is_some()))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_palw_positive_contract::identity::Digest;

    #[test]
    fn first_case_quote_uses_fixed_subject_and_requester_before_the_signature() {
        let mut request = vec![2, 0, 1, 0];
        request.extend([3; 64]);
        request.extend([4; 128]);
        request.push(0);
        request.extend(0u64.to_le_bytes());
        request.extend(1u64.to_le_bytes());
        request.extend([5; 64]);
        assert!(first(3, &request[..request.len() - 1]).is_none());
        request.extend([6; SIGNATURE_BYTES]);
        let target = first(3, &request).unwrap();
        assert_eq!(target.case, CaseId(Digest([3; 64])));
        assert_eq!(target.result, None);
        assert_eq!(target.actor, Some(PrincipalId(Digest([5; 64]))));
        let mut witness = vec![2, 0, 1, 0];
        witness.extend([1; 3 * 64]);
        witness.extend([3; 64]);
        witness.extend([4; 64]);
        witness.extend([5; 64]);
        witness.extend([0; 4 + 1 + 4 * 64]);
        let target = first(1, &witness).unwrap();
        assert_eq!(target.case, CaseId(Digest([3; 64])));
        assert_eq!(target.result, Some(ResultId(Digest([4; 64]))));
        assert_eq!(target.actor, Some(PrincipalId(Digest([5; 64]))));
        let expire = first(6, &request[4..4 + 128]).unwrap();
        assert_eq!(expire.case, target.case);
        assert_eq!(expire.result, target.result);
        assert!(expire.actor.is_none());
        for other in [0, 2, 4, 5, 7, 8] {
            assert!(first(other, &request).is_none());
        }
    }

    #[test]
    fn initial_case_roles_relay_and_original_full_reads_share_one_ceiling() {
        let ml = Scheme::MlDsa87.cost();
        // Two direct panel checks and two transaction inputs. The same
        // accepted Result is checked by each of two distinct readers.
        let direct = ml.times(4).unwrap();
        let extra = initial_usage(direct, false, ml, ml).unwrap();
        let with_role = add(direct, extra, ml, 1).unwrap();
        assert!(add(direct, with_role, ml, 1).is_none());
        let mut meter = AuthBlock::default();
        for cost in [direct, with_role] {
            meter.reserve(cost, Declaration::default()).unwrap().finish().unwrap();
        }
        assert_eq!(meter.used(), ml.times(18).unwrap());
        assert!(initial_usage(direct, false, ml, ml.times(2).unwrap()).is_none());
        assert!(initial_usage(direct, true, ml, ml).is_none());
        // A drawn requester pays no additional prover role check.
        let drawn = ml.times(3).unwrap();
        let extra = initial_usage(drawn, true, ml, ml).unwrap();
        assert_eq!(drawn.add_checked(extra).unwrap(), ml.times(18).unwrap());
        assert!(add(drawn, extra, ml, 1).is_none());
        let dual = kaspa_consensus_core::pq_accounts::auth_limits::dual();
        // An Expire with a dual Open needs 130,922 bytes. The same
        // dual on BindResult is read twice, so the price no longer fits.
        let expiry = initial_usage(ml, false, dual, ml).unwrap();
        assert_eq!(ml.add_checked(expiry).unwrap().auth_bytes, 130_922);
        assert!(add(ml, expiry, ml, 1).is_none());
        assert!(initial_usage(ml, false, ml, dual).is_none());
    }

    #[test]
    fn additional_case_prefix_or_attestation_alone_exhausts_native_capacity() {
        let ml = Scheme::MlDsa87.cost();
        assert_eq!(replay_floor(0), None);
        assert_eq!(replay_floor(u64::MAX), None);
        assert_eq!(replay_floor(1), Some(13));
        assert_eq!(replay_floor(2), Some(18));
        assert!(add(ml, Usage::default(), ml, replay_floor(2).unwrap()).is_none());
        assert!(add(ml, Usage::default(), ml, replay_floor(1).unwrap() + ATTEST_EXTRA_MIN).is_none());
    }
}
