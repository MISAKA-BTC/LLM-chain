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

// Full capture and ordinary validation each check current inputs.
// Rehearsal and application each authenticate current literal signatures
// and replay mutable history. Only op12 adds a separate UTXO preview.
const CASE_PASSES: u64 = 2;
const PAYMENT_PASSES: u64 = CASE_PASSES + 1;
const ORIGINAL: u64 = 2 + 3; // immutable Result, consent and Open roles
const INITIAL_FULL_MIN: u64 = 1 + 2; // Open, BindResult in both journals
pub(super) fn scheduled_probes(release: bool) -> u64 {
    if release { 2 } else { 4 }
}

// Quote only the locked prefix. When the last payment drains it,
// ordinary change is unrelated even if a pending row names that index.
fn payment_needs_relay(locked: u64, outputs: &[kaspa_consensus_core::tx::TransactionOutput], index: u32) -> Option<bool> {
    if locked == 0 || index == 0 {
        return None;
    }
    let prefix = outputs.get(..index as usize)?;
    let left = prefix.iter().try_fold(locked, |n, output| n.checked_sub(output.value))?;
    if left == 0 {
        return Some(false);
    }
    (outputs.get(index as usize)?.value == left).then_some(true)
}

fn replay_floor(sequence: u64) -> Option<u64> {
    sequence.checked_sub(1)?.checked_add(ORIGINAL + INITIAL_FULL_MIN)
}

// The selected reader authenticates the original C pair exactly once.
// The retained scripts are not shared across the two Result journals.
pub(super) fn initial_usage(direct: Usage, relay: bool, open: Usage, result: Usage) -> Option<Usage> {
    let signatures = ORIGINAL + if relay { 2 } else { 0 };
    let used = add(direct, direct, Scheme::MlDsa87.cost(), signatures)?;
    let used = add(direct, used, open, 1)?;
    add(direct, used, result, 2)
}

// The original R pair includes its purpose signature. Each distinct
// personal debit also reopens its own pending and bound R2 pair.
fn join_checks(relay: bool) -> u64 {
    if relay { 3 } else { 1 }
}

fn rotation_checks(original: NativeOutpoint, current: NativeOutpoint, predecessor: NativeOutpoint) -> Option<u64> {
    if current == original || current == predecessor {
        return None;
    }
    // Admission and retention can share one debit or use one each.
    Some(if predecessor == original { 2 } else { 4 })
}

// BindResult is already included in the two journal reads above (or
// in draw_usage for scheduled draws). Keep a single cross-check for both
// paths. Each retained Join or partial debit has its own Full inputs.
// The selected archive checks the actual payer, outputs and R2 separately.
pub(super) fn controls(
    state: &PalwChainStateV2,
    id: AssignmentId,
    open: AcceptedOrigin,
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
    visit_controls(frames, open, result, limit, visit)
}

