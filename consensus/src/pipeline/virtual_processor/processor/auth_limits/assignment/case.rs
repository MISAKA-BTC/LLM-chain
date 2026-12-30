//! Object 176 follow-ups. Borrow only the fixed address of an operation
//! after native_static has walked its entire canonical body. The original
//! contract and the accepted carriages determine the rest of the cost.
mod history;
use super::*;
use borsh::BorshDeserialize;
pub(super) use history::draw_inputs;
use misaka_palw_positive_contract::{
    assignment::AssignmentId,
    certification::PositiveCourtAttestationV2,
    identity::{CaseId, PrincipalId, ResultId, principal},
    messages::{PanelWitnessCommit, SourceRequest},
    wire::EvidenceFrame,
};

// Parent and current reads each authenticate a complete bundle. Only
// their own sealed result is shared within a walk. All Open roles remain.
pub(super) const INITIAL_CHECKS: u64 = 2 + 2 + 3;
const INITIAL_FULL_MIN: u64 = 1 + 2; // Open, BindResult in both journals
// Each reader has already authenticated its immutable bundle. A prefix
// compares the signed bytes and links; its own Full inputs remain payable.
const LATER_EVENT_MIN: u64 = 1;
fn replay_floor(sequence: u64) -> Option<u64> {
    sequence.checked_sub(1)?.checked_mul(LATER_EVENT_MIN)?.checked_add(INITIAL_CHECKS + INITIAL_FULL_MIN)
}

// UTXO qualification, rehearsal and selected application each replay the
// mutable Case. Only the one immutable archive, its two Bind signatures
// and the original three Open signatures are shared.
const PAYMENT_PASSES: u64 = 3;
const PAYMENT_ORIGINAL: u64 = 2 + 3;
fn replay_checks(kind: u8, sequence: u64, extra: u64) -> Option<u64> {
    let base =
        if kind == 12 { sequence.checked_sub(1)?.checked_add(PAYMENT_ORIGINAL + INITIAL_FULL_MIN)? } else { replay_floor(sequence)? };
    base.checked_add(extra)
}

pub(super) fn payment_usage(direct: Usage, relay: bool, open: Usage, result: Usage) -> Option<Usage> {
    // Current input scripts can run again at capture after ordinary Full
    // validation. op12 itself carries no outer signature. All three
    // constructions compare the same original C pair to live custody.
    let signatures = PAYMENT_ORIGINAL + if relay { 2 } else { 0 };
    let used = add(direct, direct, Scheme::MlDsa87.cost(), signatures)?;
    let used = add(direct, used, open, 1)?;
    add(direct, used, result, 2)
}

fn initial_usage(direct: Usage, relay: bool, open: Usage, result: Usage) -> Option<Usage> {
    let base = Scheme::MlDsa87.cost().times(INITIAL_CHECKS + if relay { 2 } else { 0 }).ok()?;
    let used = add(direct, base, open, 1)?;
    add(direct, used, result, 2)
}

// Role signature, plus the original purpose and R pair on a relay Open.
// A rotated R2 is counted separately from the selected personal row.
fn join_checks(relay: bool) -> u64 {
    if relay { 4 } else { 1 }
}

// BindResult is already included in the two journal reads above (or
// in draw_usage for scheduled draws). Keep a single cross-check for both
// paths. Each retained Join or partial debit has its own Full inputs.
// The selected archive checks the actual payer, outputs and R2 separately.
pub(super) fn controls(
    state: &PalwChainStateV2,
    id: AssignmentId,
    result: AcceptedOrigin,
    next: u64,
    limit: impl Fn() -> RuleError,
    visit: impl FnMut(Kind, AcceptedOrigin) -> Result<(), RuleError>,
) -> Result<(), RuleError> {
    let frames = (1..next).map(|ordinal| {
        let key = Key::AssignmentJournalFrame { assignment: id, ordinal };
        let Row::AssignmentJournalFrame(frame) =
            PositiveRowsV2::new(state).read(key).map_err(|_| unavailable())?.ok_or_else(unavailable)?.body
        else {
            return Err(unavailable());
        };
        if frame.header.assignment != id || frame.header.ordinal != ordinal {
            return Err(unavailable());
        }
        Ok((frame.header.kind, frame.header.origin))
    });
    visit_controls(frames, result, limit, visit)
}

fn visit_controls(
    frames: impl Iterator<Item = Result<(Kind, AcceptedOrigin), RuleError>>,
    result: AcceptedOrigin,
    limit: impl Fn() -> RuleError,
    mut visit: impl FnMut(Kind, AcceptedOrigin) -> Result<(), RuleError>,
) -> Result<(), RuleError> {
    let mut bound = false;
    for entry in frames {
        let (kind, origin) = entry?;
        match kind {
            Kind::BindResult => {
                if bound || origin != result {
                    return Err(unavailable());
                }
                bound = true;
            }
            Kind::JoinProver | Kind::Settlement => visit(kind, origin)?,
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

struct Target {
    case: CaseId,
    result: Option<ResultId>,
    actor: Option<PrincipalId>,
}

fn first(kind: u8, mut bytes: &[u8]) -> Option<Target> {
    Some(match kind {
        1 => {
            let w = PanelWitnessCommit::deserialize(&mut bytes).ok()?;
            Target { case: w.case, result: Some(w.result), actor: Some(w.author) }
        }
        3 => {
            let request = SourceRequest::deserialize(&mut bytes).ok()?;
            Target { case: request.case, result: None, actor: Some(PrincipalId::deserialize(&mut bytes).ok()?) }
        }
        6 => {
            Target { case: CaseId::deserialize(&mut bytes).ok()?, result: Some(ResultId::deserialize(&mut bytes).ok()?), actor: None }
        }
        _ => return None,
    })
}

// native_static has checked all lengths, tags and EOF. Neither opaque
// evidence nor a variable receipt vector is copied to address a Case.
fn target(kind: u8, mut bytes: &[u8]) -> Option<Target> {
    Some(match kind {
        2 => {
            use kaspa_consensus_core::palw_positive_court_v2::coordinator::native_body::MAX_OPAQUE_BYTES_V2;
            let n = u32::deserialize(&mut bytes).ok()? as usize;
            let frame = EvidenceFrame::decode(bytes.get(..n)?, MAX_OPAQUE_BYTES_V2).ok()?;
            Target { case: frame.header().case, result: Some(frame.header().result), actor: None }
        }
        4 => Target { case: CaseId::deserialize(&mut bytes).ok()?, result: None, actor: None },
        5 => return first(6, bytes), // same Case + Result prefix as Expire
        7 => {
            let vote = PositiveCourtAttestationV2::deserialize(&mut bytes).ok()?;
            Target { case: vote.case, result: Some(vote.result), actor: None }
        }
        12 => {
            AssignmentId::deserialize(&mut bytes).ok()?;
            Target { case: Option::<CaseId>::deserialize(&mut bytes).ok()??, result: None, actor: None }
        }
        _ => return first(kind, bytes),
    })
}

impl Quote<'_> {
    pub(super) fn case(&mut self, kind: u8, raw: &[u8]) -> Result<(), RuleError> {
        // Every valid native spender contributes at least one ML input.
        if self.tx.inputs.is_empty() {
            return Err(self.refuse());
        }
        let Target { case, result, actor } = target(kind, raw.get(5..).ok_or_else(|| self.refuse())?).ok_or_else(|| self.refuse())?;
        let Row::Case(c) = self.row(Key::Case(case))? else { return Err(unavailable()) };
        if result.is_some_and(|expected| c.result != expected) {
            return Err(self.refuse());
        }
        let Row::JournalHead(head) = self.row(Key::JournalHead(case)).map_err(|_| unavailable())? else { return Err(unavailable()) };
        if head.case != case || head.history.origin != c.last_event || head.sequence == 0 {
            return Err(unavailable());
        }
        let Row::Result(r) = self.row(Key::Result(c.result)).map_err(|_| unavailable())? else { return Err(unavailable()) };
        let id = AssignmentId(r.role_assignment.digest);
        if kind == 12 && scan_assignment_continuation_id_v2(raw).map_err(|_| self.refuse())? != id {
            return Err(self.refuse());
        }
        let Row::Assignment(a) = self.row(Key::Assignment(id))? else { return Err(unavailable()) };
        if a.status != (AssignmentStatusV2::Consumed { case, result: c.result })
            || r.result.id() != c.result
            || a.origin != r.role_assignment.origin
        {
            return Err(unavailable());
        }
        if head.sequence == 1 {
            if r.origin != head.history.origin {
                return Err(unavailable());
            }
            if !matches!(kind, 1 | 3 | 6) {
                return Err(self.refuse());
            }
        } else {
            // A lower bound can reject before opening any retained bytes.
            // It cannot price extra inputs or coalesced requests.
            let extra = if kind == 7 {
                AuthBlock::assignment_case_rechecks_v2(self.state, &c, &r, kind)
                    .map_err(|why| if why.kind() == std::io::ErrorKind::InvalidData { self.refuse() } else { unavailable() })?
            } else {
                0
            };
            let floor = replay_checks(kind, head.sequence, extra).ok_or_else(|| self.refuse())?;
            add(self.direct, Usage::default(), Scheme::MlDsa87.cost(), floor).ok_or_else(|| self.refuse())?;
            // P needs separate vote and session pricing. Its floor
            // alone cannot authorize the operation.
            if kind == 7 {
                return Err(self.refuse());
            }
        }
        let Row::AssignmentJournalHead(history) = self.row(Key::AssignmentJournalHead(id)).map_err(|_| unavailable())? else {
            return Err(unavailable());
        };
        if history.assignment != id || history.next_ordinal < 2 {
            return Err(unavailable());
        }
        if history.next_ordinal > TX_MAX.checks {
            return Err(self.refuse());
        }
        let (relay, work, limits) = original(self.processor, self.state, &a)?;
        let open = self.archived_input_cost(a.origin, work)?;
        let result = self.archived_input_cost(r.origin, work)?;
        // initial_usage includes C's original package at checker
        // construction. The archive independently validates A's package.
        let passes = if kind == 12 { PAYMENT_PASSES } else { 1 };
        let used =
            if kind == 12 { payment_usage(self.direct, relay, open, result) } else { initial_usage(self.direct, relay, open, result) }
                .ok_or_else(|| self.refuse())?;
        self.extra = poster_reads(self.direct, used, live_poster_relay(self.state, &a, relay)?, 1).ok_or_else(|| self.refuse())?;
        let worker = if kind == 12 {
            use kaspa_consensus_core::palw_positive_assignment_funds_v2::native_assignment_outpoint_v2;
            let Row::Funding(source) = self.row(Key::Funding(case)).map_err(|_| unavailable())? else { return Err(unavailable()) };
            let Row::AssignmentFunding(poster) = self.row(Key::AssignmentFunding(id)).map_err(|_| unavailable())? else {
                return Err(unavailable());
            };
            let spends = |point| native_assignment_outpoint_v2(point) == self.tx.inputs[0].previous_outpoint;
            let worker = poster.current_outpoint.is_some_and(spends);
            if worker == source.current_outpoint.is_some_and(spends) {
                return Err(self.refuse());
            }
            if relay {
                // The optional output can be ordinary change. A uses
                // index 1, C follows every paid receipt. A real R2 must
                // still qualify at preview, transport and application.
                let count = u32::from_le_bytes(raw.get(134..138).and_then(|b| b.try_into().ok()).ok_or_else(|| self.refuse())?);
                let index = if worker { 1 } else { count };
                let purpose = if worker { Purpose::PosterA } else { Purpose::CaseC };
                let funding = self.output(index);
                if self.tx.outputs.get(index as usize).is_some()
                    && PositiveRowsV2::new(self.state)
                        .read(Key::FundingRelayAuthorization { funding, purpose })
                        .map_err(|_| unavailable())?
                        .is_some()
                {
                    self.relay(purpose, funding, 2, if worker { 2 } else { PAYMENT_PASSES })?;
                }
            }
            worker
        } else {
            false
        };
        let txid = self.tx.id();
        let state = self.state;
        let mut joins = 0u64;
        controls(
            state,
            id,
            r.origin,
            history.next_ordinal,
            || RuleError::TxInIsolationValidationFailed(txid, TxRuleError::AuthorizationResourceLimit),
            |kind, at| {
                if kind == Kind::JoinProver {
                    // check_prover_history_v2 verifies the signed role and,
                    // on a relay Open, initial purpose and the R pair.
                    self.ml(passes * join_checks(relay))?;
                    joins = joins.checked_add(1).ok_or_else(unavailable)?;
                }
                self.full(at, work, 1)
            },
        )?;
        let actor = if kind == 2 {
            // The current frame signature itself is in native_static.
            self.ml(1)?;
            Some(self.frame_author(raw)?)
        } else {
            actor
        };
        if actor.is_some() || joins != 0 {
            for _ in 0..passes {
                self.prover(&a, actor, joins, relay, None, kind == 2)?;
            }
        }
        if head.sequence > 1 {
            let votes = AuthBlock::assignment_worker_rechecks_v2(self.state, &c, &r, worker).map_err(|_| unavailable())?;
            self.ml(votes.checked_mul(passes).ok_or_else(|| self.refuse())?)?;
            let pin = kaspa_consensus_core::palw_positive_journal_chain_v2::CaseJournalPinV2 {
                scope: r.result.scope,
                case,
                result: c.result,
                head,
            };
            self.history(&a, pin, r.origin, limits.ok_or_else(unavailable)?, work, joins, relay, passes)?;
        }
        Ok(())
    }

    fn prover(
        &mut self,
        a: &AssignmentRow,
        actor: Option<PrincipalId>,
        mut joins: u64,
        relay: bool,
        before: Option<AcceptedOrigin>,
        frame: bool,
    ) -> Result<(), RuleError> {
        // Match find_prover_step. A requester may instead be a drawn
        // verifier. Only matching roles authenticate, even if retired.
        let assignment = a.id();
        let mut prefix = Key::AssignmentRole { assignment, role: AssignmentRoleV2::Prover, bond: a.bundle.terms.prover }.encode();
        prefix.truncate(prefix.len().checked_sub(64 + 4).ok_or_else(unavailable)?);
        let state = self.state;
        let route = state.kernel_route_state_v1().ok_or_else(unavailable)?;
        let mut remaining = joins.checked_add(1).ok_or_else(unavailable)?;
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
            let matching = actor == Some(principal(&role.key))
                && before.is_none_or(|at| {
                    kaspa_consensus_core::palw_positive_assignment_funds_v2::assignment_tx_precedes_v2(role.origin, at)
                });
            // The initial role is compared to the exact verified Open.
            // A joined actor still authenticates at each historical event.
            if matching && role.bond != a.bundle.terms.prover {
                self.ml(1)?;
            }
            if matches!(role.authorization, AssignmentRoleAuthorizationV2::Joined(_)) {
                joins = joins.checked_sub(1).ok_or_else(unavailable)?;
                if relay {
                    let Row::AssignmentProverFunding(f) =
                        self.row(Key::AssignmentProverFunding { assignment, prover: role.bond }).map_err(|_| unavailable())?
                    else {
                        return Err(unavailable());
                    };
                    // History checks the current R2 even for retired roles.
                    // find_prover_step independently opens the active pair.
                    let rotated = f.last_settlement.is_some();
                    if before.is_none() && rotated {
                        self.ml(1)?;
                    }
                    if matching && !frame && (!role.retired || before.is_some()) {
                        self.ml(1 + u64::from(rotated))?;
                    }
                }
            }
        }
        if remaining != 0 || joins != 0 {
            return Err(unavailable());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_palw_positive_contract::identity::Digest;

    #[test]
    fn retained_debit_controls_use_their_actual_full_inputs_on_either_side_of_result() {
        let at = |n: u8| AcceptedOrigin {
            accepting_block: NativeHash64([1; 64]),
            carrier_block: NativeHash64([2; 64]),
            carrier_transaction: NativeHash64([n; 64]),
            accepted_tx_ordinal: u32::from(n),
            event_ordinal: 0,
            accepted_daa: 8,
            accepted_blue_score: 7,
        };
        let ml = Scheme::MlDsa87.cost();
        let frames = [(Kind::JoinProver, at(1)), (Kind::Settlement, at(2)), (Kind::BindResult, at(3)), (Kind::Settlement, at(4))];
        let mut seen = Vec::new();
        let mut usage = initial_usage(ml, false, ml, ml).unwrap();
        visit_controls(frames.into_iter().map(Ok), at(3), unavailable, |kind, origin| {
            seen.push((kind, origin));
            if kind == Kind::JoinProver {
                usage = add(ml, usage, ml, join_checks(false)).ok_or_else(unavailable)?;
            }
            // Two literal inputs on each retained control.
            usage = add(ml, usage, ml, 2).ok_or_else(unavailable)?;
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, [frames[0], frames[1], frames[3]]);
        assert_eq!(usage.add_checked(ml).unwrap(), ml.times(18).unwrap());
        assert!(
            visit_controls(frames.into_iter().map(Ok), at(3), unavailable, |_, _| {
                add(ml, usage, ml, 1).map(drop).ok_or_else(unavailable)
            })
            .is_err()
        );
        // Another Full input or an additional live relay cannot fit.
        assert!(add(ml, usage, ml, 1).is_none());
        assert_eq!(join_checks(true), 4);
        let both = poster_reads(ml, initial_usage(ml, true, ml, ml).unwrap(), true, 1).unwrap();
        assert!(add(ml, both, ml, join_checks(true)).is_none());
        // A retained debit is not an alternative Result binding.
        for wrong in [Kind::Settlement, Kind::MetadataReceipt, Kind::Cancel, Kind::Expire, Kind::Open] {
            let mut invalid = frames;
            invalid[2].0 = wrong;
            assert!(visit_controls(invalid.into_iter().map(Ok), at(3), unavailable, |_, _| Ok(())).is_err());
        }
        for extra in [Ok((Kind::BindResult, at(3))), Ok((Kind::MetadataReceipt, at(5))), Err(unavailable())] {
            assert!(visit_controls(frames.into_iter().map(Ok).chain([extra]), at(3), unavailable, |_, _| Ok(())).is_err());
        }
        assert!(visit_controls(frames.into_iter().map(Ok), at(4), unavailable, |_, _| Ok(())).is_err());
    }

    #[test]
    fn initial_case_prices_poster_and_source_packages_separately_at_the_selected_cursor() {
        let ml = Scheme::MlDsa87.cost();
        // A request from the original prover has three inputs and one
        // ledger check. The role is already in the authenticated Open.
        let current = ml.times(4).unwrap();
        let source = initial_usage(current, true, ml, ml).unwrap();
        assert_eq!(source, ml.times(12).unwrap());
        let both = poster_reads(current, source, true, 1).unwrap();
        assert_eq!(current.add_checked(both).unwrap(), ml.times(18).unwrap());
        assert_eq!(poster_reads(current, source, false, 1), Some(source));
        assert!(poster_reads(ml.times(5).unwrap(), source, true, 1).is_none());
        let mut block = AuthBlock::default();
        for price in [current, both] {
            block.reserve(price, Declaration::default()).unwrap().finish().unwrap();
        }
        assert_eq!(block.used(), ml.times(18).unwrap());
    }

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
    fn later_case_targets_bind_frame_vote_response_and_optional_settlement_subjects() {
        let case = CaseId(Digest([3; 64]));
        let result = ResultId(Digest([4; 64]));
        let mut ids = Vec::from([3; 64]);
        ids.extend([4; 64]);
        let mut frame = Vec::from((misaka_palw_positive_contract::wire::EVIDENCE_HEADER_BYTES as u32 + 1).to_le_bytes());
        frame.extend_from_slice(b"PC2R1EVD");
        frame.extend_from_slice(&ids);
        frame.extend([0; 2 * 64 + 8]);
        frame.extend(1u64.to_le_bytes());
        frame.extend([1, 0, 0, 0, 8]);
        let mut vote = vec![2, 0, 1, 0];
        vote.extend([0; 4 * 64]);
        vote.extend([4; 64]);
        vote.extend([3; 64]);
        vote.resize(misaka_palw_positive_contract::certification::POSITIVE_ATTESTATION_BYTES_V2, 0);
        for (op, bytes) in [(2, &frame), (5, &ids), (7, &vote)] {
            let t = target(op, bytes).unwrap();
            assert_eq!((t.case, t.result), (case, Some(result)));
            assert!(target(op, &bytes[..bytes.len() - 1]).is_none());
        }
        let response = target(4, &ids).unwrap();
        assert_eq!((response.case, response.result), (case, None));
        let mut settlement = vec![1; 64];
        settlement.push(1);
        settlement.extend([3; 64]);
        assert_eq!(target(12, &settlement).unwrap().case, case);
        settlement[64] = 0;
        assert!(target(12, &settlement).is_none());
        frame[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(target(2, &frame).is_none());
    }

    #[test]
    fn initial_case_roles_relay_and_original_full_reads_share_one_ceiling() {
        let ml = Scheme::MlDsa87.cost();
        // Two direct panel checks, two transaction inputs, three extra
        // Open inputs and one matching role fill the same envelope.
        let direct = ml.times(4).unwrap();
        let open = ml.times(4).unwrap();
        let extra = initial_usage(direct, false, open, ml).unwrap();
        let with_role = add(direct, extra, ml, 1).unwrap();
        assert!(add(direct, with_role, ml, 1).is_none());
        let mut meter = AuthBlock::default();
        for cost in [direct, with_role] {
            meter.reserve(cost, Declaration::default()).unwrap().finish().unwrap();
        }
        assert_eq!(meter.used(), ml.times(18).unwrap());
        assert!(initial_usage(direct, false, open, ml.times(2).unwrap()).is_none());
        assert!(initial_usage(direct, true, open, ml).is_none());
        let drawn = ml.times(2).unwrap();
        let extra = initial_usage(drawn, true, ml, ml).unwrap();
        let both = poster_reads(drawn, extra, true, 1).unwrap();
        assert_eq!(drawn.add_checked(both).unwrap(), ml.times(16).unwrap());
        assert!(add(drawn, both, ml, 3).is_none());
        let dual = kaspa_consensus_core::pq_accounts::auth_limits::dual();
        let expiry = initial_usage(direct, false, dual, ml).unwrap();
        assert_eq!(direct.add_checked(expiry).unwrap().auth_bytes, 130_922);
        assert!(add(direct, expiry, ml, 1).is_none());
        assert!(initial_usage(direct, false, ml, dual).is_none());
    }

    #[test]
    fn literal_case_inputs_still_bound_the_walk_after_matching_signed_prefixes() {
        let ml = Scheme::MlDsa87.cost();
        assert_eq!(replay_floor(0), None);
        assert_eq!(replay_floor(u64::MAX), None);
        assert_eq!(replay_floor(1), Some(10));
        assert_eq!(replay_floor(2), Some(11));
        assert!(add(ml, Usage::default(), ml, replay_floor(2).unwrap()).is_some());
        assert!(add(ml, Usage::default(), ml, replay_floor(9).unwrap()).is_none());
        assert!(add(ml, Usage::default(), ml, replay_checks(7, 1, 15).unwrap()).is_none());
        assert_eq!(replay_checks(7, 3, 19), Some(31));
        assert_eq!(replay_checks(12, 3, 6), Some(16));
        assert_eq!(replay_checks(12, 2, u64::MAX), None);
    }
}