fn visit_controls(
    frames: impl Iterator<Item = Result<(Kind, AcceptedOrigin), RuleError>>,
    open: AcceptedOrigin,
    result: AcceptedOrigin,
    limit: impl Fn() -> RuleError,
    mut visit: impl FnMut(Kind, AcceptedOrigin) -> Result<(), RuleError>,
) -> Result<(), RuleError> {
    let mut bound = false;
    let mut prior = (Kind::Open, open);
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
            // Quote the second Full read at the actual transaction.
            // The archive checks the literal purpose and the child's own
            // prefix. Do not count a second prover or a new role signature.
            Kind::MetadataReceipt => {
                if !matches!(prior.0, Kind::Open | Kind::JoinProver)
                    || prior.1.event_ordinal != 0 || origin.event_ordinal == 0
                    || (AcceptedOrigin { event_ordinal: 0, ..origin }) != prior.1
                {
                    return Err(unavailable());
                }
                visit(kind, prior.1)?;
            }
            _ => return Err(limit()),
        }
        prior = (kind, origin);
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
    pub(super) fn case(&mut self, kind: u8, raw: &[u8], meter: &AuthBlock) -> Result<(), RuleError> {
        // Every valid native spender contributes at least one ML input.
        let Carrier::Transaction(tx) = self.carrier else { return Err(self.refuse()) };
        if tx.inputs.is_empty() {
            return Err(self.refuse());
        }
        let t = target(kind, raw.get(5..).ok_or_else(|| self.refuse())?).ok_or_else(|| self.refuse())?;
        // Current signed Case actions are checked by each ordered fold.
        // Full tx inputs and the original accepted bundle are not.
        self.strict_ml(u64::from(matches!(kind, 1..=3 | 7)))?;
        self.replay(t, Some((kind, raw)), meter)
    }

    pub(super) fn scheduled(&mut self, case: CaseId, result: ResultId, release: bool, meter: &AuthBlock) -> Result<(), RuleError> {
        self.replay(Target { case, result: Some(result), actor: None }, None, meter)?;
        // Readiness probes the original and the live Case. Release reads
        // the original once and compares the current image to it. The
        // archive's own signed bundle is charged in initial_usage.
        self.ml(scheduled_probes(release))
    }

    fn replay(&mut self, target: Target, operation: Option<(u8, &[u8])>, meter: &AuthBlock) -> Result<(), RuleError> {
        let Target { case, result, actor } = target;
        let kind = operation.map(|(k, _)| k);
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
        if let Some((12, raw)) = operation
            && scan_assignment_continuation_id_v2(raw).map_err(|_| self.refuse())? != id
        {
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
            if !matches!(kind, Some(1 | 3 | 6)) {
                return Err(self.refuse());
            }
        } else {
            // A lower bound can reject before opening any retained bytes.
            // It cannot price extra inputs or coalesced requests.
            let floor = replay_floor(head.sequence).ok_or_else(|| self.refuse())?;
            add(self.direct, self.direct, Scheme::MlDsa87.cost(), floor).ok_or_else(|| self.refuse())?;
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
        let passes = match kind {
            Some(12) => PAYMENT_PASSES,
            Some(_) => CASE_PASSES,
            None => 1,
        };
        let used = initial_usage(self.direct, relay, open, result).ok_or_else(|| self.refuse())?;
        self.extra = poster_reads(self.direct, used, live_poster_relay(self.state, &a, relay)?, 1).ok_or_else(|| self.refuse())?;
        let worker = if let Some((12, raw)) = operation {
            let Carrier::Transaction(tx) = self.carrier else { return Err(self.refuse()) };
            use kaspa_consensus_core::palw_positive_assignment_funds_v2::native_assignment_outpoint_v2;
            let Row::Funding(source) = self.row(Key::Funding(case)).map_err(|_| unavailable())? else { return Err(unavailable()) };
            let Row::AssignmentFunding(poster) = self.row(Key::AssignmentFunding(id)).map_err(|_| unavailable())? else {
                return Err(unavailable());
            };
            let spends = |point| native_assignment_outpoint_v2(point) == tx.inputs[0].previous_outpoint;
            let worker = poster.current_outpoint.is_some_and(spends);
            if worker == source.current_outpoint.is_some_and(spends) {
                return Err(self.refuse());
            }
            if relay {
                // For op12 A has a single worker payment or refund. C
                // has one output per receipt. The fold still checks each
                // actual recipient, protected amount and ordinary fee.
                use kaspa_consensus_core::palw_positive_assignment_funds_v2::case_cursor_value_v2;
                let count = u32::from_le_bytes(raw.get(134..138).and_then(|b| b.try_into().ok()).ok_or_else(|| self.refuse())?);
                let (purpose, index, locked) = if worker {
                    (Purpose::PosterA, 1, poster.remaining())
                } else {
                    (Purpose::CaseC, count, case_cursor_value_v2(&source))
                };
                let locked = locked.map_err(|_| unavailable())?;
                if payment_needs_relay(locked, &tx.outputs, index).ok_or_else(|| self.refuse())? {
                    self.relay(purpose, self.output(index)?, if worker { super::POSTER_PAYMENT_BINDINGS } else { PAYMENT_PASSES })?;
                    if !worker {
                        self.strict_ml(2)?;
                    }
                }
            }
            worker
        } else {
            false
        };
        let carrier = self.carrier;
        let state = self.state;
        let mut joins = 0u64;
        controls(
            state,
            id,
            a.origin,
            r.origin,
            history.next_ordinal,
            || carrier.refuse(),
            |kind, at| {
                if kind == Kind::JoinProver {
                    // check_prover_history_v2 verifies the signed role and,
                    // on a relay Open, both signatures in the initial R.
                    self.per_pass(join_checks(relay), passes)?;
                    joins = joins.checked_add(1).ok_or_else(unavailable)?;
                }
                self.full(at, work, 1)
            },
        )?;
        let actor = if let Some((2, raw)) = operation {
            // The packet signature is in native_static. The opening must
            // exactly match the witness authenticated by this archive.
            Some(self.frame_author(raw)?)
        } else {
            actor
        };
        if actor.is_some() || joins != 0 {
            self.prover(&a, actor, joins, relay, None, kind == Some(2), passes)?;
        }
        if head.sequence > 1 {
            let votes = meter
                .assignment_vote_checks_v2(self.state, &c, &r, worker, matches!(kind, None | Some(7)))
                .map_err(|why| if why.kind() == std::io::ErrorKind::InvalidData { self.refuse() } else { unavailable() })?;
            self.append = (kind == Some(7)).then_some(case);
            self.per_pass(votes, passes)?;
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

    #[allow(clippy::too_many_arguments)]
    fn prover(
        &mut self,
        a: &AssignmentRow,
        actor: Option<PrincipalId>,
        mut joins: u64,
        relay: bool,
        before: Option<AcceptedOrigin>,
        frame: bool,
        passes: u64,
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
                self.per_pass(1, passes)?;
            }
            if matches!(role.authorization, AssignmentRoleAuthorizationV2::Joined(_)) {
                joins = joins.checked_sub(1).ok_or_else(unavailable)?;
                if relay {
                    let Row::AssignmentProverFunding(f) =
                        self.row(Key::AssignmentProverFunding { assignment, prover: role.bond }).map_err(|_| unavailable())?
                    else {
                        return Err(unavailable());
                    };
                    // The reverse walk checks the bound predecessor before
                    // following a second debit, including for retired roles.
                    let rotated = f.last_settlement.is_some();
                    if before.is_none()
                        && let Some(last) = f.last_settlement
                    {
                        let funding = f.current_outpoint.ok_or_else(unavailable)?;
                        let Row::FundingRelayCustody(custody) =
                            self.row(Key::FundingRelayCustody { funding, purpose: Purpose::ProverJoin }).map_err(|_| unavailable())?
                        else {
                            return Err(unavailable());
                        };
                        let binding = custody.binding.ok_or_else(unavailable)?;
                        if binding.origin != last.origin || binding.original_funding != f.original_outpoint {
                            return Err(unavailable());
                        }
                        let checks = rotation_checks(f.original_outpoint, funding, binding.predecessor.ok_or_else(unavailable)?)
                            .ok_or_else(unavailable)?;
                        self.per_pass(checks, passes)?;
                    }
                    // find_prover_step independently opens the active pair.
                    if matching && !frame && (!role.retired || before.is_some()) {
                        self.per_pass(1 + u64::from(rotated), passes)?;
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
    fn only_locked_remainders_require_a_registration_after_the_worker_or_all_receipts() {
        use kaspa_consensus_core::tx::{ScriptPublicKey, TransactionOutput};
        let outputs = [3, 7, 5].map(|value| TransactionOutput::new(value, ScriptPublicKey::from_vec(0, vec![1])));
        assert_eq!(payment_needs_relay(3, &outputs, 1), Some(false));
        assert_eq!(payment_needs_relay(10, &outputs, 1), Some(true));
        assert_eq!(payment_needs_relay(10, &outputs, 2), Some(false));
        assert_eq!(payment_needs_relay(15, &outputs, 2), Some(true));
        assert_eq!(payment_needs_relay(15, &outputs[..2], 2), None);
        assert_eq!(payment_needs_relay(14, &outputs, 2), None);
        assert_eq!(payment_needs_relay(9, &outputs, 2), None);
        assert_eq!(payment_needs_relay(3, &outputs, 0), None);
        assert_eq!(payment_needs_relay(3, &outputs, u32::MAX), None);
    }

    #[test]
    fn strict_history_replays_packets_and_requests_but_keeps_one_witness_and_one_poster_pair() {
        let ml = Scheme::MlDsa87.cost();
        for passes in [CASE_PASSES, PAYMENT_PASSES] {
            let count = |p| [1, 2, 3].into_iter().map(|k| history::event_checks(k, p).unwrap()).sum::<u64>();
            let mut meter = AuthBlock::default();
            let previous = ml.times(count(passes) + relay_checks(POSTER_PAYMENT_BINDINGS).unwrap()).unwrap();
            meter.reserve(previous, Declaration::default()).unwrap().finish().unwrap();
            meter.note_assignment_strict_v2(previous, count(passes + 1) - count(passes)).unwrap();
            let mut prefix = kaspa_consensus_core::pq_accounts::auth_limits::ChunkBudget::new(meter.clone());
            prefix.reserve_assignment_strict_v2().unwrap();
            assert_eq!(prefix.into_meter().used(), previous.add_checked(ml.times(2).unwrap()).unwrap());
            assert_eq!(meter.used(), previous);
        }
    }

    #[test]
    fn personal_replay_prices_each_bound_pair_once_per_case_pass_even_after_retirement() {
        let coin = |n| NativeOutpoint { transaction: NativeHash64([n; 64]), index: 1 };
        let checks = |previous| rotation_checks(coin(1), coin(3), coin(previous));
        assert_eq!(join_checks(true), 3);
        assert_eq!(checks(1), Some(2));
        assert_eq!(checks(2), Some(4));
        assert_eq!(checks(3), None);
        assert_eq!(rotation_checks(coin(1), coin(1), coin(2)), None);
        let ml = Scheme::MlDsa87.cost();
        let price = |n| add(ml, Usage::default(), ml, (join_checks(true) + checks(n).unwrap()) * PAYMENT_PASSES);
        assert!(price(1).is_some());
        assert!(price(2).is_none());
    }

    #[test]
    fn admission_prices_the_original_full_inputs_without_registering_a_second_prover() {
        let at = |n: u8, event_ordinal| AcceptedOrigin {
            accepting_block: NativeHash64([1; 64]), carrier_block: NativeHash64([2; 64]),
            carrier_transaction: NativeHash64([n; 64]), accepted_tx_ordinal: u32::from(n),
            event_ordinal, accepted_daa: 8, accepted_blue_score: 7,
        };
        let frames = [(Kind::MetadataReceipt, at(1, 1)), (Kind::JoinProver, at(2, 0)),
            (Kind::MetadataReceipt, at(2, 1)), (Kind::BindResult, at(3, 0))];
        let mut seen = Vec::new();
        visit_controls(frames.into_iter().map(Ok), at(1, 0), at(3, 0), unavailable, |kind, origin| {
            seen.push((kind, origin));
            Ok(())
        }).unwrap();
        assert_eq!(seen, [(Kind::MetadataReceipt, at(1, 0)), (Kind::JoinProver, at(2, 0)), (Kind::MetadataReceipt, at(2, 0))]);
        for wrong in [at(2, 0), at(1, 1), at(3, 1), AcceptedOrigin { accepted_daa: 9, ..at(2, 1) }] {
            let mut invalid = frames;
            invalid[2].1 = wrong;
            assert!(visit_controls(invalid.into_iter().map(Ok), at(1, 0), at(3, 0), unavailable, |_, _| Ok(())).is_err());
        }
    }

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
        visit_controls(frames.into_iter().map(Ok), at(0), at(3), unavailable, |kind, origin| {
            seen.push((kind, origin));
            if kind == Kind::JoinProver {
                usage = add(ml, usage, ml, CASE_PASSES * join_checks(false)).ok_or_else(unavailable)?;
            }
            // Two literal inputs on each retained control.
            usage = add(ml, usage, ml, 2).ok_or_else(unavailable)?;
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, [frames[0], frames[1], frames[3]]);
        assert_eq!(usage.add_checked(ml).unwrap(), ml.times(18).unwrap());
        assert!(
            visit_controls(frames.into_iter().map(Ok), at(0), at(3), unavailable, |_, _| {
                add(ml, usage, ml, 1).map(drop).ok_or_else(unavailable)
            })
            .is_err()
        );
        // Another Full input or an additional live relay cannot fit.
        assert!(add(ml, usage, ml, 1).is_none());
        assert_eq!(join_checks(true), 3);
        let both = poster_reads(ml, initial_usage(ml, true, ml, ml).unwrap(), true, 1).unwrap();
        assert!(add(ml, both, ml, CASE_PASSES * join_checks(true)).is_none());
        // A retained debit is not an alternative Result binding.
        for wrong in [Kind::Settlement, Kind::MetadataReceipt, Kind::Cancel, Kind::Expire, Kind::Open] {
            let mut invalid = frames;
            invalid[2].0 = wrong;
            assert!(visit_controls(invalid.into_iter().map(Ok), at(0), at(3), unavailable, |_, _| Ok(())).is_err());
        }
        for extra in [Ok((Kind::BindResult, at(3))), Ok((Kind::MetadataReceipt, at(5))), Err(unavailable())] {
            assert!(visit_controls(frames.into_iter().map(Ok).chain([extra]), at(0), at(3), unavailable, |_, _| Ok(())).is_err());
        }
        assert!(visit_controls(frames.into_iter().map(Ok), at(0), at(4), unavailable, |_, _| Ok(())).is_err());
    }

    #[test]
    fn initial_case_prices_poster_and_source_packages_separately_at_the_selected_cursor() {
        let ml = Scheme::MlDsa87.cost();
        // A request from the original prover has two inputs and one
        // ledger check. The role is already in the authenticated Open.
        let current = ml.times(3).unwrap();
        let source = initial_usage(current, true, ml, ml).unwrap();
        assert_eq!(source, ml.times(13).unwrap());
        let both = poster_reads(current, source, true, 1).unwrap();
        assert_eq!(current.add_checked(both).unwrap(), ml.times(18).unwrap());
        assert_eq!(poster_reads(current, source, false, 1), Some(source));
        assert!(poster_reads(ml.times(4).unwrap(), source, true, 1).is_none());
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
        // One panel check and two inputs, each twice. Three extra
        // Open inputs and one other historical input fill the envelope.
        let direct = ml.times(3).unwrap();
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
        let expiry = initial_usage(ml, false, dual, ml).unwrap();
        let full = add(ml, expiry, ml, 4).unwrap();
        assert_eq!(ml.add_checked(full).unwrap().auth_bytes, 130_922);
        assert!(add(ml, full, ml, 1).is_none());
        assert!(initial_usage(direct, false, ml, dual).is_none());
    }

    #[test]
    fn literal_case_inputs_still_bound_the_walk_after_matching_signed_prefixes() {
        let ml = Scheme::MlDsa87.cost();
        assert_eq!(replay_floor(0), None);
        assert_eq!(replay_floor(u64::MAX), None);
        assert_eq!(replay_floor(1), Some(8));
        assert_eq!(replay_floor(2), Some(9));
        assert!(add(ml, ml, ml, replay_floor(9).unwrap()).is_some());
        assert!(add(ml, ml, ml, replay_floor(10).unwrap()).is_none());
    }

    #[test]
    fn scheduled_decision_and_individual_release_charge_literal_archive_and_distinct_probes() {
        let ml = Scheme::MlDsa87.cost();
        let zero = Usage::default();
        let used = initial_usage(zero, false, ml, ml).unwrap();
        // Witness, one mandatory frame and Finish, one physical vote.
        let events = 3 + history::event_checks(1, 1).unwrap() + history::event_checks(2, 1).unwrap();
        let replay = add(zero, used, ml, events + 1).unwrap();
        let decision = add(zero, replay, ml, scheduled_probes(false)).unwrap();
        let release = add(zero, replay, ml, scheduled_probes(true)).unwrap();
        assert_eq!(decision, ml.times(18).unwrap());
        assert_eq!(release, ml.times(16).unwrap());
        assert!(add(zero, decision, ml, 1).is_none());
        assert!(add(zero, release, ml, 2).is_some());
        assert!(add(zero, release, ml, 3).is_none());
        let mut trial = AuthBlock::default();
        for cost in [decision, release] {
            trial.reserve(cost, Declaration::default()).unwrap().finish().unwrap();
        }
        assert_eq!(trial.used(), ml.times(34).unwrap());
    }

    #[test]
    fn first_frame_and_finish_charge_opening_once_and_every_exact_packet_twice() {
        let ml = Scheme::MlDsa87.cost();
        let direct = ml.times(2).unwrap();
        let witness = 1 + history::event_checks(1, CASE_PASSES).unwrap();
        let frame = 1 + history::event_checks(2, CASE_PASSES).unwrap();
        let first = initial_usage(direct, false, ml, ml).unwrap();
        let step = add(direct, first, ml, witness).unwrap();
        assert_eq!(direct.add_checked(step).unwrap(), ml.times(14).unwrap());
        let finish = initial_usage(ml, false, ml, ml).unwrap();
        let one = add(ml, finish, ml, witness + frame).unwrap();
        assert_eq!(ml.add_checked(one).unwrap(), ml.times(15).unwrap());
        assert!(add(ml, one, ml, frame).is_some());
        assert!(add(ml, one, ml, frame * 2).is_none());
    }

    #[test]
    fn first_attestation_prices_current_and_historical_signatures_on_each_pass() {
        let ml = Scheme::MlDsa87.cost();
        // One current input plus literal attestation. One input each on
        // Open, Result, witness, one mandatory ExactFrame and Finish.
        let direct = ml.times(2).unwrap();
        let initial = initial_usage(direct, false, ml, ml).unwrap();
        let events = 3 + history::event_checks(1, CASE_PASSES).unwrap() + history::event_checks(2, CASE_PASSES).unwrap();
        let history = add(direct, initial, ml, events).unwrap();
        assert_eq!(direct.add_checked(history).unwrap(), ml.times(18).unwrap());
        assert!(add(direct, history, ml, 1).is_none());
        assert!(add(direct, history, ml, CASE_PASSES).is_none());
        let relay = initial_usage(direct, true, ml, ml).unwrap();
        assert!(add(direct, relay, ml, events).is_none());
    }
}
